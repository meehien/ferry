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

use crate::bars::{Bars, Bottom};
use crate::draw::{self, Colour};
use crate::host::Printed;
use crate::list::Tab;
use crate::pane::Pane;
use crate::screen::Screen;
use crate::sheet::Stack;
use crate::system::system;
use crate::{Front, desktop, front};

pub const PANES: u32 = 1;
pub const TOOLS: u32 = 2;
pub const SIDE: u32 = 4;
pub const JOBS: u32 = 8;
pub const SHEETS: u32 = 16;
pub const THEME: u32 = 32;
pub const LAYOUT: u32 = 64;
const ALL: u32 = 127;

pub struct App {
    screen: Rc<dyn Screen>,
    /// What the screen has.
    drawn: Drawn,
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
    dragged: RefCell<Option<draw::Drag>>,
    /// Files are over a pane that takes them.
    pub over: Cell<Option<usize>>,
    dirty: Cell<u32>,
    due: Cell<bool>,
    /// The lists have to get the keyboard.
    focus: Cell<bool>,
}

/// What was drawn last. A part that is still the same is not drawn again.
#[derive(Default)]
struct Drawn {
    theme: Was<draw::Theme>,
    layout: Was<draw::Layout>,
    panes: [Was<(Rc<draw::Pane>, draw::Spot)>; 2],
    tools: Was<draw::Bars>,
    places: Was<Vec<draw::Place>>,
    bottom: Was<draw::Bottom>,
    summary: Was<draw::Summary>,
    caption: Was<String>,
    toast: Was<String>,
    drag: Was<Option<draw::Drag>>,
}

struct Was<T>(RefCell<Option<T>>);

impl<T> Default for Was<T> {
    fn default() -> Was<T> {
        Was(RefCell::new(None))
    }
}

impl<T: PartialEq + Clone> Was<T> {
    /// Draw it if it is another one. Nothing here is borrowed meanwhile, because a toolkit can answer at once.
    fn show(&self, new: T, draw: impl FnOnce(&T)) {
        if self.0.borrow().as_ref() != Some(&new) {
            self.0.replace(Some(new.clone()));
            draw(&new);
        }
    }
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

/// Whether it exists yet.
pub(crate) fn is_there() -> bool {
    APP.with(|a| a.borrow().is_some())
}

impl App {
    /// Its panes come with [`App::open`].
    pub(crate) fn start(screen: Rc<dyn Screen>) -> Rc<App> {
        // What the lists of each toolkit ask for.
        let (sidebar, bottom) = match front() {
            Front::Qt => (256.0, 233.0),
            Front::Gtk => (230.0, 200.0),
            Front::Desktop => (210.0, 200.0),
        };
        let sizes = Sizes { sidebar, share: 0.5, bottom };
        let app = Rc::new(App {
            screen,
            drawn: Drawn::default(),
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
            dragged: RefCell::default(),
            over: Cell::new(None),
            dirty: Cell::new(0),
            due: Cell::new(false),
            focus: Cell::new(false),
        });
        APP.with(|a| a.replace(Some(app.clone())));
        app
    }

    pub fn screen(&self) -> &dyn Screen {
        &*self.screen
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
        // GTK and Qt go on with the same folder, at its other side.
        if !desktop() {
            self.active.set(1 - self.active.get());
        }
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
            // In Qt a new tab takes the keyboard, wherever it was.
            if crate::qt() {
                self.focus();
            }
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
        // The version for GTK has a page that offers to connect again.
        if front() == Front::Gtk {
            let tabs = self.panes().iter().flat_map(|p| p.tabs.borrow().clone()).collect::<Vec<_>>();
            tabs.iter().filter(|t| t.loc().server() == Some(server)).for_each(|t| t.failed(format!("Disconnected from {}.", server.label())));
        }
        self.change(PANES | SIDE);
    }

    pub fn connection_changed(&self, server: &Server, status: Status) {
        if status == Status::Online
            && let Some(text) = shellship_model::protocol::notice(server)
        {
            self.toast(&text);
        }
        self.change(PANES | SIDE | SHEETS);
    }

    // ---- the parts of the window ------------------------------------------------------------------

    /// The divider of the panes stays in the middle when it comes near it.
    pub fn split(&self, by: f32, begin: bool) {
        if begin {
            return self.began.set(self.sizes.get());
        }
        let (_, _, width, height) = self.screen.area();
        let all = if draw::Panes::now() == draw::Panes::Side { width } else { height };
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
        let most = (self.screen.room().1 * 0.6).max(120.0);
        self.sizes.set(Sizes { bottom: (self.began.get().bottom - by).clamp(100.0, most), ..self.sizes.get() });
        self.change(LAYOUT);
    }

    /// The part of the first pane.
    pub fn share(&self) -> f32 {
        self.sizes.get().share
    }

    /// What is dragged is at this place now.
    pub fn drag(&self, d: Option<draw::Drag>) {
        self.dragged.replace(d);
        self.change(LAYOUT);
    }

    pub fn toast(&self, text: &str) {
        let n = self.toast.borrow().0 + 1;
        self.toast.replace((n, text.into()));
        self.change(LAYOUT);
        // Long texts stay longer; in the status bar all stay as long as the desktop's do.
        // Qt's have the time that its desktop gives to them.
        let time = Duration::from_millis(if crate::qt() { 6000 } else { 2500 + 40 * text.chars().count() as u64 });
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
        self.focus.set(true);
        self.change(LAYOUT);
    }

    pub fn show_output(&self, p: &Rc<Printed>) {
        // GTK and Qt: in a window.
        if !desktop() {
            return crate::sheets::output::open(p);
        }
        self.bottom.add_output(p);
        self.change(JOBS | TOOLS);
    }
    pub fn printed(&self, p: &Rc<Printed>) {
        self.bottom.printed(p);
        self.change(JOBS);
    }

    pub fn settings_changed(&self, c: Change) {
        match c {
            Change::Theme => {
                crate::system::forget_kinds();
                self.change(THEME | PANES);
            }
            Change::Toolbar => self.change(THEME | TOOLS | PANES),
            Change::Commands | Change::Keys => self.change(TOOLS | PANES),
            // The tabs have the colours of the connections.
            Change::Favorites => self.change(SIDE | TOOLS | PANES),
            Change::Layout => self.change(LAYOUT | PANES | TOOLS | JOBS),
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
        if self.sheets.is_any() {
            self.change(SHEETS);
        }
    }

    // ---- drawing ----------------------------------------------------------------------------------

    pub fn change(&self, parts: u32) {
        self.dirty.set(self.dirty.get() | parts);
        if !self.due.replace(true) {
            self.screen.redraw();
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
    #[cfg(feature = "shots")]
    #[must_use]
    pub fn is_settled(&self) -> bool {
        let lists: f32 = self.panes().iter().map(|p| p.width()).sum();
        !self.due.get() && (lists - self.screen.room().0).abs() < 12.0
    }

    /// Tell the interface all that has changed.
    pub fn render(&self) {
        self.due.set(false);
        let parts = self.dirty.replace(0);
        let has = |p: u32| parts & p != 0;
        let (screen, drawn) = (self.screen(), &self.drawn);
        if has(THEME) {
            drawn.theme.show(theme(), |t| screen.theme(t));
        }
        if has(PANES | LAYOUT) {
            let s = self.sizes.get();
            let l = draw::Layout {
                sidebar: self.sidebar.get(),
                sidebar_width: s.sidebar,
                panes: draw::Panes::now(),
                active: self.active.get(),
                share: s.share,
                bottom: self.bottom.shown.get(),
                bottom_height: s.bottom,
            };
            drawn.layout.show(l, |l| screen.layout(l));
            let toast = self.toast.borrow().1.clone();
            drawn.toast.show(toast, |t| screen.toast(t));
            let drag = self.dragged.borrow().clone();
            drawn.drag.show(drag, |d| screen.drag(d.as_ref()));
        }
        if has(PANES | LAYOUT) && self.panes.borrow().iter().all(|p| !p.tabs.borrow().is_empty()) {
            let (active, over) = (self.active.get(), self.over.get());
            for (n, p) in self.panes().iter().enumerate() {
                let new = (p.show(n == active, over == Some(n)), p.spot());
                drawn.panes[n].show(new, |(p, s)| screen.pane(n, p, s));
            }
            // GTK and Qt have the folder in the tab alone.
            let folder = if desktop() { format!("{} — ", self.tab().loc().display()) } else { String::new() };
            drawn.caption.show(folder + "ShellShip", |c| screen.caption(c));
        }
        if self.focus.take() {
            screen.focus();
        }
        if has(TOOLS | PANES) {
            drawn.tools.show(self.bars.tools(), |b| screen.tools(b));
        }
        if has(SIDE) && self.sidebar.get() {
            drawn.places.show(self.bars.places(), |p| screen.places(p));
        }
        if has(JOBS) {
            let (summary, bottom) = self.bottom.show();
            drawn.summary.show(summary, |s| screen.summary(s));
            if let Some(b) = bottom {
                drawn.bottom.show(b, |b| screen.bottom(b));
            }
        }
        if has(SHEETS) {
            screen.sheets(&self.sheets.show(screen.sheet_room()));
        }
    }

    /// Everything, now: for pictures and tests.
    #[cfg(feature = "shots")]
    pub fn render_all(&self) {
        self.change(ALL);
        self.render();
    }

    // ---- the end ----------------------------------------------------------------------------------

    /// Keep the window and its tabs for the next time, and end what runs.
    pub fn quit(&self) {
        let (big, room) = (self.screen.is_maximized(), self.screen.room());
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

fn theme() -> draw::Theme {
    let s = settings::get();
    let (dark, palette) = theme::palette(&s);
    let all: std::collections::HashMap<&str, String> = theme::variables(&s).into_iter().collect();
    // The colours of the desktop, and only the highlight is the user's.
    let desktop = crate::qt() && s.qt_theme == "desktop";
    let of = |name: &str| match name {
        "--accent-bg-color" if desktop => Colour::parse(&s.highlight),
        _ if desktop => None,
        _ => all.get(name).and_then(|c| Colour::parse(c)),
    };
    let (font, small) = system().text_sizes();
    let style = shellship_model::tablook::style();
    draw::Theme {
        dark,
        window: of("--window-bg-color"),
        text: of("--window-fg-color"),
        list: of("--view-bg-color"),
        toolbar: of("--headerbar-bg-color"),
        sidebar: of("--sidebar-bg-color"),
        popover: of("--popover-bg-color"),
        card: of("--card-bg-color"),
        accent: of("--accent-bg-color"),
        accent_text: of("--accent-color"),
        on_accent: of("--accent-fg-color"),
        border: of("--border-color"),
        zebra: of("--shellship-zebra"),
        secondary: of("--shellship-secondary"),
        faint: of("--shellship-faint"),
        bar: of("--shellship-bar"),
        line: of("--shellship-line"),
        other_selection: of("--shellship-inactive-selection"),
        icon: of("--shellship-icon"),
        hover: of("--shellship-hover"),
        tint: of("--shellship-tint"),
        tint_strong: of("--shellship-tint-strong"),
        tab: of("--shellship-tab-selected"),
        panel: of("--shellship-panel"),
        trough: of("--shellship-trough"),
        folder: Colour::parse(&palette["folder"].hex()).filter(|_| !desktop),
        font,
        small,
        list_text: s.list_text as f32 / 100.0,
        mono: system().mono().into(),
        wide_tabs: theme::wide_tabs(&s),
        tab_bar: style.bar,
        tab_tint: style.tint,
        desktop_icons: s.toolbar.desktop_icons,
    }
}
