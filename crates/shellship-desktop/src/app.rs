//! The state of the window, and when the interface is told about it.
//!
//! Everything runs on one thread. Whatever changes something says which part
//! ([`App::change`]); all that changed is drawn once, when the event is over.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use shellship_model::conn::{self, Status};
use shellship_model::history::{Mirror, mirror_step};
use shellship_model::settings::{self, Change};
use shellship_model::tablook::Look;
use shellship_model::theme;
use shellship_model::vfs::{Location, Server};
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, ModelRc};

use crate::bars::{Bars, Bottom};
use crate::host::Printed;
use crate::list::Tab;
use crate::menus::Menus;
use crate::models::{colour, reuse, texts};
use crate::pane::Pane;
use crate::sheet::Stack;
use crate::ui;

pub const PANES: u32 = 1;
pub const TOOLS: u32 = 2;
pub const SIDE: u32 = 4;
pub const JOBS: u32 = 8;
pub const SHEETS: u32 = 16;
pub const MENUS: u32 = 32;
pub const THEME: u32 = 64;
pub const LAYOUT: u32 = 128;
const ALL: u32 = 255;

pub struct App {
    pub ui: ui::AppWindow,
    pub menus: Menus,
    /// The menu of the bar that is open, or -1.
    pub bar_menu: Cell<i32>,
    pub sheets: Stack,
    panes: RefCell<[Rc<Pane>; 2]>,
    active: Cell<usize>,
    pub sync_browsing: Cell<bool>,
    marking: Cell<bool>,
    /// A step is being repeated in the other pane.
    repeating: Cell<bool>,
    pub sidebar: Cell<bool>,
    /// Widths and heights of the parts, and what they were when a drag began.
    sizes: Cell<Sizes>,
    began: Cell<Sizes>,
    pub bars: Bars,
    pub bottom: Bottom,
    toast: RefCell<(u64, String)>,
    /// Files are over a pane that takes them.
    pub over: Cell<Option<usize>>,
    dirty: Cell<u32>,
    due: Cell<bool>,
    focus: Cell<i32>,
}

#[derive(Clone, Copy)]
struct Sizes {
    sidebar: f32,
    share: f32,
    bottom: f32,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// The window. It exists from the start of the program to its end.
pub fn app() -> Rc<App> {
    APP.with(|a| a.borrow().clone()).expect("the window")
}

impl App {
    /// Make the window. Its panes come with [`App::open`].
    pub fn start(ui: ui::AppWindow) -> Rc<App> {
        let sizes = Sizes { sidebar: 210.0, share: 0.5, bottom: 200.0 };
        let app = Rc::new(App {
            ui,
            menus: Menus::default(),
            bar_menu: Cell::new(-1),
            sheets: Stack::default(),
            panes: RefCell::default(),
            active: Cell::new(0),
            sync_browsing: Cell::new(false),
            marking: Cell::new(false),
            repeating: Cell::new(false),
            sidebar: Cell::new(false),
            sizes: Cell::new(sizes),
            began: Cell::new(sizes),
            bars: Bars::default(),
            bottom: Bottom::new(),
            toast: RefCell::default(),
            over: Cell::new(None),
            dirty: Cell::new(0),
            due: Cell::new(false),
            focus: Cell::new(0),
        });
        app.set_mac(cfg!(target_os = "macos"));
        app.ui.set_menus(app.menus.model());
        APP.with(|a| a.replace(Some(app.clone())));
        app
    }

    /// The tabs of the last time, or `open` in the first pane, and home where there are none.
    pub fn open(&self, open: Vec<Location>) {
        let s = settings::get();
        for (i, pane) in self.panes().iter().enumerate() {
            let (tabs, selected) = if s.restore_session { s.session.get(i).cloned().unwrap_or_default() } else { Default::default() };
            let own = i == 0 && !open.is_empty();
            if own {
                open.iter().for_each(|l| {
                    pane.open(l.clone());
                });
            } else if !pane.restore(&tabs, selected as usize) {
                pane.open(Location::home());
            }
        }
        self.active.set(if open.is_empty() { s.active_pane.min(1) as usize } else { 0 });
        self.change(ALL);
    }

    // ---- the panes --------------------------------------------------------------------------------

    pub fn panes(&self) -> [Rc<Pane>; 2] {
        self.panes.borrow().clone()
    }
    pub fn pane(&self) -> Rc<Pane> {
        self.panes.borrow()[self.active.get()].clone()
    }
    pub fn other(&self) -> Rc<Pane> {
        self.panes.borrow()[1 - self.active.get()].clone()
    }
    pub fn tab(&self) -> Rc<Tab> {
        self.pane().tab()
    }
    pub fn active(&self) -> usize {
        self.active.get()
    }

    /// Of both panes.
    pub fn tabs(&self) -> Vec<Rc<Tab>> {
        self.panes().iter().flat_map(|p| p.tabs.borrow().clone()).collect()
    }

    pub fn activate(&self, n: usize) {
        if self.active.replace(n) != n {
            self.change(PANES | TOOLS | SIDE);
        }
    }

    pub fn swap(&self) {
        self.panes.borrow_mut().swap(0, 1);
        self.compare();
        self.change(PANES);
    }

    /// Read a folder again wherever it is shown.
    pub fn refresh(&self, folder: &Location) {
        for t in self.tabs().into_iter().filter(|t| t.loc() == *folder) {
            t.browser.reload();
        }
    }

    /// From a favorite: another device gets a tab of its own, so that the connection of this one stays.
    pub fn go(&self, loc: Location, new_tab: bool) {
        let t = self.tab();
        if !new_tab && t.loc().server() == loc.server() {
            t.browser.navigate(loc);
        } else {
            self.pane().open(loc);
        }
    }

    /// A favorite, by its id. A pair has a folder for each pane.
    pub fn go_to(&self, id: &str, new_tab: bool) {
        let Some((loc, right)) = shellship_model::places::decode(id) else { return };
        let Some(right) = right else { return self.go(loc, new_tab) };
        shellship_model::places::show_both_panes();
        let active = self.active();
        for (n, loc) in [loc, right].into_iter().enumerate() {
            self.activate(n);
            self.go(loc, new_tab);
        }
        self.activate(active);
    }

    pub fn open_as(&self, look: Look, loc: Location) {
        self.pane().open_as(look, loc);
    }

    /// Sync Browsing: repeat a step into a folder, or up, in the other pane.
    pub fn stepped(&self, tab: &Tab, from: &Location) {
        if !self.sync_browsing.get() || self.repeating.get() || !std::ptr::eq(&*self.tab(), tab) {
            return;
        }
        let other = self.other().tab();
        self.repeating.set(true);
        match mirror_step(from, &tab.loc()) {
            Some(Mirror::Into(name)) if other.browser.entries().iter().any(|e| e.is_dir && e.name == name) => other.browser.navigate(other.loc().join(&name)),
            Some(Mirror::Into(name)) => self.toast(&format!("Sync Browsing: no “{name}” in the other pane")),
            Some(Mirror::Up) => other.browser.up(),
            None => {}
        }
        self.repeating.set(false);
    }

    pub fn marking(&self) -> bool {
        self.marking.get()
    }
    pub fn set_marking(&self, on: bool) {
        self.marking.set(on);
        if !on {
            self.tabs().iter().for_each(|t| t.set_marks(Default::default()));
        }
        self.compare();
        self.change(PANES | TOOLS);
    }

    /// Mark what differs between the two folders.
    pub fn compare(&self) {
        if !self.marking.get() || self.panes.borrow().iter().any(|p| p.tabs.borrow().is_empty()) {
            return;
        }
        let [a, b] = self.panes().map(|p| p.tab());
        // A list that is not there says nothing about the other one.
        let both = a.is_listed() && b.is_listed();
        let of = |x: &Tab, y: &Tab| if both { shellship_model::marks::compare(&x.browser.entries(), &y.browser.entries()) } else { Default::default() };
        let (one, two) = (of(&a, &b), of(&b, &a));
        a.set_marks(one);
        b.set_marks(two);
    }

    pub fn disconnect(&self, server: &Server) {
        conn::disconnect(server);
        self.change(PANES | SIDE);
    }

    pub fn connection_changed(&self, server: &Server, status: Status) {
        if status == Status::Online
            && let Some(text) = shellship_model::protocol::notice(server)
        {
            self.toast(&text);
        }
        self.change(PANES | SIDE);
    }

    // ---- the parts of the window ------------------------------------------------------------------

    /// The divider of the panes stays in the middle when it comes near it.
    pub fn split(&self, by: f32, begin: bool) {
        if begin {
            return self.began.set(self.sizes.get());
        }
        let side = settings::peek(|s| s.panes == "side");
        let all = if side { self.ui.get_area_width() } else { self.ui.get_area_height() };
        let to = self.began.get().share * all + by;
        let share = if (to - all / 2.0).abs() < 28.0 { 0.5 } else { (to / all).clamp(0.15, 0.85) };
        self.sizes.set(Sizes { share, ..self.sizes.get() });
        self.change(LAYOUT);
    }
    pub fn split_reset(&self) {
        self.sizes.set(Sizes { share: 0.5, ..self.sizes.get() });
        self.change(LAYOUT);
    }
    pub fn sidebar_width(&self, by: f32, begin: bool) {
        if begin {
            return self.began.set(self.sizes.get());
        }
        self.sizes.set(Sizes { sidebar: (self.began.get().sidebar + by).clamp(140.0, 420.0), ..self.sizes.get() });
        self.change(LAYOUT);
    }
    pub fn panel_height(&self, by: f32, begin: bool) {
        if begin {
            return self.began.set(self.sizes.get());
        }
        let most = (self.room().1 * 0.6).max(120.0);
        self.sizes.set(Sizes { bottom: (self.began.get().bottom - by).clamp(100.0, most), ..self.sizes.get() });
        self.change(LAYOUT);
    }

    /// Bars and buttons as macOS has them.
    pub fn set_mac(&self, on: bool) {
        self.ui.set_mac(on);
        self.ui.global::<ui::M>().set_mac(on);
    }

    /// The menus are where macOS has them.
    pub fn mac(&self) -> bool {
        self.ui.get_mac()
    }

    /// The size of the window.
    pub fn room(&self) -> (f32, f32) {
        let w = self.ui.window();
        let s = w.size().to_logical(w.scale_factor());
        (s.width, s.height)
    }

    pub fn toast(&self, text: &str) {
        let n = self.toast.borrow().0 + 1;
        self.toast.replace((n, text.into()));
        self.change(LAYOUT);
        // Long texts stay longer.
        let time = Duration::from_millis(2500 + 40 * text.chars().count() as u64);
        shellship_model::exec::after(time, move || app().end_toast(Some(n)));
    }
    /// None: the user pressed it.
    pub fn end_toast(&self, which: Option<u64>) {
        let now = self.toast.borrow().0;
        if which.is_none_or(|n| n == now) {
            self.toast.borrow_mut().1.clear();
            self.change(LAYOUT);
        }
    }

    /// The lists get the keyboard.
    pub fn focus(&self) {
        self.focus.set(self.focus.get() + 1);
        self.change(LAYOUT);
    }

    pub fn show_output(&self, p: &Rc<Printed>) {
        self.bottom.add_output(p);
        self.change(JOBS | TOOLS);
    }
    pub fn printed(&self, p: &Rc<Printed>) {
        self.bottom.printed(p);
        self.change(JOBS);
    }

    pub fn settings_changed(&self, c: Change) {
        match c {
            Change::Theme => self.change(THEME | PANES),
            Change::Toolbar | Change::Commands | Change::Keys => self.change(TOOLS | PANES),
            // The tabs have the colours of the connections.
            Change::Favorites => self.change(SIDE | TOOLS | PANES),
            Change::Layout => self.change(LAYOUT | PANES | TOOLS),
            Change::Views => self.tabs().iter().for_each(|t| t.reload_view()),
            Change::Browsing => {
                settings::peek(shellship_model::fmt::apply);
                for t in self.tabs().iter().filter(|t| t.is_listed()) {
                    t.arrange();
                }
                self.change(PANES);
            }
            Change::Transfers | Change::Editing => self.change(JOBS),
            Change::Session => {}
        }
        if !self.sheets.is_empty() {
            self.change(SHEETS);
        }
    }

    // ---- drawing ----------------------------------------------------------------------------------

    pub fn change(&self, parts: u32) {
        self.dirty.set(self.dirty.get() | parts);
        if !self.due.replace(true) {
            slint::Timer::single_shot(Duration::ZERO, || {
                if let Some(a) = APP.with(|a| a.borrow().clone()) {
                    a.render();
                    // Slint waits with a picture until a refresh of the screen after the last one. This one is asked for
                    // directly, because the window draws only what has changed and is done long before.
                    if cfg!(windows) {
                        a.ui.window().with_winit_window(winit::window::Window::request_redraw);
                    }
                }
            });
        }
    }

    /// Before a picture is drawn: what has changed belongs in it, because the next one comes a refresh of the screen
    /// later. No timers run here, as they do things that can wait until it is drawn.
    pub fn ready(&self) {
        if self.due.get() {
            self.render();
        }
    }

    /// The lists are drawn for the size that the window has now. To measure how long that takes.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        let lists: f32 = self.panes().iter().map(|p| p.width()).sum();
        !self.due.get() && (lists - self.room().0).abs() < 12.0
    }

    /// Tell the interface all that has changed.
    pub fn render(&self) {
        self.due.set(false);
        let parts = self.dirty.replace(0);
        let has = |p: u32| parts & p != 0;
        let ui = &self.ui;
        if has(THEME) {
            self.colours();
        }
        if has(LAYOUT) {
            let s = self.sizes.get();
            ui.set_sidebar(self.sidebar.get());
            ui.set_sidebar_width(s.sidebar);
            ui.set_share(s.share);
            ui.set_bottom(self.bottom.shown.get());
            ui.set_bottom_height(s.bottom);
            ui.set_panes(settings::peek(|s| s.panes.as_str().into()));
            ui.set_toast(self.toast.borrow().1.as_str().into());
            ui.set_focus_tick(self.focus.get());
        }
        if has(PANES | LAYOUT) && self.panes.borrow().iter().all(|p| !p.tabs.borrow().is_empty()) {
            let [a, b] = self.panes();
            let (n, over) = (self.active.get(), self.over.get());
            ui.set_pane0(a.show(n == 0, over == Some(0)));
            ui.set_pane1(b.show(n == 1, over == Some(1)));
            ui.set_active(n as i32);
            let loc = self.tab().loc();
            ui.set_caption(format!("{} — ShellShip", loc.display()).into());
        }
        if has(TOOLS | PANES) {
            self.bars.show_tools(ui);
        }
        if has(SIDE) && self.sidebar.get() {
            self.bars.show_places(ui);
        }
        if has(JOBS) {
            self.bottom.show(ui);
        }
        if has(SHEETS) {
            let (w, h) = self.room();
            ui.set_sheets(reuse(Some(&ui.get_sheets()), self.sheets.show((w, h - ui.get_title_height()))));
        }
        if has(MENUS) {
            ui.set_menu_open(self.bar_menu.get());
            self.menus.show();
        }
    }

    /// Everything, now: for pictures and tests.
    pub fn render_all(&self) {
        self.change(ALL);
        self.render();
    }

    fn colours(&self) {
        let s = settings::get();
        let dark = theme::palette(&s).0;
        let all: std::collections::HashMap<&str, String> = theme::variables(&s).into_iter().collect();
        let c = self.ui.global::<ui::C>();
        let of = |name: &str| colour(all.get(name).map_or("", String::as_str));
        c.set_window(of("--window-bg-color"));
        c.set_text(of("--window-fg-color"));
        c.set_list(of("--view-bg-color"));
        c.set_toolbar(of("--headerbar-bg-color"));
        c.set_sidebar(of("--sidebar-bg-color"));
        c.set_popover(of("--popover-bg-color"));
        c.set_card(of("--card-bg-color"));
        c.set_accent(of("--accent-bg-color"));
        c.set_accent_text(of("--accent-color"));
        c.set_on_accent(of("--accent-fg-color"));
        c.set_border(of("--border-color"));
        c.set_zebra(of("--shellship-zebra"));
        c.set_secondary(of("--shellship-secondary"));
        c.set_faint(of("--shellship-faint"));
        c.set_bar(of("--shellship-bar"));
        c.set_line(of("--shellship-line"));
        c.set_column_line(of("--shellship-column-line"));
        c.set_other_selection(of("--shellship-inactive-selection"));
        c.set_icon(of("--shellship-icon"));
        c.set_hover(of("--shellship-hover"));
        c.set_tint(of("--shellship-tint"));
        c.set_tint_strong(of("--shellship-tint-strong"));
        c.set_tab(of("--shellship-tab-selected"));
        c.set_panel(of("--shellship-panel"));
        c.set_trough(of("--shellship-trough"));
        c.set_folder(colour(&theme::palette(&s).1["folder"].hex()));
        self.ui.set_dark(dark);
        let m = self.ui.global::<ui::M>();
        let (font, small) = crate::system::text_sizes();
        m.set_font(font);
        m.set_small(small);
        m.set_list(s.list_text as f32 / 100.0);
        m.set_mono(crate::system::MONO.into());
        m.set_wide_tabs(theme::wide_tabs(&s));
        let style = shellship_model::tablook::style();
        m.set_tab_bar(style.bar);
        m.set_tab_tint(style.tint);
    }

    // ---- the end ----------------------------------------------------------------------------------

    /// Keep the window and its tabs for the next time, and end what runs.
    pub fn quit(&self) {
        let w = self.ui.window();
        let (big, room) = (w.is_maximized(), self.room());
        let session = self.panes().iter().map(|p| p.stored()).collect();
        let active = self.active.get() as u32;
        settings::update(Change::Session, |s| {
            s.session = session;
            s.active_pane = active;
            s.window_maximized = big;
            if !big {
                s.window_size = ((room.0 as i32).clamp(400, 10000), (room.1 as i32).clamp(300, 10000));
            }
        });
        shellship_model::jobs::quit();
        conn::close_all();
        shellship_model::askpass::remove_socket();
    }
}

/// The titles of the menu bar, as the interface takes them.
pub fn titles(all: &[&str]) -> ModelRc<slint::SharedString> {
    texts(all)
}
