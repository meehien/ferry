//! One of the two panes: its tabs, and what the interface draws of them.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use shellship_model::arrange;
use shellship_model::settings::{self, ColumnLayout};
use shellship_model::tablook::{self, Look};
use shellship_model::vfs::Location;
use shellship_model::views;

use crate::app::{PANES, app};
use crate::list::{State, Tab};
use crate::draw::{self, Colour, PaneState, Sort, ViewMode};
use crate::system::system;
use crate::{Front, desktop, for_gtk, front};

#[derive(Default)]
pub struct Pane {
    pub tabs: RefCell<Vec<Rc<Tab>>>,
    pub at: Cell<usize>,
    /// Of the whole pane, and the height of the list.
    size: Cell<(f32, f32)>,
    ticks: Cell<(i32, i32)>,
    /// While a column gets another width.
    widening: RefCell<BTreeMap<String, f32>>,
    /// The tab that was drawn last.
    drawn: Cell<usize>,
    last: RefCell<Option<Rc<draw::Pane>>>,
}

/// Of the names in the lists
fn text_size() -> f32 {
    system().text_sizes().0 * settings::peek(|s| s.list_text) as f32 / 100.0
}

/// The name is never narrower.
const NAME: f32 = 16.0;

fn usual_width(id: &str) -> f32 {
    let gtk = front() == Front::Gtk;
    // The others make them for a font of 13 pixels.
    let large = if gtk { 1.0 } else { (text_size() / 13.0).max(1.0) };
    app().screen().metrics().letter * large * match id {
        // What the columns of a file manager of GNOME have.
        "tags" if gtk => 12.0,
        "permissions" if gtk => 14.0,
        "kind" if gtk => 16.0,
        "modified" | "created" | "accessed" if gtk => 18.0,
        "octal" => 8.0,
        "extension" => 10.0,
        "size" | "owner" | "group" | "tags" => 11.0,
        "permissions" => 13.0,
        "owner-group" => 17.0,
        _ => 20.0,
    }
}

/// The icons make the height of a row where the toolkit's own style draws the lists.
fn icon_size(d: settings::Density) -> f32 {
    match d {
        // Qt's desktops have larger icons where there is room.
        _ if !crate::qt() => 16.0,
        settings::Density::Compact => 16.0,
        settings::Density::Regular => 22.0,
        settings::Density::Large => 32.0,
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

    /// Where a new one comes: beside the present one.
    fn next(&self) -> usize {
        self.tabs.borrow().len().min(self.at.get() + 1)
    }

    pub fn open_as(&self, look: Look, loc: Location) -> Rc<Tab> {
        let tab = Tab::new(loc, look);
        let at = self.next();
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

    /// A tab goes to another pane. The only one stays here as well.
    pub fn give(&self, n: usize, to: &Pane) {
        let Some(tab) = self.tabs.borrow().get(n).cloned() else { return };
        if self.tabs.borrow().len() == 1 {
            to.open_as(tab.look(), tab.loc());
        } else {
            self.tabs.borrow_mut().remove(n);
            let at = self.at.get();
            self.select(if at > n || at == self.tabs.borrow().len() { at - 1 } else { at });
            let at = to.next();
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

    #[cfg(feature = "shots")]
    #[must_use]
    pub fn width(&self) -> f32 {
        self.size.get().0
    }

    /// Rows that fit, for the keys that go by pages.
    #[must_use]
    pub fn page(&self) -> isize {
        let row = self.tab().view.borrow().density.height_for(text_size());
        ((self.size.get().1 - app().screen().metrics().head) / row).max(2.0) as isize - 1
    }

    /// Icons beside each other.
    #[must_use]
    pub fn per_line(&self) -> isize {
        let m = app().screen().metrics();
        // GTK: its list has a space around the icons.
        let around = crate::for_gtk(16.0, m.bar);
        (((self.size.get().0 - around) / m.tile).floor() as isize).max(1)
    }

    /// The line before column `at` was dragged by so much; at the end the widths are kept.
    pub fn widen(&self, at: usize, by: f32, end: bool) {
        if !end
            && let [a, b] = self.drawn_columns().get(at.saturating_sub(1)..=at.max(1)).unwrap_or_default()
        {
            let least = (NAME * app().screen().metrics().character) as i32;
            let name = |id: &str| id == "name";
            let of = |c: &draw::Column| if name(&c.id) { (self.tab().name_width.get() as i32, least) } else { (c.width.round() as i32, arrange::COLUMN_LEAST) };
            let (left, right) = arrange::column_edge(of(a), of(b), by.round() as i32);
            let mut now = self.widening.borrow_mut();
            for (c, w) in [(a, left), (b, right)] {
                if !name(&c.id) {
                    now.insert(c.id.clone(), w as f32);
                }
            }
        }
        if end {
            views::set_widths(self.side(), self.widening.take().into_iter().map(|(id, w)| (id, w.round() as i32)));
        }
        app().change(PANES);
    }

    /// The column before the line `at` becomes as wide as its longest text, or its title. The names take the rest of the width,
    /// so the others stay as they are. For the names the others give what they have more than they need, and what the names
    /// do not need goes to the last one.
    pub fn fit(&self, at: usize) {
        let columns = self.drawn_columns();
        let Some(c) = at.checked_sub(1).and_then(|n| columns.get(n)) else { return };
        let (t, least) = (self.tab(), arrange::COLUMN_LEAST as f32);
        let (need, names) = (t.need(c).ceil(), t.name_width.get());
        let names_least = NAME * app().screen().metrics().character;
        let mut new = Vec::new();
        if c.id != "name" {
            new.push((c, need.clamp(least, (c.width + names - names_least).max(least))));
        } else if need <= names {
            new.extend(columns.last().filter(|l| l.id != "name").map(|l| (l, l.width + names - need.max(names_least))));
        } else {
            let mut wanted = need - names;
            for c in &columns[1..] {
                let gives = (c.width - t.need(c).ceil().max(least)).clamp(0.0, wanted);
                wanted -= gives;
                new.push((c, c.width - gives));
            }
        }
        // A hand is never quite still, and that was no drag.
        self.widening.take();
        views::set_widths(self.side(), new.into_iter().map(|(c, w)| (c.id.clone(), w.round() as i32)));
        app().change(PANES);
    }

    fn drawn_columns(&self) -> Vec<draw::Column> {
        self.last.borrow().as_ref().map(|p| p.columns.clone()).unwrap_or_default()
    }

    /// 0: the left or upper one.
    fn side(&self) -> usize {
        app().panes().iter().position(|p| std::ptr::eq(&**p, self)).unwrap_or(0)
    }

    /// The title of a column was dropped at `x` of the row of titles.
    pub fn move_column(&self, id: &str, x: f32) {
        let (mut left, mut shown, mut to) = (0.0, Vec::new(), None);
        for (i, c) in self.drawn_columns().into_iter().enumerate() {
            let width = if i == 0 { self.tab().name_width.get() } else { c.width };
            if to.is_none() && x < left + width {
                to = Some(i);
            }
            left += width;
            shown.push(c.id);
        }
        let Some(from) = shown.iter().position(|c| c == id) else { return };
        let to = to.unwrap_or(shown.len() - 1).max(1);
        let c = shown.remove(from);
        shown.insert(to, c);
        let loc = self.tab().loc();
        views::update(Some(&loc), |v| v.columns.arrange(&shown, loc.server().is_some()));
    }

    /// The columns that have room, and the width that is left for the names.
    fn columns(&self, tab: &Tab) -> Vec<draw::Column> {
        let view = tab.view.borrow();
        let c = &view.columns;
        let remote = tab.loc().server().is_some();
        let widths = views::widths(self.side());
        let m = app().screen().metrics();
        let mut left = self.size.get().0 - m.bar;
        let mut out = Vec::new();
        for id in std::iter::once("name".to_string()).chain(c.full_order().into_iter().filter(|id| id != "name" && c.shows(id, remote))) {
            let now = self.widening.borrow().get(&id).copied();
            let width = now.unwrap_or_else(|| widths.get(&id).map_or_else(|| usual_width(&id), |w| *w as f32)).max(arrange::COLUMN_LEAST as f32);
            // Those at the end give way first.
            if id != "name" {
                if left - width < NAME * m.letter {
                    break;
                }
                left -= width;
            }
            out.push(draw::Column {
                title: ColumnLayout::ALL.iter().find(|(i, _)| *i == id).map_or("", |(_, t)| t).into(),
                right: id == "size",
                mono: id == "permissions" || id == "octal",
                tags: id == "tags",
                sort: if view.sort != id { Sort::None } else if view.descending { Sort::Down } else { Sort::Up },
                width: if id == "name" { 0.0 } else { width },
                id,
                ..draw::Column::blank()
            });
        }
        tab.name_width.set(left.max(80.0));
        out
    }

    pub fn show(&self, active: bool, drop: bool) -> Rc<draw::Pane> {
        let t = self.tab();
        let loc = t.loc();
        let columns = self.columns(&t);
        let ids: Vec<String> = columns.iter().map(|c| c.id.clone()).collect();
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
            draw::Tab {
                title: look.title(&loc),
                // GTK and Qt have pictures of a computer and of a server for one with nothing of its own.
                icon: match loc.server() {
                    _ if desktop() || !look.icon.is_empty() || look.rgb().is_some() => look.picture(&loc),
                    Some(_) => for_gtk("network-server-symbolic", "network-server").into(),
                    None => "computer-symbolic".into(),
                },
                tip: loc.display(),
                pinned: look.pinned,
                colour: look.rgb().and_then(Colour::parse),
                on: i == self.at.get(),
                off: loc.server().is_some_and(|s| shellship_model::conn::peek(s).is_none()),
            }
        });
        let crumbs = loc.crumbs();
        let last = crumbs.len().saturating_sub(1);
        let crumbs = crumbs.into_iter().enumerate().map(|(i, (text, to))| draw::Crumb {
            // The login folder of a server has no path before it answers. Qt's tab has the server's name.
            text: if crate::qt() && to.path_string().is_empty() { "~".into() } else { text },
            tip: to.display(),
            last: i == last,
        });
        let (state, (icon, message, ways)) = match &*t.state.borrow() {
            State::List => (PaneState::List, Default::default()),
            State::Loading => (PaneState::Loading, Default::default()),
            State::Message(m) => (PaneState::Message, crate::failed::page(&t, m)),
        };
        let (before, after) = t.beside();
        let p = Rc::new(draw::Pane {
            tabs: tabs.collect(),
            crumbs: crumbs.collect(),
            columns,
            rows: t.lines.clone(),
            active,
            mode: ViewMode::of(&view.mode),
            // GTK draws its rows with room of their own around the text.
            row_height: for_gtk(view.density.row_height() as f32, view.density.height_for(text_size())),
            icon_size: icon_size(view.density),
            zebra: settings::peek(|s| s.zebra),
            status_bar: settings::peek(|s| s.status_bar),
            name_width: t.name_width.get(),
            state,
            message,
            message_icon: icon.into(),
            ways,
            empty: t.empty(),
            editing: t.editing.get(),
            path: loc.path_string(),
            filtering: t.filtering.get(),
            filter: t.narrow.borrow().text.clone(),
            before,
            after,
            drop,
        });
        self.last.replace(Some(p.clone()));
        p
    }

    /// The rest of it, which changes with each key. After [`show`](Self::show).
    #[must_use]
    pub fn spot(&self) -> draw::Spot {
        let (t, (scroll_tick, top_tick)) = (self.tab(), self.ticks.get());
        draw::Spot { status: t.status(), scroll_tick, scroll_row: t.current() as i32, top_tick }
    }
}
