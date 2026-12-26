//! A pane: its tabs, the path, the files in one of three views, and the line below them. One list has the rows for all three.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib, pango};
use shellship_ui::draw::{self, Btn, BtnKind, Colour, Entry, PaneState, Sort, Spot, ViewMode};
use shellship_ui::screen::ListText;
use shellship_ui::{user, words};

use crate::layout::{self, class};
use crate::list::{Hits, Keeper, List};
use crate::menu::Menus;
use crate::{icons, theme};

/// The width of the "+" beside the tabs, and its distance from them (style.css).
const PLUS: i32 = 28;
const GAP: i32 = 3;
/// The least room of an icon in the view of icons, its padding of style.css with it: GTK fits so many beside each other.
pub const TILE: f32 = 112.0;
/// The pictures of the files in the three views.
pub const PICTURE: [i32; 3] = [22, 56, 18];

pub struct Pane {
    pub widget: gtk::Box,
    n: usize,
    bar: adw::TabBar,
    view: adw::TabView,
    crumbs: gtk::Box,
    place: gtk::Stack,
    path: gtk::Entry,
    narrow: gtk::SearchBar,
    filter: gtk::SearchEntry,
    pages: gtk::Stack,
    keyboard: Rc<Keeper>,
    views: gtk::Stack,
    empty: adw::StatusPage,
    message: adw::StatusPage,
    ways: gtk::Box,
    status: gtk::Label,
    list: Rc<List<Entry>>,
    files: gtk::ColumnView,
    columns: RefCell<Vec<(String, gtk::ColumnViewColumn)>>,
    grid: gtk::GridView,
    here: gtk::ListView,
    /// The folders that this one is in, the nearest last, and the selected one.
    before: [Side; 3],
    after: Side,
    /// All of them in a line.
    columns_view: gtk::ScrolledWindow,
    now: RefCell<Option<draw::Pane>>,
    ticks: Cell<(i32, i32)>,
    text: Cell<Option<Colour>>,
    /// What the toolkit says now comes from here.
    drawing: Cell<bool>,
}

/// A folder beside this one, in the view of columns.
struct Side {
    list: Rc<List<Entry>>,
    view: gtk::ListView,
    widget: gtk::ScrolledWindow,
}

impl Side {
    fn new() -> Side {
        let list = List::new(|e: &Entry| e.selected);
        let view = gtk::ListView::builder().model(&list.model).factory(&name_cells(&list, false)).css_classes(["shellship-column"]).can_focus(false).build();
        let widget = gtk::ScrolledWindow::builder().child(&view).hscrollbar_policy(gtk::PolicyType::Never).width_request(layout::chars(30)).build();
        Side { list, view, widget }
    }

    fn show(&self, rows: &[Entry]) {
        self.list.show_these(rows.to_vec());
        if let Some(on) = rows.iter().position(|e| e.selected) {
            self.view.scroll_to(on as u32, gtk::ListScrollFlags::NONE, None);
        }
    }

    /// `column`: which of `Pane::before` it is; None: a row of another folder is on the screen still.
    fn hits(&self, n: usize, column: impl Fn() -> Option<Option<usize>> + 'static) {
        let column = Rc::new(column);
        let tell = move |row, twice| column().into_iter().for_each(|c| user::side_row(n, c, row, twice));
        let press = tell.clone();
        self.list.hits(self.view.upcast_ref(), Hits {
            press: Box::new(move |row, _, _| row.into_iter().for_each(|r| press(r, false))),
            release: Box::new(|_, _, _| ()),
            open: Box::new(move |row| tell(row, true)),
            menu: Box::new(|_, _| ()),
            drag: None,
        });
    }
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().child(child).build()
}

impl Pane {
    pub fn new(n: usize, menus: &Rc<Menus>) -> Rc<Pane> {
        let widget = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-pane"]).width_request(layout::chars(38)).build();
        // The tabs are the bar alone: what is below it is the same for all of them.
        let view = adw::TabView::builder().visible(false).build();
        let bar = adw::TabBar::builder().view(&view).autohide(false).build();
        let tabs = gtk::Overlay::builder().child(&bar).build();
        let crumbs = gtk::Box::builder().spacing(layout::half()).css_classes(["pathbar"]).build();
        let path = gtk::Entry::builder().tooltip_text(words::PATH).build();
        let place = gtk::Stack::builder().hhomogeneous(false).vhomogeneous(false).build();
        place.add_named(&gtk::ScrolledWindow::builder().child(&crumbs).hscrollbar_policy(gtk::PolicyType::External).vscrollbar_policy(gtk::PolicyType::Never).build(), Some("crumbs"));
        place.add_named(&path, Some("path"));
        let filter = gtk::SearchEntry::builder().placeholder_text(words::FILTER_HINT).hexpand(true).build();
        let narrow = gtk::SearchBar::builder().child(&filter).show_close_button(true).css_classes(["shellship-filter"]).build();

        let list = List::new(|e: &Entry| e.selected);
        let files = gtk::ColumnView::builder().reorderable(true).build();
        let grid = gtk::GridView::builder().max_columns(24).min_columns(2).enable_rubberband(true).factory(&icon_cells(&list)).css_classes(["shellship-grid"]).build();
        let here = gtk::ListView::builder().factory(&name_cells(&list, false)).css_classes(["shellship-column"]).build();
        let row = gtk::Box::builder().css_classes(["shellship-columns"]).build();
        let middle = gtk::ScrolledWindow::builder().child(&here).hscrollbar_policy(gtk::PolicyType::Never).width_request(layout::chars(32)).build();
        let (before, after) = ([0; 3].map(|_| Side::new()), Side::new());
        after.widget.set_hexpand(true);
        let line = || gtk::Separator::new(gtk::Orientation::Vertical);
        for b in &before {
            let end = line();
            b.widget.bind_property("visible", &end, "visible").build();
            row.append(&b.widget);
            row.append(&end);
        }
        row.append(&middle);
        row.append(&line());
        row.append(&after.widget);
        let views = gtk::Stack::new();
        let [all, icons] = [scrolled(&files), scrolled(&grid)];
        views.add_named(&all, Some("list"));
        views.add_named(&icons, Some("icons"));
        let columns_view = gtk::ScrolledWindow::builder().child(&row).vscrollbar_policy(gtk::PolicyType::Never).build();
        views.add_named(&columns_view, Some("columns"));
        let empty = adw::StatusPage::builder().icon_name("folder-symbolic").css_classes(["compact", "dim-label"]).can_target(false).valign(gtk::Align::Center).build();
        let over = gtk::Overlay::builder().child(&views).build();
        over.add_overlay(&empty);
        let spinner = adw::Spinner::builder().width_request(layout::lines(2)).height_request(layout::lines(2)).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
        let ways = layout::line(2);
        ways.set_halign(gtk::Align::Center);
        let message = adw::StatusPage::builder().css_classes(["compact"]).child(&ways).build();
        let pages = gtk::Stack::builder().vexpand(true).focusable(true).transition_type(gtk::StackTransitionType::Crossfade).transition_duration(120).build();
        pages.add_named(&over, Some("list"));
        pages.add_named(&spinner, Some("loading"));
        pages.add_named(&message, Some("message"));
        let (p, v, f, g, h) = (pages.clone(), views.clone(), files.clone(), grid.clone(), here.clone());
        let shown = move || {
            (p.visible_child_name()? == "list").then(|| match v.visible_child_name().as_deref() {
                Some("icons") => g.clone().upcast(),
                Some("columns") => h.clone().upcast(),
                _ => f.clone().upcast(),
            })
        };
        let (f, g, h, v) = (files.clone(), grid.clone(), here.clone(), views.clone());
        let keyboard = Keeper::new(&pages, &list.model, shown, move |at, how| match v.visible_child_name().as_deref() {
            Some("icons") => g.scroll_to(at, how, None),
            Some("columns") => h.scroll_to(at, how, None),
            _ => f.scroll_to(at, None, how, None),
        });
        list.chosen(move |rows| user::choose(n, &rows));
        let status = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["panestatus"]).build();
        for w in [tabs.upcast_ref::<gtk::Widget>(), view.upcast_ref(), place.upcast_ref(), narrow.upcast_ref(), pages.upcast_ref(), status.upcast_ref()] {
            widget.append(w);
        }
        let p = Rc::new(Pane {
            widget,
            n,
            bar,
            view,
            crumbs,
            place,
            path,
            narrow,
            filter,
            pages,
            keyboard,
            views,
            empty,
            message,
            ways,
            status,
            list,
            files,
            columns: RefCell::default(),
            grid,
            here,
            before,
            after,
            columns_view,
            now: RefCell::default(),
            ticks: Cell::default(),
            text: Cell::default(),
            drawing: Cell::default(),
        });
        p.add_button(&tabs, menus);
        p.tabs_heard();
        p.fields_heard();
        p.pointer();
        p.heads_heard();
        for (at, side) in p.before.iter().enumerate() {
            let weak = Rc::downgrade(&p);
            side.hits(n, move || {
                let there = weak.upgrade()?.now.borrow().as_ref()?.before.len();
                (at + there).checked_sub(3).map(Some)
            });
        }
        p.after.hits(n, || Some(None));
        for s in [all, icons, middle] {
            let tell = {
                let (p, s) = (Rc::downgrade(&p), s.downgrade());
                move |_: &gtk::Adjustment| {
                    if let (Some(p), Some(s)) = (p.upgrade(), s.upgrade().filter(|s| s.is_mapped())) {
                        user::pane_size(p.n, p.pages.width() as f32, s.vadjustment().page_size() as f32);
                    }
                }
            };
            s.vadjustment().connect_page_size_notify(tell.clone());
            s.hadjustment().connect_page_size_notify(tell);
        }
        p
    }

    pub fn is_active(&self) -> bool {
        self.now.borrow().as_ref().is_some_and(|p| p.active)
    }

    /// The keyboard goes to the files.
    pub fn focus(&self) {
        self.keyboard.take();
    }

    // ---- what the user does ------------------------------------------------------------------------

    /// "+" after the tabs. Its place at the end of the row is kept free of tabs, and it is beside the last one while there is
    /// more room.
    fn add_button(&self, tabs: &gtk::Overlay, menus: &Rc<Menus>) {
        let add = gtk::MenuButton::builder().icon_name("list-add-symbolic").tooltip_text(words::NEW_TAB).css_classes(["flat", "shellship-tab-add"]).name("new-tab").build();
        let n = self.n;
        menus.button(&add, move |at| user::tab_add(n, at));
        self.bar.set_end_action_widget(Some(&gtk::Box::builder().width_request(PLUS + GAP).build()));
        tabs.add_overlay(&add);
        tabs.connect_get_child_position(|tabs, add| {
            let (_, height, ..) = add.measure(gtk::Orientation::Vertical, -1);
            let after = tabs.child().and_then(|bar| last_tab_end(&bar, tabs.upcast_ref())).map_or(0, |end| end + GAP);
            Some(gdk::Rectangle::new(after.min(tabs.width() - GAP - PLUS).max(0), (tabs.height() - height) / 2, PLUS, height))
        });
    }

    fn tabs_heard(self: &Rc<Self>) {
        let n = self.n;
        let weak = Rc::downgrade(self);
        self.view.connect_selected_page_notify(move |v| {
            if let (Some(_), Some(page)) = (weak.upgrade().filter(|p| !p.drawing.get()), v.selected_page()) {
                user::tab(n, v.page_position(&page) as usize);
            }
        });
        let weak = Rc::downgrade(self);
        self.view.connect_close_page(move |v, page| {
            let own = weak.upgrade().is_none_or(|p| p.drawing.get());
            if !own {
                user::tab_close(n, v.page_position(page) as usize);
            }
            v.close_page_finish(page, own);
            glib::Propagation::Stop
        });
        let from = Rc::new(Cell::new(0));
        let weak = Rc::downgrade(self);
        self.view.connect_page_reordered(move |_, _, to| {
            if let Some(p) = weak.upgrade().filter(|p| !p.drawing.get()) {
                // The one that is dragged is in front.
                let from = p.now.borrow().as_ref().and_then(|now| now.tabs.iter().position(|t| t.on));
                from.into_iter().for_each(|from| user::tab_moved(n, from, to as usize));
            }
        });
        // A tab of the other pane was dropped among these.
        let weak = Rc::downgrade(self);
        let last = from.clone();
        self.view.connect_page_detached(move |_, _, at| last.set(at));
        self.view.connect_page_attached(move |_, _, _| {
            let Some(p) = weak.upgrade().filter(|p| !p.drawing.get()) else { return };
            let to = layout::at(&p.widget, f64::from(p.widget.width() / 2), f64::from(p.widget.height() / 2));
            user::tab_drop(1 - n, from.get().max(0) as usize, to);
        });

        let press = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        press.connect_pressed(move |g, times, x, y| {
            let Some(bar) = g.widget().and_downcast::<adw::TabBar>() else { return };
            let on: Vec<_> = std::iter::successors(bar.pick(x, y, gtk::PickFlags::DEFAULT), |w| w.parent()).take_while(|w| w != &bar).collect();
            let tab = on.iter().find(|w| w.type_().name() == "AdwTab").and_then(page_of);
            match (g.current_button(), tab) {
                (gdk::BUTTON_SECONDARY, Some(page)) => {
                    let Some(v) = bar.view() else { return };
                    user::tab_menu(n, v.page_position(&page) as usize, layout::at(&bar, x, y));
                    g.set_state(gtk::EventSequenceState::Claimed);
                }
                // The empty part of the bar.
                (gdk::BUTTON_PRIMARY, None) if times == 2 && !on.iter().any(|w| w.is::<gtk::Button>()) => user::tab_add(n, layout::at(&bar, x, y)),
                _ => {}
            }
        });
        self.bar.add_controller(press);
        let weak = Rc::downgrade(self);
        self.bar.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.dress_tabs();
            }
        });
    }

    fn fields_heard(self: &Rc<Self>) {
        let n = self.n;
        self.path.connect_activate(move |e| user::path_go(n, &e.text()));
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gdk::Key::Escape {
                return glib::Propagation::Proceed;
            }
            user::path_edit(n, false);
            glib::Propagation::Stop
        });
        self.path.add_controller(keys);
        let away = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        away.connect_leave(move |_| {
            if weak.upgrade().is_some_and(|p| !p.drawing.get() && p.now.borrow().as_ref().is_some_and(|p| p.editing)) {
                user::path_edit(n, false);
            }
        });
        self.path.add_controller(away);
        let click = gtk::GestureClick::builder().button(0).build();
        click.connect_pressed(move |g, _, x, y| {
            let Some(bar) = g.widget() else { return };
            match g.current_button() {
                gdk::BUTTON_SECONDARY => user::crumbs(n, layout::at(&bar, x, y)),
                // Beside the names.
                gdk::BUTTON_PRIMARY if bar.pick(x, y, gtk::PickFlags::DEFAULT).as_ref() == Some(&bar) => user::path_edit(n, true),
                _ => {}
            }
        });
        self.crumbs.add_controller(click);

        let weak = Rc::downgrade(self);
        self.filter.connect_search_changed(move |e| {
            if weak.upgrade().is_some_and(|p| !p.drawing.get() && p.now.borrow().as_ref().is_some_and(|p| p.filter != e.text())) {
                user::filter(n, &e.text());
            }
        });
        let keys = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gdk::Key::Down {
                return glib::Propagation::Proceed;
            }
            user::filter_close(n, true);
            glib::Propagation::Stop
        });
        self.filter.add_controller(keys);
        self.filter.connect_activate(move |_| user::filter_close(n, true));
        self.filter.connect_stop_search(move |_| user::filter_close(n, false));
        let weak = Rc::downgrade(self);
        self.narrow.connect_search_mode_enabled_notify(move |b| {
            if !b.is_search_mode() && weak.upgrade().is_some_and(|p| !p.drawing.get()) {
                user::filter_close(n, false);
            }
        });
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        click.connect_pressed(|g, _, x, y| g.widget().into_iter().for_each(|w| user::status_menu(layout::at(&w, x, y))));
        self.status.add_controller(click);
    }

    /// A button of the page that says why there is no list.
    fn way(&self, b: &Btn) -> gtk::Button {
        let w = gtk::Button::builder().label(&b.label).css_classes(["pill"]).build();
        match b.kind {
            BtnKind::Plain => {}
            BtnKind::Primary => w.add_css_class("suggested-action"),
            BtnKind::Danger => w.add_css_class("destructive-action"),
        }
        let (n, id) = (self.n, b.id.clone());
        w.connect_clicked(move |_| user::way(n, &id));
        w
    }

    fn pointer(self: &Rc<Self>) {
        let n = self.n;
        // A click anywhere makes this the active pane.
        let touch = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        touch.connect_pressed(move |g, _, x, y| {
            let Some(w) = g.widget() else { return };
            match g.current_button() {
                8 => user::back(n),
                9 => user::forward(n),
                _ => {
                    let on: Vec<_> = std::iter::successors(w.pick(x, y, gtk::PickFlags::DEFAULT), |w| w.parent()).take_while(|o| *o != w).collect();
                    if on.iter().any(|w| w.is::<gtk::Editable>()) {
                        return;
                    }
                    if on.iter().any(|w| w.is::<adw::TabBar>()) {
                        // A tab takes the keyboard when it is pressed; the files get it.
                        glib::idle_add_local_once(move || {
                            user::touch(n);
                            user::search_leave();
                        });
                    } else {
                        user::touch(n);
                    }
                }
            }
        });
        self.widget.add_controller(touch);

        let rows = self.files.last_child().expect("the rows of the list");
        for view in [&rows, self.grid.upcast_ref(), self.here.upcast_ref()] {
            self.list.hits(view, Hits {
                press: Box::new(move |row, ctrl, shift| user::press(n, row, ctrl, shift)),
                release: Box::new(move |row, ctrl, shift| user::release(n, row, ctrl, shift)),
                open: Box::new(move |row| user::open(n, row)),
                menu: Box::new(move |row, at| user::menu(n, row, at)),
                drag: Some(Box::new(move |row, at, shift, end| if end { user::drop(at, shift) } else { user::drag(n, row, at, shift) })),
            });
        }
        // The keyboard comes here by GTK's own ways too.
        let come = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        come.connect_enter(move |_| {
            if weak.upgrade().is_some_and(|p| !p.drawing.get() && !p.is_active()) {
                user::touch(n);
            }
        });
        self.pages.add_controller(come);
        let menu = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Rc::downgrade(self);
        menu.connect_key_pressed(move |_, key, _, held| {
            let wanted = key == gdk::Key::Menu || key == gdk::Key::F10 && held.contains(gdk::ModifierType::SHIFT_MASK);
            let Some(p) = weak.upgrade().filter(|_| wanted) else { return glib::Propagation::Proceed };
            user::keys_menu(n, p.below_current());
            glib::Propagation::Stop
        });
        self.pages.add_controller(menu);
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(|t, files, x, y| {
            let (Some(w), Ok(files)) = (t.widget(), files.get::<gdk::FileList>()) else { return false };
            let all: Vec<_> = files.files().iter().filter_map(|f| f.path()).collect();
            user::drop_files(&all, layout::at(&w, x, y), false);
            !all.is_empty()
        });
        self.pages.add_controller(drop);
    }

    /// Where the menu opens that a key asks for: below the row of the keyboard.
    fn below_current(&self) -> (f32, f32) {
        let view = self.keyboard.view().unwrap_or_else(|| self.pages.clone().upcast());
        let line = self.list.line(&view, self.keyboard.current()).and_then(|l| l.compute_bounds(&view));
        let y = line.map_or(40.0, |b| f64::from(b.y() + b.height()).clamp(0.0, view.height().into()));
        layout::at(&view, 40.0, y)
    }

    /// The titles of the columns: GTK moves them and says what is sorted by, the lines between them are dragged here.
    fn heads_heard(self: &Rc<Self>) {
        let n = self.n;
        let weak = Rc::downgrade(self);
        self.files.sorter().expect("the sorter of the columns").connect_changed(move |s, _| {
            let Some(p) = weak.upgrade().filter(|p| !p.drawing.get()) else { return };
            let by = s.downcast_ref::<gtk::ColumnViewSorter>().and_then(|s| s.primary_sort_column());
            if let Some(id) = by.and_then(|c| p.id_of(&c)) {
                user::head(n, &id);
            }
        });
        let weak = Rc::downgrade(self);
        self.files.columns().connect_items_changed(move |all, at, _, added| {
            let Some(p) = weak.upgrade().filter(|p| added == 1 && !p.drawing.get()) else { return };
            let Some(id) = all.item(at).and_downcast::<gtk::ColumnViewColumn>().and_then(|c| p.id_of(&c)) else { return };
            // In the middle of what is at its new place still.
            let x = p.now.borrow().as_ref().map(|now| {
                let width = |c: &draw::Column| if c.width > 0.0 { c.width } else { now.name_width };
                now.columns.iter().take(at as usize).map(width).sum::<f32>() + 1.0
            });
            x.into_iter().for_each(|x| user::head_moved(n, &id, x));
        });
        let head = self.files.first_child().expect("the titles of the list");
        let menu = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Rc::downgrade(self);
        menu.connect_pressed(move |g, _, x, y| {
            let Some((p, head)) = weak.upgrade().zip(g.widget()) else { return };
            let ends = p.ends(&head);
            if let Some(c) = p.now.borrow().as_ref().and_then(|now| now.columns.get(ends.iter().take_while(|e| **e < x).count()).cloned()) {
                user::head_menu(n, &c.id, layout::at(&head, x, y));
            }
        });
        head.add_controller(menu);
        let over = gtk::EventControllerMotion::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Rc::downgrade(self);
        over.connect_motion(move |c, x, _| {
            if let Some((p, head)) = weak.upgrade().zip(c.widget()) {
                head.set_cursor_from_name(p.edge(&head, x).map(|_| "col-resize"));
            }
        });
        head.add_controller(over);
        let drag = gtk::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let column = Rc::new(Cell::new(None));
        let (weak, c) = (Rc::downgrade(self), column.clone());
        drag.connect_drag_begin(move |g, x, _| {
            c.set(weak.upgrade().zip(g.widget()).and_then(|(p, head)| p.edge(&head, x)));
            g.set_state(if c.get().is_some() { gtk::EventSequenceState::Claimed } else { gtk::EventSequenceState::Denied });
        });
        let twice = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let (weak, moved) = (Rc::downgrade(self), column.clone());
        twice.connect_pressed(move |g, times, x, _| {
            if times == 2
                && let Some(c) = weak.upgrade().zip(g.widget()).and_then(|(p, head)| p.edge(&head, x))
            {
                // The same press begins to move the line, too.
                let moved = moved.clone();
                glib::idle_add_local_once(move || {
                    moved.set(None);
                    user::head_fit(n, c);
                });
            }
        });
        // Part of the same press.
        twice.group_with(&drag);
        head.add_controller(twice);
        let c = column.clone();
        drag.connect_drag_update(move |_, by, _| c.get().into_iter().for_each(|c| user::head_width(n, c, by as f32, false)));
        drag.connect_drag_end(move |_, by, _| column.take().into_iter().for_each(|c| user::head_width(n, c, by as f32, true)));
        head.add_controller(drag);
    }

    /// As style.css has the fonts of a list.
    pub fn text_width(&self, text: &str, of: ListText) -> f32 {
        let l = self.files.create_pango_layout(Some(text));
        let all = pango::AttrList::new();
        all.insert(pango::AttrFontFeatures::new("tnum"));
        match of {
            ListText::Cell => {}
            ListText::Mono => {
                all.insert(pango::AttrString::new_family("monospace"));
                all.insert(pango::AttrFloat::new_scale(0.9));
            }
            ListText::Title => {
                all.insert(pango::AttrFloat::new_scale(0.82));
                all.insert(pango::AttrInt::new_weight(pango::Weight::Semibold));
            }
        }
        l.set_attributes(Some(&all));
        // The arrow is as large as a small icon.
        l.pixel_size().0 as f32 + if of == ListText::Title { 20.0 } else { 0.0 }
    }

    /// Where the columns end, in the row of titles.
    fn ends(&self, head: &gtk::Widget) -> Vec<f64> {
        let titles = std::iter::successors(head.first_child(), |c| c.next_sibling()).filter(|c| c.is_mapped());
        titles.filter_map(|t| t.compute_bounds(head)).map(|b| f64::from(b.x() + b.width())).collect()
    }

    /// The column that begins at this place of the titles.
    fn edge(&self, head: &gtk::Widget, x: f64) -> Option<usize> {
        let ends = self.ends(head);
        ends.iter().take(ends.len().saturating_sub(1)).position(|e| (x - e).abs() <= 5.0).map(|c| c + 1)
    }

    fn id_of(&self, column: &gtk::ColumnViewColumn) -> Option<String> {
        self.columns.borrow().iter().find(|(_, c)| c == column).map(|(id, _)| id.clone())
    }

    // ---- drawing -----------------------------------------------------------------------------------

    pub fn show(self: &Rc<Self>, p: &draw::Pane, s: &Spot) {
        self.status.set_label(&s.status);
        let was = self.now.replace(Some(p.clone()));
        if was.as_ref() != Some(p) {
            self.drawing.set(true);
            self.draw(p, was.as_ref());
            self.drawing.set(false);
        }
        let (row, top) = self.ticks.replace((s.scroll_tick, s.top_tick));
        self.keyboard.follow(s.scroll_row.max(0) as u32, row != s.scroll_tick || top != s.top_tick);
    }

    fn draw(self: &Rc<Self>, p: &draw::Pane, was: Option<&draw::Pane>) {
        class(&self.widget, "active", p.active);
        class(&self.pages, "drop", p.drop);
        if was.is_none_or(|w| w.tabs != p.tabs) {
            self.tabs(&p.tabs);
        }
        if was.is_none_or(|w| w.crumbs != p.crumbs) {
            self.crumbs(&p.crumbs);
        }
        if was.is_none_or(|w| w.columns != p.columns) {
            self.heads(&p.columns);
        }
        theme::row_height(p.row_height);
        self.list.show(&p.rows);
        if was.is_none_or(|w| w.before != p.before || w.mode != p.mode) {
            self.enclosing(&p.before);
        }
        if was.is_none_or(|w| w.after != p.after) {
            self.after.show(&p.after);
        }
        if was.is_none_or(|w| w.mode != p.mode || w.state != p.state) {
            self.keyboard.hold();
        }
        self.seen(p.mode);
        self.views.set_visible_child_name(match p.mode {
            ViewMode::List => "list",
            ViewMode::Icons => "icons",
            ViewMode::Columns => "columns",
        });
        self.pages.set_visible_child_name(match p.state {
            PaneState::List => "list",
            PaneState::Loading => "loading",
            PaneState::Message => "message",
        });
        for (page, text) in [(&self.empty, &p.empty), (&self.message, &p.message)] {
            let (title, more) = text.split_once('\n').unwrap_or((text, ""));
            page.set_title(title);
            page.set_description(Some(glib::markup_escape_text(more)).filter(|m| !m.is_empty()).as_deref());
        }
        self.empty.set_visible(!p.empty.is_empty());
        if p.state == PaneState::Message && was.is_none_or(|w| w.ways != p.ways) {
            self.message.set_icon_name(icons::sign(&p.message_icon).icon_name().as_deref());
            crate::bottom::fill(&self.ways, p.ways.iter().map(|b| self.way(b)));
        }
        self.status.set_visible(p.status_bar);
        self.place.set_visible_child_name(if p.editing { "path" } else { "crumbs" });
        if p.editing && was.is_none_or(|w| !w.editing) {
            self.path.set_text(&p.path);
            self.path.grab_focus();
        }
        if self.filter.text() != p.filter {
            self.filter.set_text(&p.filter);
            self.filter.set_position(-1);
        }
        self.narrow.set_search_mode(p.filtering);
        if p.filtering && was.is_none_or(|w| !w.filtering) {
            self.filter.grab_focus();
            self.filter.set_position(-1);
        }
    }

    /// The rows of a view that nobody sees are not made: only the one that is shown has the model.
    fn seen(&self, mode: ViewMode) {
        let (none, rows) = (None::<&crate::list::Model>, Some(&self.list.model));
        // Empty first, so that there are never the rows of two.
        if mode != ViewMode::List && self.files.model().is_some() {
            self.files.set_model(none);
        }
        if mode != ViewMode::Icons && self.grid.model().is_some() {
            self.grid.set_model(none);
        }
        if mode != ViewMode::Columns && self.here.model().is_some() {
            self.here.set_model(none);
        }
        // Setting the same model again would make the rows anew.
        match mode {
            ViewMode::List => if self.files.model().is_none() { self.files.set_model(rows) },
            ViewMode::Icons => if self.grid.model().is_none() { self.grid.set_model(rows) },
            ViewMode::Columns => if self.here.model().is_none() { self.here.set_model(rows) },
        }
    }

    /// The folders that this one is in. The nearest one is at the left edge, so that this one and the selected one are in sight.
    fn enclosing(&self, all: &[Vec<Entry>]) {
        let none = self.before.len() - all.len().min(self.before.len());
        for (at, side) in self.before.iter().enumerate() {
            side.widget.set_visible(at >= none);
            at.checked_sub(none).and_then(|n| all.get(n)).into_iter().for_each(|rows| side.show(rows));
        }
        let nearest = self.before[2].widget.clone();
        let placed = Cell::new(false);
        // The first call is before the new columns have their places.
        self.columns_view.add_tick_callback(move |s, _| {
            if !placed.replace(true) {
                return glib::ControlFlow::Continue;
            }
            let to = nearest.parent().filter(|_| nearest.is_visible()).and_then(|row| nearest.compute_bounds(&row)).map_or(0.0, |b| f64::from(b.x()));
            let a = s.hadjustment();
            a.set_value(to.min(a.upper() - a.page_size()).max(0.0));
            glib::ControlFlow::Break
        });
    }

    /// The pages of the bar as the tabs are: the one that is gone or new, and the texts.
    fn tabs(self: &Rc<Self>, tabs: &[draw::Tab]) {
        let v = &self.view;
        let same = |n: usize| tabs.get(n).is_some_and(|t| v.nth_page(n as i32).title() == t.title);
        let changed = v.n_pages() as usize != tabs.len();
        while v.n_pages() as usize > tabs.len() {
            let gone = (0..tabs.len()).find(|n| !same(*n)).unwrap_or(tabs.len());
            v.close_page(&v.nth_page(gone as i32));
        }
        while (v.n_pages() as usize) < tabs.len() {
            let new = (0..v.n_pages() as usize).find(|n| !same(*n)).unwrap_or(v.n_pages() as usize);
            v.insert(&gtk::Box::default(), new as i32);
        }
        let set = |old: glib::GString, new: &str| old != new;
        for (n, t) in tabs.iter().enumerate() {
            let page = v.nth_page(n as i32);
            if set(page.title(), &t.title) {
                page.set_title(&t.title);
            }
            page.set_tooltip(&glib::markup_escape_text(&t.tip));
            let colour = t.colour.or(self.text.get());
            page.set_icon(colour.and_then(|c| icons::file(&t.icon, c)).as_ref());
            page.set_indicator_icon(self.text.get().filter(|_| t.pinned).and_then(|c| icons::file("view-pin-symbolic", c)).as_ref());
            page.set_indicator_tooltip(if t.pinned { words::PINNED } else { "" });
            if t.on && v.selected_page().as_ref() != Some(&page) {
                v.set_selected_page(&page);
            }
        }
        // A pane keeps one tab: the only one has no button to close it.
        class(&self.bar, "one-tab", tabs.len() < 2);
        self.dress_tabs();
        if changed {
            // libadwaita makes the parts of a new tab a little later.
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || weak.upgrade().into_iter().for_each(|p| p.dress_tabs()));
        }
    }

    /// Each tab has the colour of its page and its title at the left.
    fn dress_tabs(&self) {
        let now = self.now.borrow();
        let tabs = now.as_ref().map(|p| p.tabs.as_slice()).unwrap_or_default();
        let wide = self.bar.expands_tabs();
        each(self.bar.upcast_ref(), &mut |w| {
            if w.type_().name() == "AdwTab" {
                let tab = page_of(w).and_then(|p| tabs.get(self.view.page_position(&p) as usize));
                theme::plain(w);
                tab.and_then(|t| t.colour).into_iter().for_each(|c| w.add_css_class(&theme::tint(c)));
            } else if w.type_().name() == "AdwFadingLabel" {
                align_title(w, wide);
            }
        });
    }

    /// The colours are other ones, and with them all that is made of them.
    pub fn colours(self: &Rc<Self>, t: &draw::Theme) {
        self.text.set(t.text);
        self.bar.set_expand_tabs(t.wide_tabs);
        self.list.again();
        self.before.iter().chain([&self.after]).for_each(|s| s.list.again());
        let now = self.now.borrow().as_ref().map(|p| p.tabs.clone());
        if let Some(tabs) = now {
            self.drawing.set(true);
            self.tabs(&tabs);
            self.drawing.set(false);
        }
    }

    /// The full path, one button per folder: "/ var / www / site".
    fn crumbs(&self, all: &[draw::Crumb]) {
        while let Some(c) = self.crumbs.first_child() {
            self.crumbs.remove(&c);
        }
        let n = self.n;
        for (i, c) in all.iter().enumerate() {
            if i > 1 {
                self.crumbs.append(&gtk::Label::builder().label("/").css_classes(["crumb-sep"]).build());
            }
            let b = gtk::Button::builder().label(&c.text).tooltip_text(&c.tip).css_classes(["flat"]).build();
            b.connect_clicked(move |_| user::crumb(n, i));
            self.crumbs.append(&b);
        }
        // Of a long path the end is in view.
        if let Some(scroll) = self.crumbs.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
            glib::idle_add_local_once(move || scroll.hadjustment().set_value(scroll.hadjustment().upper()));
        }
    }

    /// The columns with their order, widths and the arrow of the one that is sorted by.
    fn heads(self: &Rc<Self>, all: &[draw::Column]) {
        let shown = self.files.columns();
        for (at, c) in all.iter().enumerate() {
            let there = self.columns.borrow().iter().find(|(id, _)| *id == c.id).map(|(_, c)| c.clone());
            let column = there.unwrap_or_else(|| {
                let made = self.column(c);
                self.columns.borrow_mut().push((c.id.clone(), made.clone()));
                made
            });
            column.set_title(Some(&c.title));
            column.set_expand(c.width <= 0.0);
            column.set_fixed_width(if c.width > 0.0 { c.width as i32 } else { -1 });
            if shown.item(at as u32).as_ref() != Some(column.upcast_ref()) {
                if column.column_view().is_some() {
                    self.files.remove_column(&column);
                }
                self.files.insert_column(at as u32, &column);
            }
            if c.sort != Sort::None {
                self.files.sort_by_column(Some(&column), if c.sort == Sort::Down { gtk::SortType::Descending } else { gtk::SortType::Ascending });
            }
        }
        while let Some(c) = shown.item(all.len() as u32).and_downcast::<gtk::ColumnViewColumn>() {
            self.files.remove_column(&c);
        }
    }

    fn column(self: &Rc<Self>, c: &draw::Column) -> gtk::ColumnViewColumn {
        let cells = if c.width <= 0.0 { name_cells(&self.list, true) } else if c.tags { tag_cells(&self.list) } else { self.text_cells(c) };
        // Only its arrow is wanted: shellship-ui sorts.
        let sorter = gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal);
        gtk::ColumnViewColumn::builder().factory(&cells).sorter(&sorter).build()
    }

    fn text_cells(self: &Rc<Self>, c: &draw::Column) -> gtk::SignalListItemFactory {
        let (right, mono, id, me) = (c.right, c.mono, c.id.clone(), Rc::downgrade(self));
        let make = move || {
            let l = gtk::Label::builder().xalign(if right { 1.0 } else { 0.0 }).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["meta"]).build();
            class(&l, "mono", mono);
            l
        };
        self.list.factory(make, move |l: &gtk::Label, e, _| {
            let at = me.upgrade().and_then(|p| p.now.borrow().as_ref()?.columns.iter().position(|c| c.id == id));
            l.set_label(at.and_then(|at| e.cells.get(at)).map_or("", String::as_str));
        })
    }
}

// ---- the parts of a tab, which libadwaita does not give ---------------------------------------------

fn each(w: &gtk::Widget, f: &mut impl FnMut(&gtk::Widget)) {
    f(w);
    std::iter::successors(w.first_child(), |c| c.next_sibling()).for_each(|c| each(&c, f));
}

fn page_of(tab: &gtk::Widget) -> Option<adw::TabPage> {
    tab.find_property("page").and_then(|_| tab.property::<Option<adw::TabPage>>("page"))
}

/// The right edge of the last tab in `row`.
fn last_tab_end(bar: &gtk::Widget, row: &gtk::Widget) -> Option<i32> {
    let mut end = None;
    each(bar, &mut |w| {
        if w.type_().name() == "AdwTab" && w.is_mapped() {
            let right = w.compute_bounds(row).filter(|b| b.width() > 0.0).map(|b| (b.x() + b.width()).round() as i32);
            end = end.max(right);
        }
    });
    end
}

/// AdwTab centres icon and title as a group whenever the title is narrower than the tab (and has no setting for it), so each
/// title reports a natural width above the largest tab and draws its text from the start; AdwFadingLabel then clips it.
fn align_title(w: &gtk::Widget, wide: bool) {
    if w.find_property("align").is_some() {
        w.set_property("align", 0.0f32);
    }
    if let Some(label) = w.first_child().and_downcast::<gtk::Label>() {
        label.set_xalign(0.0);
        label.set_size_request(layout::chars(if wide { 200 } else { 32 }), -1);
    }
}

// ---- a file in the three views -----------------------------------------------------------------------

fn picture(e: &Entry) -> String {
    match e.icon.as_str() {
        "folder" | "folder-up" => theme::folder_icon(),
        "down" => "pan-down-symbolic".into(),
        "right" => "pan-end-symbolic".into(),
        own => own.into(),
    }
}

/// Picture and name, and how both look for this one. They are the first two in every cell.
fn name(b: &gtk::Box, e: &Entry) {
    let image = b.first_child().and_downcast::<gtk::Image>().expect("a picture");
    let label = image.next_sibling().and_downcast::<gtk::Label>().expect("a name");
    image.set_icon_name(Some(&picture(e)));
    label.set_label(&if e.sign.is_empty() { e.name.clone() } else { format!("{}  {}", e.name, e.sign) });
    b.set_tooltip_text(Some(e.tip.as_str()).filter(|t| !t.is_empty()));
    theme::plain(&label);
    class(&label, "marked", !e.sign.is_empty());
    // On a selection it is as the others.
    e.sign_colour.filter(|_| !e.selected).into_iter().for_each(|c| label.add_css_class(&theme::tint(c)));
    class(b, "hidden-file", e.dim);
    class(b, "group-title", e.header);
    if b.is_mapped() {
        mark_row(b);
    }
}

/// The row of a group's title has a background too; rows are used again for other entries. Only for a box on the screen: GTK
/// fills a new row before it has a parent, and a reference taken and dropped then frees the row.
fn mark_row(b: &gtk::Box) {
    let row = std::iter::successors(b.parent(), |w| w.parent()).take(3).find(|w| matches!(w.css_name().as_str(), "row" | "child"));
    row.into_iter().for_each(|row| class(&row, "group-title", b.has_css_class("group-title")));
}

fn cell(b: gtk::Box, size: i32, label: &gtk::Label) -> gtk::Box {
    b.append(&gtk::Image::builder().pixel_size(size).build());
    b.append(label);
    b.connect_map(mark_row);
    b
}

/// Big icon above the name.
fn icon_cells(list: &Rc<List<Entry>>) -> gtk::SignalListItemFactory {
    let make = || {
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).width_request(TILE as i32 - 8).css_classes(["shellship-icon-item"]).build();
        let label = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::Middle).justify(gtk::Justification::Center).max_width_chars(14).build();
        cell(b, PICTURE[1], &label)
    };
    list.factory(make, |b: &gtk::Box, e, _| name(b, e))
}

/// Picture and name in a line: with the tags in the list with columns, else with a sign that a folder has more.
fn name_cells(list: &Rc<List<Entry>>, tags: bool) -> gtk::SignalListItemFactory {
    let make = move || {
        let label = gtk::Label::builder().xalign(0.0).hexpand(!tags).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
        let b = cell(layout::line(1), if tags { PICTURE[0] } else { PICTURE[2] }, &label);
        b.append(&tag_dots());
        if !tags {
            b.append(&gtk::Image::builder().icon_name("go-next-symbolic").pixel_size(12).css_classes(["dim-label"]).build());
        }
        b
    };
    list.factory(make, move |b: &gtk::Box, e, _| {
        name(b, e);
        let (last, dots) = (b.last_child().expect("the last"), if tags { b.last_child() } else { b.last_child().and_then(|l| l.prev_sibling()) });
        if !tags {
            last.set_visible(["folder", "folder-up"].contains(&e.icon.as_str()));
        }
        show_tags(&dots.and_downcast::<gtk::Box>().expect("the tags"), e);
    })
}

fn tag_dots() -> gtk::Box {
    gtk::Box::builder().spacing(layout::half()).valign(gtk::Align::Center).css_classes(["shellship-tags"]).build()
}

fn show_tags(dots: &gtk::Box, e: &Entry) {
    while let Some(c) = dots.first_child() {
        dots.remove(&c);
    }
    e.tags.iter().for_each(|t| dots.append(&crate::menu::dot(*t)));
}

/// The column that has only them.
fn tag_cells(list: &Rc<List<Entry>>) -> gtk::SignalListItemFactory {
    list.factory(tag_dots, |b: &gtk::Box, e, _| show_tags(b, e))
}
