//! The two panes. Each pane is a tab strip; each tab browses one folder,
//! local or on a server, with back/forward history, sortable columns,
//! hidden files on demand, live reload (local folders) and error pages.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::layout;
use crate::fmt;
use crate::settings::{self, Change};
use crate::vfs::{self, FileEntry, Location, Server};
use shellship_model::actions::{self, Facts};
use shellship_model::arrange;
use shellship_model::history::{Narrow, TypeAhead};
use shellship_model::sizes::Sizes;
use shellship_model::tablook::{self, Look as TabLook};
use shellship_model::views::{self, Group, Groups, Header, View};

/// Window-wide state the panes share.
pub struct Ctx {
    pub toasts: adw::ToastOverlay,
    /// Sync Browsing: entering or leaving a folder in one pane does the same in the other.
    pub sync_browsing: Cell<bool>,
    /// Shows the options of the active tab's folder in the menus and buttons.
    follow: RefCell<Option<Follower>>,
    active: Cell<usize>,
    /// The left or upper one first.
    panes: RefCell<Vec<Rc<Pane>>>,
    split: gtk::Paned,
    /// Mark Differences is on.
    marking: Cell<bool>,
}

/// Gets the options of the active tab's folder, and the look of the tab.
type Follower = Box<dyn Fn(&View, &TabLook)>;

impl Ctx {
    pub fn new(toasts: &adw::ToastOverlay) -> Rc<Ctx> {
        let ctx = Rc::new(Ctx { toasts: toasts.clone(), sync_browsing: Cell::new(false), follow: RefCell::default(), active: Cell::new(0), panes: RefCell::default(), split: crate::window::panes(), marking: Cell::new(false) });
        let weak = Rc::downgrade(&ctx);
        settings::listen(move |change| {
            let Some(ctx) = weak.upgrade() else { return false };
            if change == Change::Layout {
                ctx.arrange();
            }
            true
        });
        let weak = Rc::downgrade(&ctx);
        crate::conn::watch(move |server, status| {
            let Some(ctx) = weak.upgrade() else { return false };
            if status == crate::conn::Status::Online
                && let Some(text) = shellship_model::protocol::notice(server)
            {
                ctx.toast(&text);
            }
            true
        });
        ctx
    }

    pub fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(4).build());
    }

    pub fn pane(&self, i: usize) -> Rc<Pane> {
        self.panes.borrow()[i].clone()
    }

    pub fn active_pane(&self) -> Rc<Pane> {
        self.pane(self.active.get())
    }

    pub fn active_tab(&self) -> Option<Rc<Tab>> {
        self.active_pane().current()
    }

    pub fn activate(&self, index: usize) {
        if self.active.replace(index) != index && settings::get().panes == "one" {
            self.arrange();
        }
        for (i, p) in self.panes.borrow().iter().enumerate() {
            if i == index {
                p.root.add_css_class("active");
            } else {
                p.root.remove_css_class("active");
            }
        }
        self.show_state();
    }

    /// Call `f` with the options of the active tab's folder, now and after each change.
    pub fn follow(&self, f: impl Fn(&View, &TabLook) + 'static) {
        *self.follow.borrow_mut() = Some(Box::new(f));
        self.show_state();
    }

    fn show_state(&self) {
        if let (Some(f), Some(t)) = (&*self.follow.borrow(), self.active_tab()) {
            f(&t.view(), &t.tab_look());
        }
    }

    pub fn split(&self) -> &gtk::Paned {
        &self.split
    }

    /// Put the panes where the settings say.
    pub fn arrange(&self) {
        let how = settings::get().panes;
        let panes = self.panes.borrow().clone();
        let [first, second] = panes.as_slice() else { return };
        if self.split.start_child().as_ref() != Some(first.root.upcast_ref()) {
            self.split.set_start_child(None::<&gtk::Widget>);
            self.split.set_end_child(None::<&gtk::Widget>);
            self.split.set_start_child(Some(&first.root));
            self.split.set_end_child(Some(&second.root));
        }
        self.split.set_orientation(if how == "stacked" { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
        for (i, p) in panes.iter().enumerate() {
            p.root.set_visible(how != "one" || i == self.active.get());
            p.status.set_visible(settings::get().status_bar);
        }
    }

    /// The left pane goes to the right, and the active one stays active.
    pub fn swap(&self) {
        self.panes.borrow_mut().swap(0, 1);
        self.active.set(1 - self.active.get());
        // The widths of the columns belong to the side.
        self.all_tabs().iter().for_each(|t| t.apply_columns());
        self.arrange();
        self.activate(self.active.get());
        self.active_pane().focus();
    }

    pub fn mark_differences(&self, on: bool) {
        self.marking.set(on);
        if !on {
            self.all_tabs().iter().for_each(|t| t.set_marks(&HashMap::new()));
        }
        self.compare();
    }

    /// Mark what differs between the two tabs that are shown.
    fn compare(&self) {
        if !self.marking.get() {
            return;
        }
        let panes = self.panes.borrow().clone();
        let tabs: Vec<_> = panes.iter().filter_map(|p| p.current()).collect();
        let [a, b] = tabs.as_slice() else { return };
        // A list that is not there yet, or can't be read, says nothing about the other.
        if !a.listed() || !b.listed() {
            a.set_marks(&HashMap::new());
            b.set_marks(&HashMap::new());
            return;
        }
        let (here, there) = (a.all_entries(), b.all_entries());
        a.set_marks(&shellship_model::marks::compare(&here, &there));
        b.set_marks(&shellship_model::marks::compare(&there, &here));
    }

    /// Change how the active tab's folder is shown, and those with the same options.
    pub fn change_view(&self, f: impl FnOnce(&mut View)) {
        if let Some(t) = self.active_tab() {
            let loc = t.loc.borrow().clone();
            views::update(Some(&loc), f);
        }
    }

    pub fn other(&self) -> Rc<Pane> {
        self.pane(1 - self.active.get())
    }

    pub fn all_tabs(&self) -> Vec<Rc<Tab>> {
        self.panes.borrow().iter().flat_map(|p| p.tabs.borrow().clone()).collect()
    }

    /// Show only items tagged `tag` in the active tab (None shows everything).
    pub fn set_tag_filter(&self, tag: Option<String>) {
        if let Some(t) = self.active_tab() {
            t.narrow.borrow_mut().tag = tag;
            t.regroup();
            t.update_empty();
            t.update_status();
        }
    }

    /// Reload every tab showing `loc` (after a job changed it).
    pub fn refresh(&self, loc: &Location) {
        for t in self.all_tabs() {
            if *t.loc.borrow() == *loc {
                t.reload();
            }
        }
    }

    /// Close a server's connection and reload its tabs (they reconnect).
    pub fn reconnect(&self, server: &Server) {
        crate::conn::disconnect(server);
        for t in self.all_tabs() {
            if t.loc.borrow().server() == Some(server) {
                t.reload();
            }
        }
    }

    /// Close a server's connection; its tabs say so and offer to reconnect.
    pub fn disconnect(&self, server: &Server) {
        crate::conn::disconnect(server);
        for t in self.all_tabs() {
            if t.loc.borrow().server() == Some(server) {
                t.show_error(&format!("Disconnected from {}.", server.label()), true);
            }
        }
    }

    /// Open locations per pane (for the next start).
    pub fn session(&self) -> Vec<(Vec<String>, u32)> {
        self.panes
            .borrow()
            .iter()
            .map(|p| {
                let tabs = p.tabs_in_order().iter().map(|t| t.tab_look().join(&t.loc.borrow().encode())).collect();
                let selected = p.view.selected_page().map(|pg| p.view.page_position(&pg) as u32).unwrap_or(0);
                (tabs, selected)
            })
            .collect()
    }

    /// A favorite, by its id. A pair has a folder for each pane.
    pub fn go_to(&self, id: &str, new_tab: bool) {
        let Some((loc, right)) = shellship_model::places::decode(id) else { return };
        let active = self.active_index();
        let both = right.is_some();
        if both {
            shellship_model::places::show_both_panes();
        }
        for (n, loc) in std::iter::once(loc).chain(right).enumerate() {
            let pane = self.pane(if both { n } else { active });
            // Same device: go there in the current tab. Another server (or this
            // computer from a server tab) opens a tab, so the open connections stay.
            match pane.current() {
                Some(t) if !new_tab && t.loc.borrow().server() == loc.server() => t.navigate(loc),
                _ => drop(pane.open_tab(loc)),
            }
        }
        self.activate(active);
    }

    pub fn active_index(&self) -> usize {
        self.active.get()
    }
}

// ---- pane ------------------------------------------------------------------------

pub struct Pane {
    pub root: gtk::Box,
    pub view: adw::TabView,
    status: gtk::Label,
    tabs: RefCell<Vec<Rc<Tab>>>,
    ctx: Weak<Ctx>,
}

impl Pane {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<Pane> {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-pane"]).width_request(layout::chars(38)).build();
        let view = adw::TabView::new();
        let bar = adw::TabBar::builder().view(&view).autohide(false).expand_tabs(false).build();
        let status = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["panestatus"]).build();
        // Tabs are created when pages are attached: align their titles once they exist.
        let b = bar.downgrade();
        view.connect_page_attached(move |_, _, _| {
            let b = b.clone();
            glib::idle_add_local_once(move || {
                if let Some(b) = b.upgrade() {
                    left_align_titles(&b);
                    colour_tabs(b.upcast_ref());
                }
            });
        });
        bar.connect_map(left_align_titles);
        // A pane keeps one tab: the only one has no button to close it.
        let weak = bar.downgrade();
        view.connect_n_pages_notify(move |v| {
            let Some(b) = weak.upgrade() else { return };
            if v.n_pages() < 2 { b.add_css_class("one-tab") } else { b.remove_css_class("one-tab") }
        });
        let weak = bar.downgrade();
        let width = move || {
            let Some(b) = weak.upgrade() else { return false };
            let wide = settings::peek(shellship_model::theme::wide_tabs);
            b.set_expand_tabs(wide);
            title_width(&b, wide);
            if wide {
                b.add_css_class("wide");
            } else {
                b.remove_css_class("wide");
            }
            true
        };
        width();
        settings::listen(move |change| change != Change::Theme || width());
        let row = gtk::Overlay::builder().child(&bar).build();
        root.append(&row);
        root.append(&view);
        root.append(&status);
        crate::menus::on_status_bar(&status);
        let pane = Rc::new(Pane { root, view, status, tabs: RefCell::new(Vec::new()), ctx: Rc::downgrade(ctx) });

        // "+" after the tabs. A click makes this the active pane first.
        let weak = Rc::downgrade(&pane);
        let menu = move || {
            let remote = weak.upgrade().and_then(|p| p.current()).is_some_and(|t| t.loc.borrow().server().is_some());
            crate::actions::menu(shellship_model::actions::new_tab_menu(remote))
        };
        let add = gtk::MenuButton::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("New Tab")
            .css_classes(["flat", "shellship-tab-add"])
            .build();
        let m = menu.clone();
        add.set_create_popup_func(move |b| {
            let popover = gtk::PopoverMenu::from_model_full(&m(), gtk::PopoverMenuFlags::NESTED);
            crate::sites::fill(&popover);
            b.set_popover(Some(&popover));
        });
        crate::layout::quiet(&add);
        // Its place at the end of the row is kept free of tabs, and it is beside the last one while there is more room.
        let kept = gtk::Box::builder().width_request(PLUS + GAP).build();
        bar.set_end_action_widget(Some(&kept));
        add.set_widget_name("new-tab");
        row.add_overlay(&add);
        row.connect_get_child_position(|row, add| {
            let (_, height, ..) = add.measure(gtk::Orientation::Vertical, -1);
            let place = arrange::new_tab(row.child().and_then(|bar| last_tab_end(&bar, row.upcast_ref())), GAP, row.width() - GAP, PLUS, GAP);
            Some(gdk::Rectangle::new(place, (row.height() - height) / 2, PLUS, height))
        });
        // Double-click on the bar's empty space: the same menu, at the pointer.
        let dbl = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
        dbl.connect_pressed(move |g, n, x, y| {
            let Some(bar) = g.widget() else { return };
            let on_tab_or_button = bar.pick(x, y, gtk::PickFlags::DEFAULT).is_some_and(|w| {
                std::iter::successors(Some(w), |w| w.parent())
                    .take_while(|w| *w != bar)
                    .any(|w| w.type_().name() == "AdwTab" || w.is::<gtk::Button>() || w.is::<gtk::MenuButton>())
            });
            if n == 2 && !on_tab_or_button {
                crate::menus::popup_at(&bar, &menu(), x, y);
            }
        });
        bar.add_controller(dbl);

        // A click anywhere makes this the active pane. The tabs and the status bar
        // take no keys, so the files get them.
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&pane);
        click.connect_pressed(move |g, _, x, y| {
            let (Some(p), Some(root)) = (weak.upgrade(), g.widget()) else { return };
            p.activate();
            let on = std::iter::successors(root.pick(x, y, gtk::PickFlags::DEFAULT), |w| w.parent()).take_while(|w| *w != root);
            let on: Vec<_> = on.collect();
            let button = on.iter().any(|w| w.is::<gtk::Button>() || w.is::<gtk::MenuButton>());
            if !button && on.iter().any(|w| w.is::<adw::TabBar>() || *w == p.status) {
                // A tab takes the focus when it is pressed.
                glib::idle_add_local_once(move || p.focus());
            }
        });
        pane.root.add_controller(click);
        // The buttons for back and forward of a mouse.
        let click = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Rc::downgrade(&pane);
        click.connect_pressed(move |g, _, _, _| {
            let button = g.current_button();
            if let (8 | 9, Some(p)) = (button, weak.upgrade()) {
                p.activate();
                if let Some(t) = p.current() {
                    if button == 8 { t.go_back() } else { t.go_forward() }
                }
            }
        });
        pane.root.add_controller(click);

        // The menu of a tab is for the tab under the pointer, which becomes the active one.
        pane.view.set_menu_model(Some(&crate::actions::menu(actions::tab_menu())));
        let weak = Rc::downgrade(&pane);
        pane.view.connect_setup_menu(move |view, page| {
            if let (Some(p), Some(page)) = (weak.upgrade(), page) {
                view.set_selected_page(page);
                p.activate();
            }
        });

        let weak = Rc::downgrade(&pane);
        pane.view.connect_selected_page_notify(move |_| {
            if let Some(p) = weak.upgrade()
                && let Some(t) = p.current() {
                    t.update_status();
                    if let Some(c) = p.ctx.upgrade() {
                        c.show_state();
                        c.compare();
                    }
                }
        });
        let weak = Rc::downgrade(&pane);
        pane.view.connect_close_page(move |view, page| {
            let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
            let pinned = p.tab_of(page).is_some_and(|t| t.tab_look().pinned);
            if pinned && let Some(c) = p.ctx.upgrade() {
                c.toast("This tab is pinned");
            }
            // Keep at least one tab per pane.
            let close = view.n_pages() > 1 && !pinned;
            view.close_page_finish(page, close);
            if close {
                p.tabs.borrow_mut().retain(|t| t.root.clone().upcast::<gtk::Widget>() != page.child());
            }
            glib::Propagation::Stop
        });
        // The bar of a pane takes the tabs of the other one: here the tab follows its page.
        let weak = Rc::downgrade(&pane);
        pane.view.connect_page_attached(move |_, page, _| {
            let Some(p) = weak.upgrade() else { return };
            let Some(c) = p.ctx.upgrade() else { return };
            let from = c.panes.borrow().iter().find(|o| !Rc::ptr_eq(o, &p) && o.tab_of(page).is_some()).cloned();
            if let Some(from) = from
                && let Some(t) = from.tab_of(page)
            {
                from.tabs.borrow_mut().retain(|o| !Rc::ptr_eq(o, &t));
                t.pane.replace(Rc::downgrade(&p));
                *t.page.borrow_mut() = Some(page.clone());
                p.tabs.borrow_mut().push(t.clone());
                // A pane keeps one tab: the only one is opened there again.
                if from.tabs.borrow().is_empty() {
                    let loc = t.loc.borrow().clone();
                    from.open_tab_as(t.tab_look(), loc);
                }
                glib::idle_add_local_once(move || {
                    p.activate();
                    t.apply_columns();
                    t.update_status();
                });
            }
        });
        ctx.panes.borrow_mut().push(pane.clone());
        pane
    }

    /// Its place among the panes.
    fn index(&self) -> usize {
        self.ctx.upgrade().and_then(|c| c.panes.borrow().iter().position(|p| std::ptr::eq(&**p, self))).unwrap_or(0)
    }

    fn activate(&self) {
        if let Some(c) = self.ctx.upgrade() {
            c.activate(self.index());
        }
    }

    /// The selected tab.
    pub fn current(&self) -> Option<Rc<Tab>> {
        self.tab_of(&self.view.selected_page()?)
    }

    fn tab_of(&self, page: &adw::TabPage) -> Option<Rc<Tab>> {
        let child = page.child();
        self.tabs.borrow().iter().find(|t| t.root.clone().upcast::<gtk::Widget>() == child).cloned()
    }

    fn tabs_in_order(&self) -> Vec<Rc<Tab>> {
        (0..self.view.n_pages())
            .filter_map(|i| self.tab_of(&self.view.nth_page(i)))
            .collect()
    }

    /// Open `loc` in a new tab (selected).
    pub fn open_tab(self: &Rc<Self>, loc: Location) -> Rc<Tab> {
        self.open_tab_as(TabLook::default(), loc)
    }

    /// The same for a tab that has a look.
    pub fn open_tab_as(self: &Rc<Self>, look: TabLook, loc: Location) -> Rc<Tab> {
        let tab = Tab::new(self, loc);
        *tab.tab_look.borrow_mut() = look;
        let page = self.view.append(&tab.root);
        *tab.page.borrow_mut() = Some(page.clone());
        self.tabs.borrow_mut().push(tab.clone());
        self.view.set_selected_page(&page);
        tab.apply_view(true);
        tab.load(None);
        tab
    }

    /// Open the stored tabs; false if there are none.
    pub fn open_stored(self: &Rc<Self>, tabs: &[String]) -> bool {
        let all = tabs.iter().filter_map(|t| Some((tablook::split(t).0, tablook::location(t)?)));
        all.map(|(look, loc)| self.open_tab_as(look, loc)).count() > 0
    }

    /// Replace all tabs (opening a workspace).
    pub fn replace_tabs(self: &Rc<Self>, tabs: &[String], selected: u32) {
        let old: Vec<adw::TabPage> = (0..self.view.n_pages()).map(|i| self.view.nth_page(i)).collect();
        if self.open_stored(tabs) {
            for p in old {
                if let Some(t) = self.tab_of(&p) {
                    t.tab_look.borrow_mut().pinned = false;
                }
                self.view.close_page(&p);
            }
        }
        if selected < self.view.n_pages() as u32 {
            self.view.set_selected_page(&self.view.nth_page(selected as i32));
        }
    }

    pub fn close_current(&self) {
        if let Some(page) = self.view.selected_page() {
            self.view.close_page(&page);
        }
    }

    pub fn close_others(&self) {
        if let Some(page) = self.view.selected_page() {
            for t in self.tabs_in_order().iter().filter(|t| !t.tab_look().pinned) {
                if let Some(p) = t.page.borrow().clone().filter(|p| *p != page) {
                    self.view.close_page(&p);
                }
            }
        }
    }

    pub fn focus(&self) {
        if let Some(t) = self.current() {
            t.focus();
        }
    }
}

// ---- tab -----------------------------------------------------------------------

/// How the folder is shown: read by the filter and the sorter.
struct Look {
    view: RefCell<View>,
    groups: RefCell<Groups>,
    /// Places of the closed groups.
    closed: RefCell<HashSet<u32>>,
}

pub struct Tab {
    pub root: gtk::Box,
    pub loc: RefCell<Location>,
    history: RefCell<shellship_model::history::History>,
    store: gio::ListStore,
    filter: gtk::CustomFilter,
    selection: gtk::MultiSelection,
    cv: gtk::ColumnView,
    /// List-view columns by id, see settings::ColumnLayout.
    cols: Vec<(&'static str, gtk::ColumnViewColumn)>,
    look: Rc<Look>,
    /// What this tab adds to the options of its folder.
    own: RefCell<views::Tab>,
    /// "..", groups and folders first; before the order of the columns.
    group_sorter: gtk::CustomSorter,
    sizes: Rc<Sizes>,
    /// The cells of the column with the sizes.
    size_cells: Cells,
    /// Header menu actions ("cols.<id>" toggles, "cols.reset").
    col_actions: gio::SimpleActionGroup,
    /// apply_columns() is moving columns: not a user reorder.
    applying_columns: Cell<bool>,
    /// The order is already going to be saved.
    columns_save_pending: Cell<bool>,
    pathbar: gtk::Box,
    stack: gtk::Stack,
    error: adw::StatusPage,
    generation: Cell<u64>,
    monitor: RefCell<Option<(std::path::PathBuf, gio::FileMonitor)>>,
    reload_pending: Cell<bool>,
    loading: Cell<bool>,
    waiting: shellship_model::browser::Waiting,
    grid: gtk::GridView,
    /// list / icons / columns.
    views: gtk::Stack,
    columns: gtk::Box,
    /// Listings of parent folders shown in the column view.
    column_cache: RefCell<HashMap<String, Vec<FileEntry>>>,
    /// Parent listings being fetched (so each is fetched once).
    column_pending: RefCell<HashSet<String>>,
    pub narrow: Rc<RefCell<Narrow>>,
    /// The bar with the text that the list is narrowed to.
    filter_bar: gtk::SearchBar,
    filter_text: gtk::SearchEntry,
    ahead: RefCell<TypeAhead>,
    /// The folder that was loaded last.
    loaded: RefCell<Option<Location>>,
    /// Name, colour and pin of the tab.
    tab_look: RefCell<TabLook>,
    /// The cells with names.
    name_cells: Cells,
    /// Free bytes in the folder, if they are known.
    free: Cell<Option<u64>>,
    current_column: gtk::ListView,
    /// Contents of the selected subfolder (column view's last column).
    preview_store: gio::ListStore,
    page: RefCell<Option<adw::TabPage>>,
    /// Another one after its page was dragged there.
    pane: RefCell<Weak<Pane>>,
}

/// Cells of a list whose content can change while they are shown.
type Cells = Rc<RefCell<Vec<glib::WeakRef<gtk::ListItem>>>>;

fn keep_cell(cells: &Cells, item: &gtk::ListItem) {
    let mut cells = cells.borrow_mut();
    cells.retain(|c| c.upgrade().is_some());
    cells.push(item.downgrade());
}

fn entry(obj: &glib::Object) -> std::cell::Ref<'_, FileEntry> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("BoxedAnyObject").borrow::<FileEntry>()
}

impl Tab {
    fn new(pane: &Rc<Pane>, loc: Location) -> Rc<Tab> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let view = View::default();
        let look = Rc::new(Look { groups: RefCell::new(Groups::new(&view)), view: RefCell::new(view), closed: RefCell::default() });
        let narrow: Rc<RefCell<Narrow>> = Rc::default();
        let (nw, lk) = (narrow.clone(), look.clone());
        let filter = gtk::CustomFilter::new(move |o| {
            let e = entry(o);
            shellship_model::history::visible(&e, lk.view.borrow().show_hidden, &nw.borrow())
                && (!e.is_item() || lk.closed.borrow().is_empty() || !lk.closed.borrow().contains(&lk.groups.borrow().place(&e)))
        });
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));

        let cv = gtk::ColumnView::builder().show_column_separators(false).show_row_separators(false).reorderable(true).build();
        let name_cells = Cells::default();
        let name_col = name_column(&name_cells);
        // Every column, by id (settings::ColumnLayout::ALL); their order,
        // visibility and widths come from the settings (apply_columns).
        let cols: Vec<(&'static str, gtk::ColumnViewColumn)> = vec![
            ("name", name_col.clone()),
            ("size", text_column("Size", default_width("size"), 1.0, FileEntry::size_text, &["meta"], Some(|a, b| a.size.cmp(&b.size)))),
            ("modified", text_column("Modified", default_width("modified"), 0.0, |e| fmt::time(e.mtime), &["meta"], Some(|a, b| a.mtime.cmp(&b.mtime)))),
            ("created", text_column("Created", default_width("created"), 0.0, |e| fmt::time(e.created), &["meta"], Some(|a, b| a.created.cmp(&b.created)))),
            ("accessed", text_column("Accessed", default_width("accessed"), 0.0, |e| fmt::time(e.accessed), &["meta"], Some(|a, b| a.accessed.cmp(&b.accessed)))),
            ("kind", text_column("Kind", default_width("kind"), 0.0, kind_of, &["meta"], Some(|a, b| kind_of(a).cmp(&kind_of(b))))),
            ("extension", text_column("Extension", default_width("extension"), 0.0, extension_of, &["meta"], Some(|a, b| extension_of(a).cmp(&extension_of(b))))),
            ("tags", text_column("Tags", default_width("tags"), 0.0, tags_of, &["meta"], Some(|a, b| tags_of(a).cmp(&tags_of(b))))),
            ("permissions", text_column("Permissions", default_width("permissions"), 0.0, FileEntry::perms, &["meta", "mono"], Some(|a, b| a.mode.cmp(&b.mode)))),
            ("octal", text_column("Octal", default_width("octal"), 0.0, |e| e.mode.map(|m| format!("{:03o}", m & 0o7777)).unwrap_or_default(), &["meta", "mono"], Some(|a, b| a.mode.cmp(&b.mode)))),
            ("owner", text_column("Owner", default_width("owner"), 0.0, |e| e.owner.clone().unwrap_or_default(), &["meta"], Some(|a, b| a.owner.cmp(&b.owner)))),
            ("group", text_column("Group", default_width("group"), 0.0, |e| e.group.clone().unwrap_or_default(), &["meta"], Some(|a, b| a.group.cmp(&b.group)))),
            ("owner-group", text_column("Owner:Group", default_width("owner-group"), 0.0, owner_group, &["meta"], Some(|a, b| owner_group(a).cmp(&owner_group(b))))),
        ];
        for (id, c) in &cols {
            cv.append_column(c);
            c.set_header_menu(Some(&columns_menu(id)));
        }

        let size_cells = Cells::default();
        if let Some(f) = cols[1].1.factory().and_downcast::<gtk::SignalListItemFactory>() {
            let cells = size_cells.clone();
            f.connect_setup(move |_, item| {
                if let Some(i) = item.downcast_ref() {
                    keep_cell(&cells, i);
                }
            });
        }

        // Whichever way the clicked column sorts.
        let lk = look.clone();
        let group_sorter = gtk::CustomSorter::new(move |a, b| lk.groups.borrow().order(&entry(a), &entry(b)).into());
        let sorter = gtk::MultiSorter::new();
        sorter.append(group_sorter.clone());
        if let Some(s) = cv.sorter() {
            sorter.append(s);
        }
        let sorted = gtk::SortListModel::new(Some(filtered), Some(sorter));
        let selection = gtk::MultiSelection::new(Some(sorted));
        cv.set_model(Some(&selection));
        cv.sort_by_column(Some(&name_col), gtk::SortType::Ascending);

        let pathbar = gtk::Box::builder().spacing(layout::half()).css_classes(["pathbar"]).build();
        let stack = gtk::Stack::builder().vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).transition_duration(120).build();
        // The three views share one selection model: list, icons, columns. Only the one that is shown has it (fill_view),
        // because GTK makes about 200 rows for each view with a model, also for those that nobody sees.
        let grid = gtk::GridView::builder().factory(&icon_factory(&name_cells)).max_columns(24).min_columns(2).enable_rubberband(true).css_classes(["shellship-grid"]).build();
        let current_column = gtk::ListView::builder().factory(&name_factory(Some(&name_cells))).css_classes(["shellship-column"]).width_request(layout::chars(32)).build();
        let preview_store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let columns = gtk::Box::builder().css_classes(["shellship-columns"]).build();
        let views = gtk::Stack::builder().build();
        views.add_named(&gtk::ScrolledWindow::builder().child(&cv).build(), Some("list"));
        views.add_named(&gtk::ScrolledWindow::builder().child(&grid).build(), Some("icons"));
        views.add_named(&gtk::ScrolledWindow::builder().child(&columns).vscrollbar_policy(gtk::PolicyType::Never).build(), Some("columns"));
        stack.add_named(&views, Some("list"));
        let spinner = adw::Spinner::builder().width_request(layout::lines(2)).height_request(layout::lines(2)).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
        stack.add_named(&spinner, Some("loading"));
        let error = adw::StatusPage::builder().icon_name("dialog-warning-symbolic").css_classes(["compact"]).build();
        stack.add_named(&error, Some("error"));
        stack.add_named(&adw::StatusPage::builder().icon_name("folder-symbolic").title("Empty Folder").css_classes(["compact", "dim-label"]).build(), Some("empty"));

        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).build();
        // Long paths scroll sideways instead of widening the pane.
        root.append(&gtk::ScrolledWindow::builder().child(&pathbar).hscrollbar_policy(gtk::PolicyType::External).vscrollbar_policy(gtk::PolicyType::Never).build());
        let filter_text = gtk::SearchEntry::builder().placeholder_text("Text in the name, or a pattern like *.log").hexpand(true).build();
        let filter_bar = gtk::SearchBar::builder().child(&filter_text).show_close_button(true).css_classes(["shellship-filter"]).build();
        filter_bar.connect_entry(&filter_text);
        root.append(&filter_bar);
        root.append(&stack);

        let tab = Rc::new(Tab {
            root,
            loc: RefCell::new(loc),
            history: RefCell::default(),
            store,
            filter,
            selection,
            cv,
            cols,
            look,
            own: RefCell::default(),
            group_sorter,
            sizes: Rc::default(),
            size_cells,
            col_actions: gio::SimpleActionGroup::new(),
            applying_columns: Cell::new(false),
            columns_save_pending: Cell::new(false),
            pathbar,
            stack,
            error,
            generation: Cell::new(0),
            monitor: RefCell::default(),
            reload_pending: Cell::new(false),
            loading: Cell::new(false),
            waiting: Default::default(),
            grid,
            views,
            columns,
            column_cache: RefCell::default(),
            column_pending: RefCell::default(),
            narrow,
            filter_bar,
            filter_text,
            ahead: RefCell::default(),
            loaded: RefCell::default(),
            tab_look: RefCell::default(),
            name_cells,
            free: Cell::new(None),
            current_column,
            preview_store,
            page: RefCell::default(),
            pane: RefCell::new(Rc::downgrade(pane)),
        });
        tab.wire();
        tab
    }

    fn ctx(&self) -> Option<Rc<Ctx>> {
        self.pane.borrow().upgrade().and_then(|p| p.ctx.upgrade())
    }

    fn wire(self: &Rc<Self>) {
        self.wire_columns();
        let weak = Rc::downgrade(self);
        self.cv.connect_activate(move |_, pos| {
            if let Some(t) = weak.upgrade() {
                t.activate_item(pos);
            }
        });
        let weak = Rc::downgrade(self);
        self.selection.connect_selection_changed(move |_, _, _| {
            if let Some(t) = weak.upgrade() {
                t.update_status();
            }
        });

        self.wire_view(self.cv.clone().upcast());
        self.wire_views();
        self.wire_filter();
        self.wire_rest();
    }

    /// Keys, focus, drag and right-click for a file view (list, icons, columns).
    fn wire_view(self: &Rc<Self>, view: gtk::Widget) {
        // Tab in the file list switches panes (Backspace is in window.rs).
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |keys, key, _, mods| {
            let Some(t) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Escape if mods.is_empty() && (t.filter_bar.is_search_mode() || !t.filter().is_empty()) => {
                    t.filter_bar.set_search_mode(false);
                    t.set_filter("");
                    glib::Propagation::Stop
                }
                gdk::Key::space if mods.is_empty() => {
                    let row = keys.widget().and_then(|v| position_of(&v, v.root()?.focus()));
                    if let Some(h) = row.and_then(|p| t.header_at(p)) {
                        t.toggle_group(&h);
                        return glib::Propagation::Stop;
                    }
                    let _ = t.cv.activate_action("win.preview", None);
                    glib::Propagation::Stop
                }
                gdk::Key::c | gdk::Key::x | gdk::Key::v if mods.difference(gdk::ModifierType::LOCK_MASK) == gdk::ModifierType::CONTROL_MASK => {
                    let action = match key {
                        gdk::Key::c => "win.clipboard-copy",
                        gdk::Key::x => "win.clipboard-cut",
                        _ => "win.clipboard-paste",
                    };
                    let _ = t.cv.activate_action(action, None);
                    glib::Propagation::Stop
                }
                // The menu for the selection, at the row with the focus.
                gdk::Key::Menu | gdk::Key::F10 if key == gdk::Key::Menu || mods.contains(gdk::ModifierType::SHIFT_MASK) => {
                    if let Some(view) = keys.widget() {
                        let row = view.root().and_then(|r| r.focus()).filter(|f| f.is_ancestor(&view));
                        let at = row.and_then(|r| r.compute_point(&view, &gtk::graphene::Point::new(40.0, r.height() as f32)));
                        let (x, y) = at.map_or((40.0, 40.0), |p| (p.x().max(0.0) as f64, p.y().clamp(0.0, view.height() as f32) as f64));
                        crate::menus::popup_at(&view, &context_menu(&t), x, y);
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab if mods.difference(gdk::ModifierType::SHIFT_MASK).is_empty() => {
                    if let Some(c) = t.ctx() {
                        let other = c.other();
                        c.activate(1 - c.active_index());
                        other.focus();
                    }
                    glib::Propagation::Stop
                }
                _ if mods.difference(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::LOCK_MASK).is_empty() && settings::get().typing == "jump" => match key.to_unicode().filter(|c| !c.is_control()) {
                    Some(c) => {
                        t.jump(c);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                },
                _ => glib::Propagation::Proceed,
            }
        });
        view.add_controller(keys);

        // Focus in the list makes the pane active.
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_enter(move |_| {
            if let Some(p) = weak.upgrade().and_then(|t| t.pane.borrow().upgrade()) {
                p.activate();
            }
        });
        view.add_controller(focus);

        // Drag files out: ShellShip's own item list (to the other pane), plus the
        // local files themselves for other applications.
        let source = gtk::DragSource::builder().actions(gdk::DragAction::COPY | gdk::DragAction::MOVE).build();
        let weak = Rc::downgrade(self);
        source.connect_prepare(move |src, x, y| {
            let t = weak.upgrade()?;
            let pos = src.widget().and_then(|v| row_at(&v, x, y)).filter(|p| t.header_at(*p).is_none())?;
            if !t.selection.is_selected(pos) {
                t.selection.select_item(pos, true);
            }
            let items = crate::fileops::items_of(&t, &t.selected_entries());
            if items.is_empty() {
                return None;
            }
            let mut providers = vec![gdk::ContentProvider::for_value(&crate::fileops::encode_drag(&items).to_value())];
            let files: Vec<gio::File> = items.iter().filter_map(|i| match &i.src {
                Location::Local(p) => Some(gio::File::for_path(p)),
                _ => None,
            }).collect();
            if !files.is_empty() {
                providers.push(gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()));
            }
            Some(gdk::ContentProvider::new_union(&providers))
        });
        view.add_controller(source);

        // A click on the title of a group closes or opens it.
        let title = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Rc::downgrade(self);
        title.connect_pressed(move |gesture, n, x, y| {
            let Some(t) = weak.upgrade() else { return };
            let Some(h) = gesture.widget().and_then(|v| row_at(&v, x, y)).and_then(|p| t.header_at(p)) else { return };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if n == 1 {
                t.toggle_group(&h);
            }
        });
        view.add_controller(title);

        // Right-click: the row under the pointer joins (or becomes) the selection, then a menu.
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |gesture, _, x, y| {
            let Some(t) = weak.upgrade() else { return };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(p) = t.pane.borrow().upgrade() {
                p.activate();
            }
            let pos = gesture.widget().and_then(|v| row_at(&v, x, y)).filter(|p| t.header_at(*p).is_none());
            match pos {
                Some(p) if t.selection.is_selected(p) => {}
                Some(p) => {
                    t.selection.select_item(p, true);
                }
                None => {
                    t.selection.unselect_all();
                }
            }
            if let Some(v) = gesture.widget() {
                crate::menus::popup_at(&v, &context_menu(&t), x, y);
            }
        });
        view.add_controller(click);
    }

    fn wire_rest(self: &Rc<Self>) {

        // Drop into this tab's folder: copy, or move with Shift.
        let target = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY | gdk::DragAction::MOVE);
        target.set_types(&[glib::Type::STRING, gdk::FileList::static_type()]);
        let weak = Rc::downgrade(self);
        target.connect_drop(move |target, value, _, _| {
            let Some(t) = weak.upgrade() else { return false };
            let Some(ctx) = t.ctx() else { return false };
            let items = if let Ok(s) = value.get::<String>() {
                crate::fileops::decode_drag(&s).unwrap_or_default()
            } else if let Ok(list) = value.get::<gdk::FileList>() {
                crate::fileops::items_from_files(&list.files().iter().filter_map(|f| f.path()).collect::<Vec<_>>())
            } else {
                return false;
            };
            let dest = t.loc.borrow().clone();
            if items.is_empty() || items.iter().all(|i| i.src.parent().as_ref() == Some(&dest)) {
                return false;
            }
            let is_move = target.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
            crate::fileops::transfer(&ctx, items, dest, t.all_names(), is_move);
            true
        });
        self.stack.add_controller(target);

        // A new folder colour needs the rows bound again.
        let weak = Rc::downgrade(self);
        let shown = RefCell::new(crate::theme::folder_icon());
        settings::listen(move |change| {
            let Some(t) = weak.upgrade() else { return false };
            if change == Change::Theme && *shown.borrow() != crate::theme::folder_icon() {
                *shown.borrow_mut() = crate::theme::folder_icon();
                t.fill_view(true);
            }
            if change == Change::Browsing {
                // New date and size texts in every view.
                // The ".." row turned on or off: list again.
                let want = settings::get().parent_row && t.loc.borrow().parent().is_some();
                if want != (t.parent_rows() == 1) {
                    t.reload();
                }
                t.regroup();
                t.fill_view(true);
                if t.views.visible_child_name().as_deref() == Some("columns") {
                    t.render_columns();
                }
            }
            true
        });
    }

    // ---- navigation -------------------------------------------------------------

    pub fn navigate(self: &Rc<Self>, to: Location) {
        self.go_to(to, None);
    }

    fn go_to(self: &Rc<Self>, to: Location, select: Option<String>) {
        let from = self.loc.replace(to);
        self.history.borrow_mut().visit(from.clone(), &self.loc.borrow());
        self.load(select);
        self.mirror(&from);
    }

    /// Sync Browsing: repeat a step into a subfolder, or up, in the other pane.
    fn mirror(self: &Rc<Self>, from: &Location) {
        use shellship_model::history::{Mirror, mirror_step};
        let (Some(ctx), Some(pane)) = (self.ctx(), self.pane.borrow().upgrade()) else { return };
        if !ctx.sync_browsing.get() || ctx.active_index() != pane.index() {
            return;
        }
        let Some(other) = ctx.other().current() else { return };
        let to = self.loc.borrow().clone();
        match mirror_step(from, &to) {
            Some(Mirror::Into(name)) => {
                if other.all_names().contains(&name) {
                    let target = other.loc.borrow().join(&name);
                    other.go_to_quiet(target, None);
                } else {
                    ctx.toast(&format!("Sync Browsing: no “{name}” in the other pane"));
                }
            }
            Some(Mirror::Up) => {
                let (parent, name) = {
                    let l = other.loc.borrow();
                    (l.parent(), l.name())
                };
                if let Some(p) = parent {
                    other.go_to_quiet(p, Some(name));
                }
            }
            None => {}
        }
    }

    /// Navigate without mirroring back.
    fn go_to_quiet(self: &Rc<Self>, to: Location, select: Option<String>) {
        let from = self.loc.replace(to);
        self.history.borrow_mut().visit(from, &self.loc.borrow());
        self.load(select);
    }

    pub fn go_back(self: &Rc<Self>) {
        let current = self.loc.borrow().clone();
        let Some(prev) = self.history.borrow_mut().back(current) else { return };
        let from = self.loc.replace(prev);
        self.load(Some(from.name()));
    }

    pub fn go_forward(self: &Rc<Self>) {
        let current = self.loc.borrow().clone();
        let Some(next) = self.history.borrow_mut().forward(current) else { return };
        self.loc.replace(next);
        self.load(None);
    }

    pub fn go_up(self: &Rc<Self>) {
        let (parent, name) = {
            let loc = self.loc.borrow();
            (loc.parent(), loc.name())
        };
        if let Some(parent) = parent {
            // Select the folder we came from, as Finder and ForkLift do.
            self.go_to(parent, Some(name));
        }
    }

    pub fn reload(self: &Rc<Self>) {
        self.load(Some(String::new()));
    }

    /// The user's own Reload.
    pub fn reload_now(self: &Rc<Self>) {
        let loc = self.loc.borrow().clone();
        self.waiting.renew_if_late(&loc, self.loading.get());
        self.reload();
    }

    /// Something in the folder has changed.
    fn follow_changes(self: &Rc<Self>) {
        self.load_with(Some(String::new()), false);
    }

    /// Go to `loc` and select `name` there.
    pub fn navigate_selecting(self: &Rc<Self>, loc: Location, name: &str) {
        self.go_to(loc, Some(name.to_string()));
    }

    /// Change the selection: `mode` 0 = select only matches, 1 = add, 2 = remove.
    pub fn select_where(&self, mode: u8, matches: impl Fn(&FileEntry) -> bool) -> u32 {
        if mode == 0 {
            self.selection.unselect_all();
        }
        let mut n = 0;
        for i in 0..self.selection.n_items() {
            let Some(o) = self.selection.item(i) else { continue };
            if entry(&o).is_item() && matches(&entry(&o)) {
                n += 1;
                if mode == 2 {
                    self.selection.unselect_item(i);
                } else {
                    self.selection.select_item(i, false);
                }
            }
        }
        n
    }

    pub fn select_all(&self) {
        for i in 0..self.selection.n_items() {
            if self.selection.item(i).is_some_and(|o| entry(&o).is_item()) {
                self.selection.select_item(i, false);
            }
        }
    }

    pub fn invert_selection(&self) {
        let bits = self.selection.selection();
        for i in 0..self.selection.n_items() {
            if self.selection.item(i).is_some_and(|o| entry(&o).is_item()) {
                if bits.contains(i) { self.selection.unselect_item(i) } else { self.selection.select_item(i, false) };
            }
        }
    }

    /// Every visible entry.
    pub fn entries(&self) -> Vec<FileEntry> {
        (0..self.selection.n_items()).filter_map(|i| self.selection.item(i)).map(|o| entry(&o).clone()).filter(FileEntry::is_item).collect()
    }

    /// Open what is selected: a folder alone in this tab, several things each in its own.
    pub fn open_selected(self: &Rc<Self>) {
        let all = self.selected_entries();
        if all.len() < 2 {
            let bits = self.selection.selection();
            if bits.size() > 0 {
                self.open_item(bits.nth(0));
            }
            return;
        }
        let Some(c) = self.ctx() else { return };
        let here = self.loc.borrow().clone();
        let (folders, files): (Vec<_>, Vec<_>) = all.into_iter().partition(|e| e.is_dir);
        let places = |of: Vec<FileEntry>| of.iter().map(|e| here.join(&e.name)).collect::<Vec<_>>();
        if !files.is_empty() {
            crate::edit::open(&c, places(files), usual_way());
        }
        for f in places(folders) {
            c.active_pane().open_tab(f);
        }
    }

    /// Double-click and Return.
    fn activate_item(self: &Rc<Self>, pos: u32) {
        if self.selection.is_selected(pos) { self.open_selected() } else { self.open_item(pos) }
    }

    fn open_item(self: &Rc<Self>, pos: u32) {
        let Some(obj) = self.selection.item(pos) else { return };
        if let Some(h) = self.header_at(pos) {
            self.toggle_group(&h);
            return;
        }
        let (name, is_dir) = {
            let e = entry(&obj);
            (e.name.clone(), e.is_dir)
        };
        if name == ".." {
            self.go_up();
            return;
        }
        let target = self.loc.borrow().join(&name);
        if is_dir {
            self.navigate(target);
            return;
        }
        // Server files open from a working copy whose saves are uploaded.
        if let Some(c) = self.ctx() {
            crate::edit::open(&c, vec![target], usual_way());
        }
    }

    // ---- loading ----------------------------------------------------------------

    /// Load the current location. `select`: None = keep nothing, Some("") =
    /// keep the current selection (reload), Some(name) = select that entry.
    fn load(self: &Rc<Self>, select: Option<String>) {
        self.load_with(select, true);
    }

    /// `count`: the sizes of all folders again, if they are shown.
    fn load_with(self: &Rc<Self>, select: Option<String>, count: bool) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let loc = self.loc.borrow().clone();
        if self.loaded.replace(Some(loc.clone())).is_some_and(|l| l != loc) {
            self.free.set(None);
            self.filter_bar.set_search_mode(false);
            self.set_filter("");
        }
        self.update_chrome();

        let keep: HashSet<String> = match &select {
            Some(n) if n.is_empty() => self.selected_names().into_iter().collect(),
            Some(n) => HashSet::from([n.clone()]),
            None => HashSet::new(),
        };
        // A spinner only if the listing takes a moment.
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            if let Some(t) = weak.upgrade()
                && t.generation.get() == generation && t.loading.get() {
                    t.stack.set_visible_child_name("loading");
                }
        });
        self.waiting.begin(self.loading.replace(true));

        let weak = Rc::downgrade(self);
        let mut loc = self.loc.borrow().clone();
        glib::spawn_future_local(async move {
            // A server tab without a path starts in the login directory.
            if let Location::Remote { server, path } = &mut loc
                && path.is_empty() {
                    match crate::conn::get(server).await {
                        Ok(c) => {
                            *path = shellship_model::sites::start_folder(server, &c.home);
                            if let Some(t) = weak.upgrade()
                                && t.generation.get() == generation {
                                    *t.loc.borrow_mut() = loc.clone();
                                    t.update_chrome();
                                }
                        }
                        Err(e) => {
                            if let Some(t) = weak.upgrade()
                                && t.generation.get() == generation {
                                    t.loading.set(false);
                                    t.show_error(&e, true);
                                }
                            return;
                        }
                    }
                }
            let result = vfs::list(&loc).await;
            let Some(t) = weak.upgrade() else { return };
            if t.generation.get() != generation {
                return;
            }
            t.loading.set(false);
            match result {
                Ok(entries) => t.show(entries, &keep, count),
                Err(e) => t.show_error(&e, loc.server().is_some()),
            }
        });
    }

    fn show(self: &Rc<Self>, entries: Vec<FileEntry>, keep: &HashSet<String>, count: bool) {
        // ".." first, for the enclosing folder (Settings > Files).
        let parent = (settings::get().parent_row && self.loc.borrow().parent().is_some()).then(FileEntry::parent_row);
        self.apply_view(false);
        let headers = self.headers(entries.iter());
        let objects: Vec<glib::BoxedAnyObject> = parent.into_iter().chain(headers).chain(entries).map(glib::BoxedAnyObject::new).collect();
        self.store.splice(0, self.store.n_items(), &objects);
        self.count_sizes(count);
        self.selection.unselect_all();
        let mut first = None;
        if !keep.is_empty() {
            for i in 0..self.selection.n_items() {
                if let Some(o) = self.selection.item(i)
                    && keep.contains(&entry(&o).name) {
                        self.selection.select_item(i, false);
                        first.get_or_insert(i);
                    }
            }
        }
        self.stack.set_visible_child_name("list");
        self.update_empty();
        if self.views.visible_child_name().as_deref() == Some("columns") {
            self.render_columns();
        }
        if let Some(i) = first {
            self.scroll_to(i, gtk::ListScrollFlags::FOCUS);
        } else if self.selection.n_items() > 0 {
            self.scroll_to(0, gtk::ListScrollFlags::NONE);
        }
        self.watch();
        // Remember the folder for Quick Open.
        crate::favorites::remember_recent(&self.loc.borrow());
        self.update_status();
        self.ask_free();
        if let Some(c) = self.ctx() {
            c.compare();
        }
    }

    /// The sizes of the folders, see [`Sizes::begin`].
    fn count_sizes(self: &Rc<Self>, again: bool) {
        let loc = self.loc.borrow().clone();
        let wanted = self.look.view.borrow().counts(loc.server().is_some());
        let mut entries = self.entries();
        let weak = Rc::downgrade(self);
        self.sizes.begin(&loc, wanted, again, &mut entries, move || {
            if let Some(t) = weak.upgrade() {
                t.show_sizes();
            }
        });
        self.show_sizes();
    }

    /// Put the sizes that are known into the list.
    fn show_sizes(&self) {
        let mut changed = false;
        for o in (0..self.store.n_items()).filter_map(|i| self.store.item(i)).filter_map(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
            let mut e = o.borrow_mut::<FileEntry>();
            if e.is_dir && e.is_item() {
                let size = self.sizes.of(&e.name).filter(|_| !e.is_link);
                let new = (size.unwrap_or(0), size.is_some());
                changed |= (e.size, e.counted) != new;
                (e.size, e.counted) = new;
            }
        }
        if !changed {
            return;
        }
        for item in self.size_cells.borrow().iter().filter_map(|c| c.upgrade()) {
            if let (Some(o), Some(l)) = (item.item(), item.child().and_downcast::<gtk::Label>())
                && entry(&o).is_dir
                && entry(&o).is_item()
            {
                l.set_label(&entry(&o).size_text());
            }
        }
        if self.look.view.borrow().sort == "size" {
            self.group_sorter.changed(gtk::SorterChange::Different);
        }
        self.update_status();
    }

    pub fn show_error(self: &Rc<Self>, message: &str, remote: bool) {
        let loc = self.loc.borrow().clone();
        let (icon, title) = match (&loc, remote) {
            (Location::Remote { server, .. }, true) if crate::conn::status(server) != crate::conn::Status::Online => {
                ("network-offline-symbolic", format!("Can't Connect to {}", server.label()))
            }
            _ => ("dialog-warning-symbolic", format!("Can't Open “{}”", loc.name())),
        };
        self.error.set_icon_name(Some(icon));
        self.error.set_title(&title);
        self.error.set_description(Some(&glib::markup_escape_text(&describe_error(message))));
        let buttons = gtk::Box::builder().spacing(layout::units(2)).halign(gtk::Align::Center).build();
        let retry = gtk::Button::builder().label(if remote { "Reconnect" } else { "Try Again" }).css_classes(["pill", "suggested-action"]).build();
        let weak = Rc::downgrade(self);
        retry.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade() {
                t.load(None);
            }
        });
        buttons.append(&retry);
        if remote {
            // A shell still works where SFTP does not (or to look into the problem).
            let term = gtk::Button::builder().label("Open Terminal").css_classes(["pill"]).build();
            term.connect_clicked(|b| {
                let _ = b.activate_action("win.terminal", None);
            });
            buttons.append(&term);
        }
        if self.history.borrow().can_go_back() {
            let back = gtk::Button::builder().label("Go Back").css_classes(["pill"]).build();
            let weak = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                if let Some(t) = weak.upgrade() {
                    t.go_back();
                }
            });
            buttons.append(&back);
        }
        // The server's key changed: offer to forget the old one (after a warning).
        if let (Some(server), true) = (loc.server().cloned(), message.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") || message.contains("Host key verification failed")) {
            let forget = gtk::Button::builder().label("Forget Old Key…").css_classes(["pill", "destructive-action"]).build();
            let weak = Rc::downgrade(self);
            forget.connect_clicked(move |b| {
                let (weak, server, parent) = (weak.clone(), server.clone(), b.root());
                glib::spawn_future_local(async move {
                    let d = adw::AlertDialog::builder()
                        .heading(format!("Forget the old key of {}?", server.label()))
                        .body("The server now shows a different key. That is expected after it was reinstalled or its keys were replaced. If you don't know why it changed, someone may be intercepting the connection: ask the server's administrator before you continue.")
                        .build();
                    d.add_responses(&[("cancel", "Cancel"), ("forget", "Forget and Reconnect")]);
                    d.set_response_appearance("forget", adw::ResponseAppearance::Destructive);
                    d.set_close_response("cancel");
                    if d.choose_future(parent.as_ref()).await != "forget" {
                        return;
                    }
                    let Some(r) = crate::rt::run(crate::sshconfig::resolve(crate::conn::target_for(&server))).await else { return };
                    let port = server.port.unwrap_or(r.port);
                    let files = if r.known_hosts.is_empty() { vec![crate::keys::known_hosts_file()] } else { r.known_hosts.clone() };
                    let host = r.hostname.clone();
                    let result = crate::rt::blocking(move || crate::keys::forget_host(&host, port, &files)).await;
                    if let Some(t) = weak.upgrade() {
                        match result {
                            Ok(()) => t.load(None),
                            Err(e) => {
                                if let Some(c) = t.ctx() {
                                    c.toast(&e);
                                }
                            }
                        }
                    }
                });
            });
            buttons.append(&forget);
        }
        self.error.set_child(Some(&buttons));
        self.store.remove_all();
        self.stack.set_visible_child_name("error");
        self.free.set(None);
        self.update_status();
        if let Some(c) = self.ctx() {
            c.compare();
        }
    }

    /// Show the empty page when nothing is visible (an empty folder, or only hidden files).
    fn update_empty(&self) {
        let page = self.stack.visible_child_name();
        if !matches!(page.as_deref(), Some("list") | Some("empty")) {
            return;
        }
        let shown = self.selection.n_items();
        let hidden = self.store.n_items().saturating_sub(shown);
        if shown > 0 {
            self.stack.set_visible_child_name("list");
            return;
        }
        if let Some(status) = self.stack.child_by_name("empty").and_downcast::<adw::StatusPage>() {
            let narrowed = !self.narrow.borrow().text.is_empty();
            status.set_title(if narrowed { "Nothing Found" } else { "Empty Folder" });
            status.set_description(if narrowed { Some("Escape shows everything again.".to_string()) } else if hidden > 0 { Some(actions::hidden_items(hidden)) } else { None }.as_deref());
        }
        self.stack.set_visible_child_name("empty");
    }

    /// Reload a local folder when it changes on disk.
    fn watch(self: &Rc<Self>) {
        let Location::Local(path) = self.loc.borrow().clone() else {
            self.monitor.replace(None);
            return;
        };
        if self.monitor.borrow().as_ref().is_some_and(|(p, _)| *p == path) {
            return;
        }
        let Ok(monitor) = gio::File::for_path(&path).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, None::<&gio::Cancellable>) else {
            self.monitor.replace(None);
            return;
        };
        let weak = Rc::downgrade(self);
        monitor.connect_changed(move |_, _, _, _| {
            let Some(t) = weak.upgrade() else { return };
            if t.reload_pending.replace(true) {
                return;
            }
            let weak = Rc::downgrade(&t);
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                if let Some(t) = weak.upgrade() {
                    t.reload_pending.set(false);
                    t.follow_changes();
                }
            });
        });
        self.monitor.replace(Some((path, monitor)));
    }

    // ---- list-view columns --------------------------------------------------------

    /// Header drag (reorder), edge drag (width) and the header's right-click
    /// menu (show or hide columns, reset) all go to the settings, which every
    /// tab follows.
    fn wire_columns(self: &Rc<Self>) {
        for (id, _) in settings::ColumnLayout::ALL.iter().filter(|(id, _)| *id != "name") {
            let action = gio::SimpleAction::new_stateful(id, None, &true.to_variant());
            let (weak, id) = (Rc::downgrade(self), id.to_string());
            action.connect_activate(move |a, _| {
                let Some(t) = weak.upgrade() else { return };
                let on = !a.state().and_then(|s| s.get::<bool>()).unwrap_or(true);
                let remote = t.loc.borrow().server().is_some();
                let loc = t.loc.borrow().clone();
                views::update(Some(&loc), |v| v.columns.set_shown(&id, remote, on));
            });
            self.col_actions.add_action(&action);
        }
        // Move a column past its visible neighbour (hidden ones don't count).
        for (name, step) in [("move-left", -1isize), ("move-right", 1)] {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, v| {
                let (Some(t), Some(id)) = (weak.upgrade(), v.and_then(|v| v.str().map(String::from))) else { return };
                let remote = t.loc.borrow().server().is_some();
                let loc = t.loc.borrow().clone();
                views::update(Some(&loc), |v| v.columns.move_shown(&id, remote, step));
            });
            self.col_actions.add_action(&action);
        }
        let reset = gio::SimpleAction::new("reset", None);
        let weak = Rc::downgrade(self);
        reset.connect_activate(move |_, _| {
            let Some((loc, side)) = weak.upgrade().map(|t| (t.loc.borrow().clone(), t.side())) else { return };
            views::reset_columns(Some(&loc), Some(side));
        });
        self.col_actions.add_action(&reset);
        self.cv.insert_action_group("cols", Some(&self.col_actions));

        // Reordering by drag: GTK removes and re-inserts the column, so read
        // the order once it has settled.
        let weak = Rc::downgrade(self);
        self.cv.columns().connect_items_changed(move |_, _, _, _| {
            if let Some(t) = weak.upgrade()
                && !t.applying_columns.get()
            {
                t.save_columns_later();
            }
        });
        self.wire_edges();
        // A click on a header.
        if let Some(sorter) = self.cv.sorter() {
            let weak = Rc::downgrade(self);
            sorter.connect_changed(move |s, _| {
                let (Some(t), Some(s)) = (weak.upgrade(), s.downcast_ref::<gtk::ColumnViewSorter>()) else { return };
                if t.applying_columns.get() {
                    return;
                }
                if let Some((id, _)) = s.primary_sort_column().and_then(|c| t.cols.iter().find(|(_, x)| *x == c)) {
                    t.sort_by(id, s.primary_sort_order() == gtk::SortType::Descending);
                }
            });
        }
        // Another width of the pane. Later: the list is being laid out.
        if let Some(a) = self.cv.hadjustment() {
            let weak = Rc::downgrade(self);
            a.connect_page_size_notify(move |_| {
                let weak = weak.clone();
                glib::idle_add_local_once(move || _ = weak.upgrade().map(|t| t.apply_columns()));
            });
        }
        let weak = Rc::downgrade(self);
        settings::listen(move |change| {
            let Some(t) = weak.upgrade() else { return false };
            if change == Change::Views {
                t.apply_view(true);
            }
            // The tab has the colour of its connection.
            if change == Change::Favorites && t.loc.borrow().server().is_some() {
                t.show_tab();
            }
            true
        });
    }

    /// The lines between the titles of the columns are dragged as `arrange` says. GTK would move the other edge, because the
    /// names take the rest of the width.
    fn wire_edges(self: &Rc<Self>) {
        let over = gtk::EventControllerMotion::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Rc::downgrade(self);
        over.connect_motion(move |_, x, y| {
            let Some((t, head)) = weak.upgrade().and_then(|t| t.cv.first_child().map(|h| (t, h))) else { return };
            head.set_cursor_from_name(t.edge_at(x, y).map(|_| "col-resize"));
        });
        self.cv.add_controller(over);
        let drag = gtk::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let edge = Rc::new(RefCell::new(None));
        let (weak, e) = (Rc::downgrade(self), edge.clone());
        drag.connect_drag_begin(move |g, x, y| {
            let found = weak.upgrade().and_then(|t| t.edge_at(x, y));
            g.set_state(if found.is_some() { gtk::EventSequenceState::Claimed } else { gtk::EventSequenceState::Denied });
            e.replace(found);
        });
        let (weak, e) = (Rc::downgrade(self), edge.clone());
        drag.connect_drag_update(move |_, by, _| {
            let (Some(t), Some([(a, wa), (b, wb)])) = (weak.upgrade(), e.borrow().clone()) else { return };
            let is_name = |c: &gtk::ColumnViewColumn| t.col("name") == Some(c);
            let least = |c| if is_name(c) { layout::chars(16) } else { arrange::COLUMN_LEAST };
            let (left, right) = arrange::column_edge((wa, least(&a)), (wb, least(&b)), by.round() as i32);
            for (c, w) in [(a, left), (b, right)] {
                if !is_name(&c) {
                    c.set_fixed_width(w);
                }
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            let (Some(t), Some(both)) = (weak.upgrade(), edge.take()) else { return };
            let of = |c: &gtk::ColumnViewColumn| t.cols.iter().find(|(id, x)| *id != "name" && x == c).map(|(id, _)| (id.to_string(), c.fixed_width()));
            views::set_widths(t.side(), both.iter().filter_map(|(c, _)| of(c)));
        });
        self.cv.add_controller(drag);
    }

    /// The columns on both sides of the line at this place of the titles, with their widths.
    fn edge_at(&self, x: f64, y: f64) -> Option<[(gtk::ColumnViewColumn, i32); 2]> {
        let head = self.cv.first_child().filter(|h| y < f64::from(h.height()))?;
        let titles = std::iter::successors(head.first_child(), |c| c.next_sibling()).filter(|c| c.is_mapped());
        let columns = self.cv.columns();
        let shown = (0..columns.n_items()).filter_map(|i| columns.item(i).and_downcast::<gtk::ColumnViewColumn>()).filter(|c| c.is_visible());
        let all: Vec<_> = titles.zip(shown).filter_map(|(t, c)| Some((c, t.compute_bounds(&self.cv)?))).collect();
        all.windows(2).find(|w| (x - f64::from(w[1].1.x())).abs() <= 5.0).map(|w| [0, 1].map(|n| (w[n].0.clone(), w[n].1.width().round() as i32)))
    }

    /// 0: in the left or upper pane.
    fn side(&self) -> usize {
        self.pane.borrow().upgrade().map_or(0, |p| p.index())
    }

    fn col(&self, id: &str) -> Option<&gtk::ColumnViewColumn> {
        self.cols.iter().find(|(i, _)| *i == id).map(|(_, c)| c)
    }

    /// Put the columns in the saved order, show the ones chosen for local
    /// folders or servers, and restore dragged widths. The names keep some
    /// room: without it the columns at the end give way.
    fn apply_columns(&self) {
        let wanted = self.look.view.borrow().columns.clone();
        let widths = views::widths(self.side());
        let remote = self.loc.borrow().server().is_some();
        self.applying_columns.set(true);
        let columns = self.cv.columns();
        let room = self.cv.hadjustment().map_or(0.0, |a| a.page_size()) as i32;
        let mut left = if room > 0 { room - layout::chars(16) } else { i32::MAX };
        for (pos, id) in wanted.full_order().iter().enumerate() {
            let Some(col) = self.col(id) else { continue };
            if columns.item(pos as u32).as_ref() != Some(col.upcast_ref()) {
                self.cv.insert_column(pos as u32, col);
            }
            // Dragged widths, else the built-in ones (so Reset restores them).
            let width = widths.get(id.as_str()).copied().or(default_width(id));
            if let Some(w) = width.filter(|w| col.fixed_width() != *w) {
                col.set_fixed_width(w);
            }
            let shown = wanted.shows(id, remote);
            if shown {
                left = left.saturating_sub(width.unwrap_or(0));
            }
            col.set_visible(shown && (left >= 0 || width.is_none()));
            if let Some(a) = self.col_actions.lookup_action(id).and_downcast::<gio::SimpleAction>() {
                a.set_state(&wanted.shows(id, remote).to_variant());
            }
        }
        self.applying_columns.set(false);
    }

    /// Save the order shortly after a drag ends (it fires many times).
    fn save_columns_later(self: &Rc<Self>) {
        if self.columns_save_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            let Some(t) = weak.upgrade() else { return };
            t.columns_save_pending.set(false);
            let columns = t.cv.columns();
            let order: Vec<String> = (0..columns.n_items())
                .filter_map(|i| columns.item(i).and_downcast::<gtk::ColumnViewColumn>())
                .filter_map(|c| t.cols.iter().find(|(_, x)| *x == c).map(|(id, _)| id.to_string()))
                .collect();
            if order.len() != t.cols.len() {
                return; // mid-move
            }
            let current = t.view().columns;
            if current.full_order() == order {
                return;
            }
            let loc = t.loc.borrow().clone();
            views::update(Some(&loc), |v| {
                v.columns.order = order;
            });
        });
    }

    // ---- options of the folder ----------------------------------------------------

    pub fn view(&self) -> View {
        self.look.view.borrow().clone()
    }

    pub fn own_view(&self) -> views::Tab {
        self.own.borrow().clone()
    }

    pub fn sort_by(self: &Rc<Self>, column: &str, descending: bool) {
        // Nothing borrowed: a folder with its own options stores them, and every tab follows.
        let mut own = self.own.borrow().clone();
        let loc = self.loc.borrow().clone();
        own.sort_by(&loc, column, descending);
        self.own.replace(own);
        self.apply_view(true);
    }

    /// Show the folder as its options say; `regroup`: also the entries that are there.
    fn apply_view(self: &Rc<Self>, regroup: bool) {
        let new = self.own.borrow().view(&self.loc.borrow());
        let old = self.look.view.replace(new.clone());
        for d in settings::Density::ALL {
            if d == new.density { self.root.add_css_class(d.css_class()) } else { self.root.remove_css_class(d.css_class()) }
        }
        self.apply_columns();
        let order = if new.descending { gtk::SortType::Descending } else { gtk::SortType::Ascending };
        let sorter = self.cv.sorter().and_downcast::<gtk::ColumnViewSorter>();
        if let Some(col) = self.col(&new.sort)
            && sorter.is_none_or(|s| s.primary_sort_column().as_ref() != Some(col) || s.primary_sort_order() != order)
        {
            self.applying_columns.set(true);
            self.cv.sort_by_column(None, gtk::SortType::Ascending);
            self.cv.sort_by_column(Some(col), order);
            self.applying_columns.set(false);
        }
        let grouping = |v: &View| (v.group, v.sort.clone(), v.descending, v.folders_first, v.show_hidden);
        let changed = regroup && grouping(&old) != grouping(&new);
        if changed {
            self.regroup();
        }
        let remote = self.loc.borrow().server().is_some();
        if regroup && old.counts(remote) != new.counts(remote) {
            self.count_sizes(false);
        }
        let shown = self.views.visible_child_name();
        if shown.as_deref() != Some(new.mode.as_str()) {
            self.set_view(&new.mode);
        } else if changed && new.mode == "columns" {
            self.render_columns();
        }
        if let Some(c) = self.ctx() {
            c.show_state();
        }
    }

    /// Prepare the groups for these entries; gives the rows on top of them.
    fn headers<'a>(&self, entries: impl Iterator<Item = &'a FileEntry>) -> Vec<FileEntry> {
        let view = self.look.view.borrow();
        let groups = Groups::new(&view);
        let narrow = self.narrow.borrow();
        let shown = entries.filter(|e| shellship_model::history::visible(e, view.show_hidden, &narrow));
        let headers = groups.headers(&self.loc.borrow(), shown);
        *self.look.closed.borrow_mut() = headers.iter().filter(|h| !h.open).map(|h| h.place).collect();
        *self.look.groups.borrow_mut() = groups;
        headers.iter().map(Header::entry).collect()
    }

    /// The same entries in groups again, and what is shown of them.
    fn regroup(&self) {
        if self.store.n_items() == 0 {
            return;
        }
        let first = self.parent_rows();
        let old = self.extra_rows() - first;
        let objects: Vec<glib::Object> = (first + old..self.store.n_items()).filter_map(|i| self.store.item(i)).collect();
        let entries: Vec<_> = objects.iter().map(entry).collect();
        let headers: Vec<glib::BoxedAnyObject> = self.headers(entries.iter().map(|e| &**e)).into_iter().map(glib::BoxedAnyObject::new).collect();
        drop(entries);
        if old > 0 || !headers.is_empty() {
            self.store.splice(first, old, &headers);
        }
        self.group_sorter.changed(gtk::SorterChange::Different);
        self.filter.changed(gtk::FilterChange::Different);
        self.update_empty();
        self.update_status();
    }

    fn header_at(&self, pos: u32) -> Option<Header> {
        self.selection.item(pos).and_then(|o| Header::of(&entry(&o)))
    }

    fn toggle_group(&self, h: &Header) {
        self.look.groups.borrow().toggle(&self.loc.borrow(), h.place);
        self.regroup();
        // The keyboard goes on from the title.
        let at = (0..self.selection.n_items()).find(|&i| self.header_at(i).is_some_and(|x| x.place == h.place));
        if let Some(i) = at {
            self.keyboard_to(i);
        }
    }

    // ---- filter, marks and free space ----------------------------------------------

    fn wire_filter(self: &Rc<Self>) {
        // Letters typed in the list open the bar and go into it.
        let bar = self.filter_bar.clone();
        let list = self.stack.clone();
        let capture = move || bar.set_key_capture_widget(Some(&list).filter(|_| settings::get().typing == "filter"));
        capture();
        let weak = Rc::downgrade(self);
        settings::listen(move |change| {
            if weak.upgrade().is_none() {
                return false;
            }
            if change == Change::Session {
                capture();
            }
            true
        });
        let weak = Rc::downgrade(self);
        self.filter_text.connect_changed(move |e| {
            if let Some(t) = weak.upgrade() {
                let text = e.text().to_string();
                if t.narrow.borrow().text != text {
                    t.narrow.borrow_mut().text = text;
                    t.regroup();
                    if let Some(c) = t.ctx() {
                        c.show_state();
                    }
                }
            }
        });
        // Enter and Down go on in the list.
        let weak = Rc::downgrade(self);
        self.filter_text.connect_activate(move |_| {
            if let Some(t) = weak.upgrade() {
                t.focus_first();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| match (key, weak.upgrade()) {
            (gdk::Key::Down, Some(t)) => {
                t.focus_first();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        self.filter_text.add_controller(keys);
        let weak = Rc::downgrade(self);
        self.filter_bar.connect_search_mode_enabled_notify(move |b| {
            if let Some(t) = weak.upgrade()
                && !b.is_search_mode()
            {
                t.filter_text.set_text("");
                t.focus();
            }
        });
    }

    /// The text that the list is narrowed to.
    pub fn filter(&self) -> String {
        self.filter_text.text().into()
    }

    pub fn set_filter(&self, text: &str) {
        if self.filter_text.text() != text {
            self.filter_text.set_text(text);
        }
    }

    /// Open the bar for the text, or close it.
    pub fn toggle_filter(&self) {
        let on = !self.filter_bar.is_search_mode();
        self.filter_bar.set_search_mode(on);
        if on {
            self.filter_text.grab_focus();
        }
    }

    /// The view that shows the files.
    fn list(&self) -> gtk::Widget {
        match self.look.view.borrow().mode.as_str() {
            "icons" => self.grid.clone().upcast(),
            "columns" => self.current_column.clone().upcast(),
            _ => self.cv.clone().upcast(),
        }
    }

    pub fn focus(&self) {
        self.list().grab_focus();
    }

    /// The keyboard goes to an entry of the view that is shown. The selection stays.
    fn keyboard_to(&self, i: u32) {
        // scroll_to() moves the focus only inside a list that has it.
        self.focus();
        self.scroll_to(i, gtk::ListScrollFlags::FOCUS);
    }

    /// Bring an entry into sight in the view that is shown.
    fn scroll_to(&self, i: u32, how: gtk::ListScrollFlags) {
        match self.look.view.borrow().mode.as_str() {
            "icons" => self.grid.scroll_to(i, how, None),
            "columns" => self.current_column.scroll_to(i, how, None),
            _ => self.cv.scroll_to(i, None, how, None),
        }
    }

    /// The keyboard goes to the first selected file, else to the view.
    fn keyboard_to_selected(&self) {
        let bits = self.selection.selection();
        if bits.is_empty() { self.focus() } else { self.keyboard_to(bits.nth(0)) }
    }

    /// Focus on an entry, which becomes the only selected one.
    fn focus_on(&self, i: u32) {
        self.focus();
        self.selection.select_item(i, true);
        self.keyboard_to(i);
    }

    fn focus_first(&self) {
        let first = (0..self.selection.n_items()).find(|&i| self.selection.item(i).is_some_and(|o| entry(&o).is_item()));
        if let Some(i) = first {
            self.focus_on(i);
        }
    }

    /// Go to the name that begins with what is typed.
    fn jump(&self, c: char) {
        let shown: Vec<(u32, String)> = (0..self.selection.n_items()).filter_map(|i| self.selection.item(i).filter(|o| entry(o).is_item()).map(|o| (i, entry(&o).name.clone()))).collect();
        let bits = self.selection.selection();
        let now = (bits.size() > 0).then(|| bits.minimum()).and_then(|b| shown.iter().position(|(i, _)| *i == b));
        let names: Vec<String> = shown.iter().map(|(_, n)| n.clone()).collect();
        let to = self.ahead.borrow_mut().typed(c, &names, now);
        if let Some(i) = to {
            self.focus_on(shown[i].0);
        }
    }

    /// The list of the folder is there.
    fn listed(&self) -> bool {
        !self.loading.get() && matches!(self.stack.visible_child_name().as_deref(), Some("list" | "empty"))
    }

    /// Every entry, hidden ones included.
    fn all_entries(&self) -> Vec<FileEntry> {
        (0..self.store.n_items()).filter_map(|i| self.store.item(i)).map(|o| entry(&o).clone()).filter(FileEntry::is_item).collect()
    }

    fn set_marks(&self, marks: &HashMap<String, shellship_model::marks::Mark>) {
        let mut changed = false;
        for o in (0..self.store.n_items()).filter_map(|i| self.store.item(i)).filter_map(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
            let mut e = o.borrow_mut::<FileEntry>();
            let new = marks.get(&e.name).copied().filter(|_| e.is_item());
            changed |= e.mark != new;
            e.mark = new;
        }
        if !changed {
            return;
        }
        for item in self.name_cells.borrow().iter().filter_map(|c| c.upgrade()) {
            if let (Some(o), Some(b)) = (item.item(), item.child().and_downcast::<gtk::Box>())
                && let Some(image) = b.first_child().and_downcast::<gtk::Image>()
                && let Some(label) = image.next_sibling().and_downcast::<gtk::Label>()
            {
                show_entry(&entry(&o), &b, &image, &label);
            }
        }
    }

    fn ask_free(self: &Rc<Self>) {
        let (weak, loc) = (Rc::downgrade(self), self.loc.borrow().clone());
        glib::spawn_future_local(async move {
            let free = vfs::free_space(&loc).await;
            if let Some(t) = weak.upgrade()
                && *t.loc.borrow() == loc
                && t.listed()
            {
                t.free.set(free);
                t.update_status();
            }
        });
    }

    // ---- look of the tab ------------------------------------------------------------

    pub fn tab_look(&self) -> TabLook {
        self.tab_look.borrow().clone()
    }

    pub fn set_tab_look(self: &Rc<Self>, look: TabLook) {
        *self.tab_look.borrow_mut() = look;
        self.show_tab();
        if let Some(c) = self.ctx() {
            c.show_state();
        }
    }

    fn show_tab(&self) {
        let loc = self.loc.borrow();
        let look = self.tab_look.borrow().at(&loc);
        if let Some(page) = self.page.borrow().as_ref() {
            page.set_title(&look.title(&loc));
            page.set_tooltip(&glib::markup_escape_text(&loc.display()));
            let usual = if loc.server().is_some() { "network-server-symbolic" } else { "computer-symbolic" };
            let own = !look.icon.is_empty() || !look.colour.is_empty();
            let sign = shellship_model::signs::Sign { icon: look.picture(&loc), colour: look.colour.clone() };
            let text = own.then(|| settings::peek(|s| crate::theme::palette(s).1["text"].hex()));
            let icon = text.and_then(|t| crate::icons::file(&sign, &t)).unwrap_or_else(|| gio::ThemedIcon::new(usual).upcast());
            page.set_icon(Some(&icon));
            const SIZE: usize = 32;
            let badge = look.badge(SIZE).map(|rgba| gdk::MemoryTexture::new(SIZE as i32, SIZE as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &glib::Bytes::from_owned(rgba), SIZE * 4));
            page.set_indicator_icon(badge.as_ref());
            page.set_indicator_tooltip(if look.pinned { "Pinned" } else { "" });
            // The tab has the class of its page, see `colour_tabs`.
            let child = page.child();
            shellship_model::tablook::COLOURS.iter().for_each(|c| child.remove_css_class(&format!("tab-{}", c.0)));
            if look.rgb().is_some() {
                child.add_css_class(&format!("tab-{}", look.colour));
            }
            if let Some(bar) = child.ancestor(adw::TabView::static_type()).and_then(|v| v.prev_sibling()).and_then(|row| row.first_child()).and_downcast::<adw::TabBar>() {
                colour_tabs(bar.upcast_ref());
            }
        }
    }

    // ---- chrome -----------------------------------------------------------------

    fn update_chrome(self: &Rc<Self>) {
        let loc = self.loc.borrow().clone();
        // The tab names the device (this computer or the server); the path bar
        // below shows where on it.
        self.show_tab();
        self.build_pathbar(&loc);
    }

    /// The full path, one button per folder: "/ var / www / site".
    fn build_pathbar(self: &Rc<Self>, loc: &Location) {
        while let Some(c) = self.pathbar.first_child() {
            self.pathbar.remove(&c);
        }
        for (i, (name, target)) in loc.crumbs().into_iter().enumerate() {
            let label = if i == 0 {
                // The root; a server tab still on its way to the login folder shows "~".
                if target.path_string().is_empty() { "~".to_string() } else { "/".to_string() }
            } else {
                if i > 1 {
                    self.pathbar.append(&gtk::Label::builder().label("/").css_classes(["crumb-sep"]).build());
                }
                name
            };
            let b = gtk::Button::builder().label(label).tooltip_text(target.display()).css_classes(["flat"]).build();
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(t) = weak.upgrade()
                    && *t.loc.borrow() != target {
                        t.navigate(target.clone());
                    }
            });
            self.pathbar.append(&b);
        }
        // Long paths scroll: keep the current folder in view.
        if let Some(scroll) = self.pathbar.parent().and_then(|v| v.parent()).and_downcast::<gtk::ScrolledWindow>() {
            glib::idle_add_local_once(move || {
                let adj = scroll.hadjustment();
                adj.set_value(adj.upper());
            });
        }
    }

    fn selected_names(&self) -> Vec<String> {
        let bits = self.selection.selection();
        (0..bits.size()).filter_map(|i| self.selection.item(bits.nth(i as u32))).filter(|o| entry(o).is_item()).map(|o| entry(&o).name.clone()).collect()
    }


    /// The selected entries, in list order.
    pub fn selected_entries(&self) -> Vec<FileEntry> {
        let bits = self.selection.selection();
        (0..bits.size()).filter_map(|i| self.selection.item(bits.nth(i as u32))).map(|o| entry(&o).clone()).filter(FileEntry::is_item).collect()
    }

    /// Every name in the folder, hidden ones included.
    pub fn all_names(&self) -> HashSet<String> {
        (0..self.store.n_items()).filter_map(|i| self.store.item(i)).filter(|o| entry(o).is_item()).map(|o| entry(&o).name.clone()).collect()
    }

    /// The names of all files, without folders.
    pub fn file_names(&self) -> HashSet<String> {
        (0..self.store.n_items()).filter_map(|i| self.store.item(i)).filter(|o| entry(o).is_item() && !entry(o).is_dir).map(|o| entry(&o).name.clone()).collect()
    }

    /// Reload and select `name` (after creating or renaming it).
    pub fn reload_selecting(self: &Rc<Self>, name: &str) {
        self.load(Some(name.to_string()));
    }
    /// 1 while the listing starts with the ".." row (not counted as an item).
    fn parent_rows(&self) -> u32 {
        u32::from(self.store.item(0).is_some_and(|o| entry(&o).is_parent_row()))
    }

    /// The rows that are not files: "..", titles of groups. They are first in the store.
    fn extra_rows(&self) -> u32 {
        (0..self.store.n_items()).take_while(|&i| self.store.item(i).is_some_and(|o| !entry(&o).is_item())).count() as u32
    }

    /// The pane's status line: counts, selection size, free space.
    pub fn update_status(&self) {
        let Some(pane) = self.pane.borrow().upgrade() else { return };
        if pane.current().map(|t| std::ptr::eq(&*t, self)) != Some(true) {
            return;
        }
        let extra = self.extra_rows();
        // The files of a closed group count.
        let grouped = (self.look.groups.borrow().by() != Group::None).then(|| (0..extra).filter_map(|i| self.store.item(i)).filter_map(|o| Header::of(&entry(&o))).map(|h| h.count).sum());
        let shown = grouped.unwrap_or_else(|| self.selection.n_items() - u32::from(self.selection.item(0).is_some_and(|o| entry(&o).is_parent_row())));
        let hidden = (self.store.n_items() - extra).saturating_sub(shown);
        let chosen = self.selected_entries();
        let selected = chosen.len();
        let mut text = format!("{shown} item{}", if shown == 1 { "" } else { "s" });
        if hidden > 0 {
            text.push_str(&format!(" ({hidden} hidden)"));
        }
        if selected > 0 {
            let bytes: u64 = chosen.iter().filter(|e| !e.is_dir || e.counted).map(|e| e.size).sum();
            if bytes > 0 {
                text.push_str(&format!(", {selected} selected ({})", fmt::human_size(bytes)));
            } else {
                text.push_str(&format!(", {selected} selected"));
            }
        }
        if let Some(free) = self.free.get() {
            text.push_str(&format!(" — {} available", fmt::human_size(free)));
        }
        pane.status.set_label(&text);
    }

}

// ---- columns ---------------------------------------------------------------------

fn name_column(cells: &Cells) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let cells = cells.clone();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        keep_cell(&cells, item);
        let b = layout::line(1);
        b.append(&gtk::Image::builder().pixel_size(22).build());
        b.append(&gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
        b.append(&gtk::Box::builder().spacing(layout::half()).valign(gtk::Align::Center).css_classes(["shellship-tags"]).build());
        b.connect_map(mark_row);
        item.set_child(Some(&b));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let obj = item.item().unwrap();
        let e = entry(&obj);
        let b = item.child().and_downcast::<gtk::Box>().unwrap();
        // SAFETY: read back as u32 by the drag source.
        unsafe { b.set_data("shellship-pos", item.position()) };
        let image = b.first_child().and_downcast::<gtk::Image>().unwrap();
        let label = image.next_sibling().and_downcast::<gtk::Label>().unwrap();
        show_entry(&e, &b, &image, &label);
        // Colour tags as dots after the name.
        if let Some(dots) = label.next_sibling().and_downcast::<gtk::Box>() {
            while let Some(c) = dots.first_child() {
                dots.remove(&c);
            }
            for t in e.tags.iter().filter(|t| crate::tags::COLOURS.iter().any(|(id, _)| id == t)) {
                dots.append(&gtk::Box::builder().css_classes(["tag-dot", t.as_str()]).build());
            }
        }
        if e.is_hidden() {
            b.add_css_class("hidden-file");
        } else {
            b.remove_css_class("hidden-file");
        }
    });
    let sorter = gtk::CustomSorter::new(|a, b| fmt::natural(&entry(a).name, &entry(b).name).into());
    gtk::ColumnViewColumn::builder().title("Name").factory(&factory).expand(true).resizable(false).sorter(&sorter).build()
}

fn text_column(
    title: &str,
    width: Option<i32>,
    xalign: f32,
    text: fn(&FileEntry) -> String,
    classes: &'static [&'static str],
    order: Option<fn(&FileEntry, &FileEntry) -> std::cmp::Ordering>,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let l = gtk::Label::builder().xalign(xalign).ellipsize(gtk::pango::EllipsizeMode::End).build();
        for c in classes {
            l.add_css_class(c);
        }
        item.set_child(Some(&l));
    });
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let obj = item.item().unwrap();
        let l = item.child().and_downcast::<gtk::Label>().unwrap();
        // SAFETY: read back as u32 by the drag source.
        unsafe { l.set_data("shellship-pos", item.position()) };
        let e = entry(&obj);
        l.set_label(&if e.is_header() { String::new() } else { text(&e) });
    });
    let col = gtk::ColumnViewColumn::builder().title(title).factory(&factory).fixed_width(width.unwrap_or(-1)).resizable(false).build();
    if let Some(order) = order {
        // Ties fall back to the name, so the order is stable.
        col.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
            let (a, b) = (entry(a), entry(b));
            order(&a, &b).then_with(|| fmt::natural(&a.name, &b.name)).into()
        })));
    }
    col
}

pub fn kind_of(e: &FileEntry) -> String {
    if e.is_dir {
        return "Folder".into();
    }
    let (ct, _) = gio::content_type_guess(Some(e.name.as_str()), None);
    if gio::content_type_is_unknown(&ct) {
        return match crate::filetype::icon_for(&e.name, false, e.executable()) {
            "shellship-config" => "Configuration file",
            "shellship-code" => "Source code",
            "shellship-text" => "Text document",
            "shellship-log" => "Log file",
            "shellship-executable" => "Program",
            _ => "Document",
        }
        .into();
    }
    let mut s = gio::content_type_get_description(&ct).to_string();
    if let Some(first) = s.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    s
}

/// ssh's long "REMOTE HOST IDENTIFICATION HAS CHANGED" banner, in brief;
/// other messages unchanged.
fn describe_error(message: &str) -> String {
    let m = message.trim();
    if !m.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        return m.to_string();
    }
    let lines: Vec<&str> = m.lines().map(str::trim).collect();
    let fingerprint = lines.iter().position(|l| l.contains("sent by the remote host is")).and_then(|i| lines.get(i + 1)).map(|f| f.trim_end_matches('.'));
    let old = lines.iter().find_map(|l| l.strip_prefix("Offending ")).and_then(|l| l.split_once(" key in ")).map(|(_, at)| at);
    let mut s = String::from("The server's key is not the one you trusted before. That is expected after the server was reinstalled; otherwise someone may be intercepting the connection.");
    if let Some(f) = fingerprint {
        s.push_str(&format!("\n\nIt now shows {f}"));
    }
    if let Some(at) = old {
        s.push_str(&format!("\nThe old key is saved in {at}"));
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_key_changed_in_brief() {
        let m = "ssh: @@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nThe fingerprint for the ED25519 key sent by the remote host is\nSHA256:abc.\nOffending ED25519 key in /tmp/kh:1\nHost key verification failed.";
        let d = super::describe_error(m);
        assert!(d.contains("It now shows SHA256:abc\n"));
        assert!(d.ends_with("saved in /tmp/kh:1"));
        assert_eq!(super::describe_error("plain"), "plain");
    }
}

/// What opens a file that is double-clicked (Settings > Editor).
fn usual_way() -> crate::edit::With {
    if settings::peek(|s| s.double_click == "open") { crate::edit::With::DefaultApp } else { crate::edit::With::Editor }
}

/// The file list's right-click menu for the selected entries, or for the folder
/// (all entries are window actions).
fn context_menu(tab: &Tab) -> gio::Menu {
    let entries = tab.selected_entries();
    let here = tab.loc.borrow();
    let facts = Facts {
        files: entries.iter().any(|e| !e.is_dir),
        folders: entries.iter().any(|e| e.is_dir),
        link: matches!(&entries[..], [one] if one.is_link),
        archive: entries.iter().any(shellship_model::archives::is_archive),
        remote: here.server().is_some(),
    };
    crate::actions::menu(if entries.is_empty() { actions::folder_menu() } else { actions::selection_menu(facts) })
}

// ---- icon and column views ----------------------------------------------------------------

fn bind_entry(item: &gtk::ListItem, b: &gtk::Box, image: &gtk::Image, label: &gtk::Label) {
    let obj = item.item().unwrap();
    let e = entry(&obj);
    // SAFETY: read back as u32 by the drag source and the context menu.
    unsafe { b.set_data("shellship-pos", item.position()) };
    show_entry(&e, b, image, label);
    if e.is_hidden() {
        b.add_css_class("hidden-file");
    } else {
        b.remove_css_class("hidden-file");
    }
}

/// Icon and name, or the title of a group.
fn show_entry(e: &FileEntry, b: &gtk::Box, image: &gtk::Image, label: &gtk::Label) {
    let header = Header::of(e);
    let icon = match &header {
        Some(h) => if h.open { "pan-down-symbolic" } else { "pan-end-symbolic" }.to_string(),
        None if e.is_dir => crate::theme::folder_icon(),
        None => crate::filetype::icon_for(&e.name, false, e.executable()).to_string(),
    };
    image.set_icon_name(Some(&icon));
    label.set_label(&header.as_ref().map_or(e.title(), Header::text));
    label.set_tooltip_text(e.mark.map(|m| m.text()).or(e.is_link.then_some("Symbolic link")));
    label.set_css_classes(&e.mark.map(|m| ["marked", m.id()]).unwrap_or_default().into_iter().filter(|c| !c.is_empty()).collect::<Vec<_>>());
    if header.is_some() { b.add_css_class("group-title") } else { b.remove_css_class("group-title") }
    if b.is_mapped() {
        mark_row(b);
    }
}

/// The row of a group's title has a background too; rows are used again for other entries.
/// Only for a box on the screen: GTK fills a new row before it has a parent, and a
/// reference taken and dropped then frees the row.
fn mark_row(b: &gtk::Box) {
    let row = std::iter::successors(b.parent(), |w| w.parent()).take(3).find(|w| matches!(w.css_name().as_str(), "row" | "child"));
    if let Some(row) = row {
        if b.has_css_class("group-title") { row.add_css_class("group-title") } else { row.remove_css_class("group-title") }
    }
}

/// Position of the row under the pointer.
fn row_at(view: &gtk::Widget, x: f64, y: f64) -> Option<u32> {
    position_of(view, view.pick(x, y, gtk::PickFlags::DEFAULT))
}

/// Position of the row of a view that holds this widget.
fn position_of(view: &gtk::Widget, widget: Option<gtk::Widget>) -> Option<u32> {
    // SAFETY: set in the factories with this type.
    let position = |w: &gtk::Widget| unsafe { w.data::<u32>("shellship-pos").map(|p| *p.as_ref()) };
    std::iter::successors(widget, |w| w.parent()).take_while(|w| w != view).find_map(|w| {
        // Beside the text the pointer is on the row, or on a cell.
        let inner = match w.css_name().as_str() {
            "row" | "child" => w.first_child().map(|c| if c.css_name() == "cell" { c.first_child().unwrap_or(c) } else { c }),
            "cell" => w.first_child(),
            _ => None,
        };
        position(&w).or_else(|| inner.as_ref().and_then(position))
    })
}

/// Big icon above the name (icon view).
fn icon_factory(cells: &Cells) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let cells = cells.clone();
    f.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        keep_cell(&cells, item);
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).width_request(104).css_classes(["shellship-icon-item"]).build();
        b.append(&gtk::Image::builder().pixel_size(56).build());
        b.append(&gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::Middle).justify(gtk::Justification::Center).max_width_chars(14).build());
        b.connect_map(mark_row);
        item.set_child(Some(&b));
    });
    f.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let b = item.child().and_downcast::<gtk::Box>().unwrap();
        let image = b.first_child().and_downcast::<gtk::Image>().unwrap();
        let label = image.next_sibling().and_downcast::<gtk::Label>().unwrap();
        bind_entry(item, &b, &image, &label);
    });
    f
}

/// Small icon, name, and a chevron for folders (column view).
fn name_factory(cells: Option<&Cells>) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let cells = cells.cloned();
    f.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        if let Some(c) = &cells {
            keep_cell(c, item);
        }
        let b = layout::line(1);
        b.append(&gtk::Image::builder().pixel_size(18).build());
        b.append(&gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
        b.append(&gtk::Image::builder().icon_name("go-next-symbolic").pixel_size(12).css_classes(["dim-label"]).build());
        b.connect_map(mark_row);
        item.set_child(Some(&b));
    });
    f.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let b = item.child().and_downcast::<gtk::Box>().unwrap();
        let image = b.first_child().and_downcast::<gtk::Image>().unwrap();
        let label = image.next_sibling().and_downcast::<gtk::Label>().unwrap();
        let chevron = label.next_sibling().unwrap();
        bind_entry(item, &b, &image, &label);
        chevron.set_visible(entry(&item.item().unwrap()).is_dir);
    });
    f
}

/// The keyboard is somewhere in this widget.
fn has_keyboard(w: &impl IsA<gtk::Widget>) -> bool {
    w.root().and_then(|r| r.focus()).is_some_and(|f| f == *w.upcast_ref::<gtk::Widget>() || f.is_ancestor(w))
}

fn sorted(mut v: Vec<FileEntry>, view: &View) -> Vec<FileEntry> {
    v.retain(|e| view.show_hidden || !e.is_hidden());
    v.sort_by(|a, b| shellship_model::history::folder_order(a.is_dir, b.is_dir, view.folders_first).then_with(|| fmt::natural(&a.name, &b.name)));
    v
}

impl Tab {
    /// "list", "icons" or "columns".
    fn set_view(self: &Rc<Self>, mode: &str) {
        let used = has_keyboard(&self.views);
        self.views.set_visible_child_name(mode);
        self.fill_view(false);
        if mode == "columns" {
            self.render_columns();
        }
        if used {
            self.keyboard_to_selected();
        }
    }

    /// Only the view that is shown has the files. `again`: its rows are made anew.
    fn fill_view(&self, again: bool) {
        let shown = self.views.visible_child_name();
        let has = |name: &str| shown.as_deref() == Some(name);
        let (none, files) = (None::<&gtk::MultiSelection>, Some(&self.selection));
        // Empty first, so that there are never the rows of two.
        if again || !has("list") {
            self.cv.set_model(none);
        }
        if again || !has("icons") {
            self.grid.set_model(none);
        }
        if again || !has("columns") {
            self.current_column.set_model(none);
        }
        // Setting the same model again would make the rows anew.
        match shown.as_deref() {
            Some("icons") if self.grid.model().is_none() => self.grid.set_model(files),
            Some("columns") if self.current_column.model().is_none() => self.current_column.set_model(files),
            Some("list") if self.cv.model().is_none() => self.cv.set_model(files),
            _ => {}
        }
    }

    fn wire_views(self: &Rc<Self>) {
        for v in [self.grid.clone().upcast::<gtk::Widget>(), self.current_column.clone().upcast()] {
            self.wire_view(v);
        }
        let weak = Rc::downgrade(self);
        self.grid.connect_activate(move |_, pos| {
            if let Some(t) = weak.upgrade() {
                t.activate_item(pos);
            }
        });
        let weak = Rc::downgrade(self);
        self.current_column.connect_activate(move |_, pos| {
            if let Some(t) = weak.upgrade() {
                t.activate_item(pos);
            }
        });
        // Column view: a selected folder shows its contents in the next column.
        let weak = Rc::downgrade(self);
        self.selection.connect_selection_changed(move |_, _, _| {
            if let Some(t) = weak.upgrade()
                && t.views.visible_child_name().as_deref() == Some("columns") {
                    t.update_preview_column();
                }
        });
    }

    fn column(&self, store: &gio::ListStore, select: Option<&str>, on_pick: impl Fn(&FileEntry) + 'static) -> gtk::Widget {
        let sel = gtk::SingleSelection::builder().model(store).autoselect(false).can_unselect(true).build();
        sel.set_selected(gtk::INVALID_LIST_POSITION);
        if let Some(name) = select {
            for i in 0..store.n_items() {
                if store.item(i).is_some_and(|o| entry(&o).name == name) {
                    sel.set_selected(i);
                }
            }
        }
        let list = gtk::ListView::builder().model(&sel).factory(&name_factory(None)).single_click_activate(true).css_classes(["shellship-column"]).build();
        list.connect_activate(move |l, pos| {
            if let Some(o) = l.model().and_then(|m| m.item(pos)) {
                on_pick(&entry(&o));
            }
        });
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).width_request(layout::chars(30)).build();
        if let Some(name) = select {
            let n = (0..store.n_items()).find(|&i| store.item(i).is_some_and(|o| entry(&o).name == name));
            if let Some(i) = n {
                glib::idle_add_local_once(move || list.scroll_to(i, gtk::ListScrollFlags::NONE, None));
            }
        }
        scroll.upcast()
    }

    /// Parent folders (up to three) as columns, then the current folder, then the selected subfolder.
    fn render_columns(self: &Rc<Self>) {
        // The current column leaves the window for a moment and loses the keyboard.
        let used = has_keyboard(&self.columns);
        while let Some(c) = self.columns.first_child() {
            self.columns.remove(&c);
        }
        let loc = self.loc.borrow().clone();
        let crumbs = loc.crumbs();
        let start = crumbs.len().saturating_sub(4);
        let view = self.view();
        for w in crumbs[start..].windows(2) {
            let (parent, child) = (&w[0].1, &w[1].1);
            let store = gio::ListStore::new::<glib::BoxedAnyObject>();
            let key = parent.encode();
            let cached = self.column_cache.borrow().get(&key).cloned();
            match cached {
                Some(entries) => {
                    for e in sorted(entries, &view) {
                        store.append(&glib::BoxedAnyObject::new(e));
                    }
                }
                None => {
                    // List it once in the background, then draw again.
                    let first = self.column_pending.borrow_mut().insert(key.clone());
                    if first {
                        let (weak, p) = (Rc::downgrade(self), parent.clone());
                        glib::spawn_future_local(async move {
                            let listed = vfs::list(&p).await;
                            let Some(t) = weak.upgrade() else { return };
                            t.column_pending.borrow_mut().remove(&p.encode());
                            if let Ok(entries) = listed {
                                t.column_cache.borrow_mut().insert(p.encode(), entries);
                                // Redraw once all parents are in.
                                if t.column_pending.borrow().is_empty() && t.views.visible_child_name().as_deref() == Some("columns") {
                                    t.render_columns();
                                }
                            }
                        });
                    }
                }
            }
            let (weak, dir) = (Rc::downgrade(self), parent.clone());
            let col = self.column(&store, Some(&child.name()), move |e| {
                if let Some(t) = weak.upgrade() {
                    if e.is_dir {
                        t.navigate(dir.join(&e.name));
                    } else {
                        t.navigate_selecting(dir.clone(), &e.name);
                    }
                }
            });
            self.columns.append(&col);
            self.columns.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        }
        if let Some(p) = self.current_column.parent()
            && let Some(s) = p.downcast_ref::<gtk::ScrolledWindow>() { s.set_child(None::<&gtk::Widget>) }
        self.columns.append(&gtk::ScrolledWindow::builder().child(&self.current_column).hscrollbar_policy(gtk::PolicyType::Never).width_request(layout::chars(32)).build());
        self.columns.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        let (weak, dir) = (Rc::downgrade(self), loc);
        let preview = self.column(&self.preview_store, None, move |e| {
            if let Some(t) = weak.upgrade() {
                let sel = t.selected_entries();
                if let [folder] = sel.as_slice() {
                    let inner = dir.join(&folder.name);
                    if e.is_dir {
                        t.navigate(inner.join(&e.name));
                    } else {
                        t.navigate_selecting(inner, &e.name);
                    }
                }
            }
        });
        preview.set_hexpand(true);
        self.columns.append(&preview);
        if used {
            self.keyboard_to_selected();
        }
        self.update_preview_column();
        // Scroll so the nearest parent column starts at the left edge (or as far
        // as the width allows), keeping the current folder and its preview in view.
        if let Some(s) = self.columns.parent().and_then(|v| v.parent()).and_downcast::<gtk::ScrolledWindow>() {
            let (cols, current) = (self.columns.clone(), self.current_column.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                // A ListView sits directly in its ScrolledWindow.
                let Some(cur) = current.parent() else { return };
                // The column before the current one (skip its separator).
                let target = cur.prev_sibling().and_then(|sep| sep.prev_sibling()).unwrap_or(cur);
                if let Some(b) = target.compute_bounds(&cols) {
                    let a = s.hadjustment();
                    a.set_value((b.x() as f64).min(a.upper() - a.page_size()).max(0.0));
                }
            });
        }
    }

    fn update_preview_column(self: &Rc<Self>) {
        self.preview_store.remove_all();
        let sel = self.selected_entries();
        let [folder] = sel.as_slice() else { return };
        if !folder.is_dir {
            return;
        }
        let target = self.loc.borrow().join(&folder.name);
        let (weak, name) = (Rc::downgrade(self), folder.name.clone());
        glib::spawn_future_local(async move {
            let Ok(entries) = vfs::list(&target).await else { return };
            let Some(t) = weak.upgrade() else { return };
            // Still the same selection?
            if t.selected_entries().first().map(|e| e.name.as_str()) != Some(name.as_str()) {
                return;
            }
            let view = t.view();
            t.preview_store.remove_all();
            for e in sorted(entries, &view) {
                t.preview_store.append(&glib::BoxedAnyObject::new(e));
            }
        });
    }
}

/// Left-align tab titles. AdwTab centres icon and title as a group whenever
/// the title is narrower than the tab (and has no setting for it), so each
/// title label reports a natural width above the largest tab (220 px when
/// tabs don't expand) and draws its text from the start; AdwFadingLabel then
/// clips it and fades long titles at the end.
fn left_align_titles(bar: &adw::TabBar) {
    fn walk(w: &gtk::Widget) {
        if w.type_().name() == "AdwFadingLabel" {
            if w.find_property("align").is_some() {
                w.set_property("align", 0.0f32);
            }
            if let Some(label) = w.first_child().and_downcast::<gtk::Label>()
                && !label.has_css_class("shellship-tab-title")
            {
                label.add_css_class("shellship-tab-title");
                label.set_xalign(0.0);
                let wide = settings::peek(shellship_model::theme::wide_tabs);
                label.set_size_request(layout::chars(if wide { 200 } else { 32 }), -1);
            }
            return;
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            walk(&child);
            c = child.next_sibling();
        }
    }
    walk(bar.upcast_ref());
}

/// The width of the "+" beside the tabs, and its distance from them (style.css).
const PLUS: i32 = 28;
const GAP: i32 = 3;

/// The right edge of the last tab in `row`.
fn last_tab_end(w: &gtk::Widget, row: &gtk::Widget) -> Option<i32> {
    if w.type_().name() == "AdwTab" {
        return w.compute_bounds(row).filter(|b| w.is_mapped() && b.width() > 0.0).map(|b| (b.x() + b.width()).round() as i32);
    }
    std::iter::successors(w.first_child(), |c| c.next_sibling()).filter_map(|c| last_tab_end(&c, row)).max()
}

/// Each tab gets the class for the colour of its page.
fn colour_tabs(w: &gtk::Widget) {
    let mut next = w.first_child();
    while let Some(c) = next {
        next = c.next_sibling();
        if c.type_().name() != "AdwTab" {
            colour_tabs(&c);
            continue;
        }
        let page = c.find_property("page").and_then(|_| c.property::<Option<adw::TabPage>>("page"));
        for (id, ..) in shellship_model::tablook::COLOURS {
            let class = format!("tab-{id}");
            if page.as_ref().is_some_and(|p| p.child().has_css_class(&class)) { c.add_css_class(&class) } else { c.remove_css_class(&class) }
        }
    }
}

/// The titles that are there get the room for the present width of the tabs: as wide as this, they begin at the left.
fn title_width(w: &impl IsA<gtk::Widget>, wide: bool) {
    let mut next = w.as_ref().first_child();
    while let Some(c) = next {
        next = c.next_sibling();
        if c.has_css_class("shellship-tab-title") {
            c.set_size_request(layout::chars(if wide { 200 } else { 32 }), -1);
        }
        title_width(&c, wide);
    }
}

/// Built-in list-view column widths (Name expands to fill).
fn default_width(id: &str) -> Option<i32> {
    let characters = match id {
        "octal" => 8,
        "extension" => 10,
        "size" | "owner" | "group" => 11,
        "tags" => 12,
        "permissions" => 14,
        "kind" => 16,
        "owner-group" => 17,
        "modified" | "created" | "accessed" => 18,
        _ => return None,
    };
    Some(layout::chars(characters))
}

fn extension_of(e: &FileEntry) -> String {
    if e.is_dir {
        return String::new();
    }
    std::path::Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn tags_of(e: &FileEntry) -> String {
    e.tags.iter().map(|t| crate::tags::COLOURS.iter().find(|(id, _)| id == t).map_or(t.as_str(), |(_, label)| label)).collect::<Vec<_>>().join(", ")
}

fn owner_group(e: &FileEntry) -> String {
    match (&e.owner, &e.group) {
        (Some(o), Some(g)) => format!("{o}:{g}"),
        (Some(o), None) => o.clone(),
        (None, Some(g)) => format!(":{g}"),
        (None, None) => String::new(),
    }
}

/// Right-click menu on a list-view column header: move this column, show or
/// hide columns, reset.
fn columns_menu(id: &str) -> gio::Menu {
    let menu = gio::Menu::new();
    let order = gio::Menu::new();
    order.append_item(&gio::MenuItem::new(Some("Move Left"), Some(&gio::Action::print_detailed_name("cols.move-left", Some(&id.to_variant())))));
    order.append_item(&gio::MenuItem::new(Some("Move Right"), Some(&gio::Action::print_detailed_name("cols.move-right", Some(&id.to_variant())))));
    menu.append_section(None, &order);
    let shown = gio::Menu::new();
    for (id, title) in settings::ColumnLayout::ALL.iter().filter(|(id, _)| *id != "name") {
        shown.append(Some(title), Some(&format!("cols.{id}")));
    }
    menu.append_section(Some("Show Columns"), &shown);
    let more = gio::Menu::new();
    more.append(Some("Reset Columns"), Some("cols.reset"));
    menu.append_section(None, &more);
    menu
}
