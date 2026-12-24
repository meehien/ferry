//! One of the two panes: its tabs, and what the interface draws of them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_model::settings::{self, ColumnLayout};
use shellship_model::tablook::{self, Look};
use shellship_model::vfs::Location;
use shellship_model::views;
use slint::{Model, ModelRc};

use crate::app::{PANES, app};
use crate::list::{State, Tab};
use crate::models::{colour, reuse};
use crate::sheet::{BAR, CHARACTER};
use crate::ui;

#[derive(Default)]
pub struct Pane {
    pub tabs: RefCell<Vec<Rc<Tab>>>,
    pub at: Cell<usize>,
    /// Of the whole pane, and the height of the list.
    size: Cell<(f32, f32)>,
    ticks: Cell<(i32, i32)>,
    /// While a column gets another width.
    widening: RefCell<Option<(String, f32)>>,
    /// The tab that was drawn last.
    drawn: Cell<usize>,
    last: RefCell<ui::Pane>,
}

/// Of the names in the lists
fn text_size() -> f32 {
    crate::system::text_sizes().0 * settings::peek(|s| s.list_text) as f32 / 100.0
}

/// The name is never narrower.
const NAME: f32 = 16.0;

/// The other columns.
const NARROW: f32 = 40.0;
const WIDE: f32 = 600.0;

fn usual_width(id: &str) -> f32 {
    CHARACTER * match id {
        "octal" => 8.0,
        "extension" => 10.0,
        "size" | "owner" | "group" | "tags" => 11.0,
        "permissions" => 13.0,
        "owner-group" => 17.0,
        _ => 20.0,
    }
}

impl Pane {
    #[must_use]
    pub fn tab(&self) -> Rc<Tab> {
        let tabs = self.tabs.borrow();
        tabs[self.at.get().min(tabs.len() - 1)].clone()
    }

    pub fn select(&self, n: usize) {
        if n < self.tabs.borrow().len() {
            self.at.set(n);
            app().compare();
            app().change(PANES);
        }
    }

    pub fn open(&self, loc: Location) -> Rc<Tab> {
        self.open_as(Look::default(), loc)
    }

    /// Beside the present one.
    pub fn open_as(&self, look: Look, loc: Location) -> Rc<Tab> {
        let tab = Tab::new(loc, look);
        let at = if self.tabs.borrow().is_empty() { 0 } else { self.at.get() + 1 };
        self.tabs.borrow_mut().insert(at, tab.clone());
        self.select(at);
        tab
    }

    pub fn close(&self, n: usize) {
        let count = self.tabs.borrow().len();
        let Some(tab) = self.tabs.borrow().get(n).cloned() else { return };
        if tab.look().pinned {
            return app().toast("This tab is pinned");
        }
        if count > 1 {
            self.tabs.borrow_mut().remove(n);
            let at = self.at.get();
            self.select(if at > n || at == count - 1 { at - 1 } else { at });
        }
    }

    pub fn close_others(&self) {
        let keep = self.tab();
        self.tabs.borrow_mut().retain(|t| Rc::ptr_eq(t, &keep) || t.look().pinned);
        let at = self.tabs.borrow().iter().position(|t| Rc::ptr_eq(t, &keep)).unwrap_or(0);
        self.select(at);
    }

    /// A tab goes to another pane, beside the one in front. The only one stays here as well.
    pub fn give(&self, n: usize, to: &Pane) {
        let Some(tab) = self.tabs.borrow().get(n).cloned() else { return };
        if self.tabs.borrow().len() == 1 {
            to.open_as(tab.look(), tab.loc());
        } else {
            self.tabs.borrow_mut().remove(n);
            let at = self.at.get();
            self.select(if at > n || at == self.tabs.borrow().len() { at - 1 } else { at });
            let at = to.at.get() + 1;
            to.tabs.borrow_mut().insert(at, tab);
            to.select(at);
        }
        app().activate(usize::from(std::ptr::eq(to, &*app().panes()[1])));
    }

    pub fn move_tab(&self, from: usize, to: usize) {
        let mut tabs = self.tabs.borrow_mut();
        if from < tabs.len() && to < tabs.len() {
            let t = tabs.remove(from);
            tabs.insert(to, t);
            drop(tabs);
            self.select(to);
        }
    }

    /// The stored tabs; false: there are none.
    pub fn restore(&self, tabs: &[String], selected: usize) -> bool {
        let all: Vec<Rc<Tab>> = tabs.iter().filter_map(|t| Some(Tab::new(tablook::location(t)?, tablook::split(t).0))).collect();
        if all.is_empty() {
            return false;
        }
        self.at.set(selected.min(all.len() - 1));
        self.tabs.replace(all);
        app().change(PANES);
        true
    }

    #[must_use]
    pub fn stored(&self) -> (Vec<String>, u32) {
        (self.tabs.borrow().iter().map(|t| t.look().join(&t.loc().encode())).collect(), self.at.get() as u32)
    }

    pub fn resized(&self, width: f32, height: f32) {
        if self.size.replace((width, height)) != (width, height) {
            app().change(PANES);
        }
    }

    #[must_use]
    pub fn width(&self) -> f32 {
        self.size.get().0
    }

    /// Rows that fit, for the keys that go by pages.
    #[must_use]
    pub fn page(&self) -> isize {
        let row = self.tab().view.borrow().density.height_for(text_size());
        ((self.size.get().1 - 24.0) / row).max(2.0) as isize - 1
    }

    /// Icons beside each other.
    #[must_use]
    pub fn per_line(&self) -> isize {
        (((self.size.get().0 - BAR) / 116.0).floor() as isize).max(1)
    }

    /// The left edge of a column is dragged; at the end the width is kept.
    pub fn widen(&self, id: &str, width: f32, end: bool) {
        let width = width.clamp(NARROW, WIDE);
        if end {
            self.widening.replace(None);
            views::update(Some(&self.tab().loc()), |v| {
                v.columns.widths.insert(id.into(), width as i32);
            });
        } else {
            self.widening.replace(Some((id.into(), width)));
        }
        app().change(PANES);
    }

    /// The title of a column was dropped at `x` of the row of titles.
    pub fn move_column(&self, id: &str, x: f32) {
        let (mut left, mut shown, mut to) = (0.0, Vec::new(), None);
        for (i, c) in self.last.borrow().columns.iter().enumerate() {
            let width = if i == 0 { self.tab().name_width.get() } else { c.width };
            if to.is_none() && x < left + width {
                to = Some(i);
            }
            left += width;
            shown.push(c.id.to_string());
        }
        let Some(from) = shown.iter().position(|c| c == id) else { return };
        let to = to.unwrap_or(shown.len() - 1).max(1);
        let c = shown.remove(from);
        shown.insert(to, c);
        let loc = self.tab().loc();
        views::update(Some(&loc), |v| v.columns.arrange(&shown, loc.server().is_some()));
    }

    /// The columns that have room, and the width that is left for the names.
    fn columns(&self, tab: &Tab) -> Vec<ui::Column> {
        let view = tab.view.borrow();
        let c = &view.columns;
        let remote = tab.loc().server().is_some();
        let mut left = self.size.get().0 - BAR;
        let mut out = Vec::new();
        for id in std::iter::once("name".to_string()).chain(c.full_order().into_iter().filter(|id| id != "name" && c.shows(id, remote))) {
            let now = self.widening.borrow().as_ref().filter(|w| w.0 == id).map(|w| w.1);
            let width = now.unwrap_or_else(|| c.widths.get(&id).map_or_else(|| usual_width(&id) * (text_size() / 13.0).max(1.0), |w| *w as f32)).clamp(NARROW, WIDE);
            // Those at the end give way first.
            if id != "name" {
                if left - width < NAME * CHARACTER {
                    break;
                }
                left -= width;
            }
            out.push(ui::Column {
                title: ColumnLayout::ALL.iter().find(|(i, _)| *i == id).map_or("", |(_, t)| t).into(),
                right: id == "size",
                mono: id == "permissions" || id == "octal",
                tags: id == "tags",
                sort: if view.sort != id { 0 } else { 1 + i32::from(view.descending) },
                width: if id == "name" { 0.0 } else { width },
                id: id.into(),
            });
        }
        tab.name_width.set(left.max(80.0));
        out
    }

    pub fn show(&self, active: bool, drop: bool) -> ui::Pane {
        let old = self.last.take();
        let t = self.tab();
        let loc = t.loc();
        let columns = self.columns(&t);
        let ids: Vec<String> = columns.iter().map(|c| c.id.to_string()).collect();
        if *t.columns.borrow() != ids {
            t.columns.replace(ids);
            t.redraw();
        }
        let id = Rc::as_ptr(&t) as usize;
        let other_tab = self.drawn.replace(id) != id;
        if t.scroll.replace(false) || other_tab {
            let (a, b) = self.ticks.get();
            self.ticks.set((a + 1, b));
        }
        let view = t.view.borrow();
        let all = self.tabs.borrow();
        let tabs = all.iter().enumerate().map(|(i, t)| {
            let loc = t.loc();
            let look = t.look().at(&loc);
            ui::Tab {
                title: look.title(&loc).into(),
                icon: look.picture(&loc).into(),
                tip: loc.display().into(),
                pinned: look.pinned,
                coloured: look.rgb().is_some(),
                colour: look.rgb().map(colour).unwrap_or_default(),
                on: i == self.at.get(),
                off: loc.server().is_some_and(|s| shellship_model::conn::peek(s).is_none()),
            }
        });
        let crumbs = loc.crumbs();
        let last = crumbs.len().saturating_sub(1);
        let crumbs = crumbs.into_iter().enumerate().map(|(i, (text, to))| ui::Crumb { text: text.into(), tip: to.display().into(), last: i == last });
        let (state, message) = match &*t.state.borrow() {
            State::List => ("", String::new()),
            State::Loading => ("loading", String::new()),
            State::Message(m) => ("message", m.clone()),
        };
        let p = ui::Pane {
            tabs: reuse(Some(&old.tabs), tabs.collect()),
            crumbs: reuse(Some(&old.crumbs), crumbs.collect()),
            columns: reuse(Some(&old.columns), columns),
            rows: ModelRc::from(t.lines.clone() as Rc<dyn Model<Data = ui::Entry>>),
            active,
            mode: view.mode.as_str().into(),
            row_height: view.density.height_for(text_size()),
            icon_size: 16.0,
            zebra: settings::peek(|s| s.zebra),
            status_bar: settings::peek(|s| s.status_bar),
            name_width: t.name_width.get(),
            state: state.into(),
            message: message.into(),
            retry: true,
            empty: t.empty().into(),
            editing: t.editing.get(),
            path: loc.path_string().into(),
            filtering: t.filtering.get(),
            filter: t.narrow.borrow().text.as_str().into(),
            before: reuse(Some(&old.before), t.beside(false)),
            after: reuse(Some(&old.after), t.beside(true)),
            drop,
        };
        self.last.replace(p.clone());
        p
    }

    /// The rest of it, which changes with each key. After [`show`](Self::show).
    #[must_use]
    pub fn spot(&self) -> ui::Spot {
        let (t, (scroll_tick, top_tick)) = (self.tab(), self.ticks.get());
        ui::Spot { status: t.status().into(), scroll_tick, scroll_row: t.current() as i32, top_tick }
    }
}
