//! What is around the panes: the toolbar, the sidebar, and the panel at the
//! bottom with the transfers, the log and what commands print.

use std::cell::{Cell, RefCell};

use std::rc::Rc;

use shellship_model::actions;
use shellship_model::afterwards::{self, Then};
use shellship_model::conn::{self, Status};
use shellship_model::favorite::Favorite;
use shellship_model::jobs::{self, Job, Op, State};
use shellship_model::log::{self, Kind};
use shellship_model::settings::{self, ToolbarStyle, Zone};
use shellship_model::signs::{self, Sign};
use shellship_model::vfs::{Location, Server};
use shellship_model::toolbar::{self, Kind as Shape, MenuLine};
use shellship_model::{places, tags};

use crate::act;
use crate::{Front, desktop, for_gtk, front};
use crate::app::{JOBS, LAYOUT, SIDE, TOOLS, app};
use crate::draw::{self, Btn, Colour, Line, Mark, Place, Stage, Tool, ToolKind, ToolsAt};
use crate::host::Printed;
use crate::look;
use crate::menu::{self, Item, keys};
use crate::rows::Rows;
use crate::sheet::{btn, sign};
use crate::system::system;

// ---- the toolbar -------------------------------------------------------------------------------

fn tool(id: &str, label: &str, icon: &str, tip: &str) -> Tool {
    let (enabled, on) = act::state(id);
    Tool { id: id.into(), label: label.into(), icon: icon.into(), tip: tip.into(), on: on == Some(true), enabled, ..Tool::blank() }
}

fn zone(z: Zone, all: &[toolbar::Item]) -> Vec<Tool> {
    let l = settings::peek(|s| s.toolbar.clone());
    let mut out = Vec::new();
    for (n, p) in l.zone(z).iter().enumerate().filter_map(|(n, id)| Some((n, all.iter().find(|p| p.id == *id)?))) {
        let with_keys = |label: &str, id: &str| keys(&actions::tip(label, id));
        let text = l.shows_label(&p.id, p.main);
        let from = out.len();
        match p.kind {
            Shape::Action | Shape::Toggle => out.push(Tool { shown: text, switches: matches!(p.kind, Shape::Toggle), ..tool(&p.action, &p.label, p.icon, &keys(&p.tip)) }),
            Shape::Favorites => out.push(Tool { shown: text, opens: true, ..tool("favorites", &p.label, p.icon, &p.tip) }),
            Shape::Connections => out.push(Tool { shown: text, opens: true, ..tool("connections", &p.label, p.icon, &p.tip) }),
            Shape::BackForward => out.extend([("back", "Back"), ("forward", "Forward")].map(|(id, label)| {
                let t = tool(id, label, id, &with_keys(label, id));
                // The Qt version never shows them as unavailable.
                Tool { enabled: t.enabled || crate::qt(), ..t }
            })),
            Shape::Views => out.extend([("list", "List"), ("icons", "Icons"), ("columns", "Columns")].map(|(id, label)| {
                let action = format!("view-mode::{id}");
                Tool { switches: true, ..tool(&action, label, &format!("view-{id}"), &with_keys(label, &action)) }
            })),
            Shape::Search => out.push(Tool { kind: ToolKind::Search, ..tool(&p.action, &p.label, p.icon, &keys(&p.tip)) }),
            Shape::Separator => out.push(Tool { kind: ToolKind::Separator, ..Tool::blank() }),
            Shape::Space => out.push(Tool { kind: ToolKind::Space, ..Tool::blank() }),
            Shape::Flexible => out.push(Tool { kind: ToolKind::Flexible, ..Tool::blank() }),
        }
        // For the menu of the right button.
        out[from..].iter_mut().for_each(|t| t.place = format!("{}:{n}", z.id()));
    }
    out
}

/// Return in the search field of the toolbar.
pub fn search(text: &str) {
    let t = app().tab();
    app().focus();
    if !text.trim().is_empty() {
        t.end_filter();
        crate::sheets::tool::open(shellship_model::finder::Finder::named(&t.loc(), text.trim()));
    }
}

/// The menu to edit the toolbar; `place`: of the item under the pointer, or "".
pub fn bar_menu(place: &str, x: f32, y: f32) {
    fn items(at: Option<toolbar::Place>, lines: Vec<MenuLine>) -> Vec<Item> {
        lines
            .into_iter()
            .filter(|l| !matches!(l, MenuLine::Action(id) if !act::is_here(id)))
            .map(|l| match l {
                MenuLine::Do { id, label, on } => {
                    let i = Item::new(label, move || toolbar::act(at, &id));
                    on.map_or(i.clone(), |on| i.radio(on))
                }
                MenuLine::Action(id) => act::item(id),
                MenuLine::Sub(label, inside) => Item::sub(label, move || items(at, inside.clone())),
                MenuLine::Line => Item::line(),
            })
            .collect()
    }
    let at = toolbar::parse_place(place);
    menu::open(items(at, toolbar::menu(at)), (x, y), 0.0, 0.0);
}

/// The buttons that have no room, from number `from`.
pub fn rest_menu(from: usize, x: f32, y: f32) {
    let all = toolbar::items();
    let rest = [Zone::Start, Zone::Center, Zone::End].into_iter().flat_map(|z| zone(z, &all)).skip(from);
    let items = rest.filter_map(|t| match t.kind {
        ToolKind::Space | ToolKind::Flexible => None,
        ToolKind::Separator => Some(Item::line()),
        ToolKind::Button | ToolKind::Search => Some(Item::new(t.label.as_str(), move || tool_pressed(&t.id, x, y)).on(t.on).when(t.enabled)),
    });
    menu::open(items.collect(), (x, y), 0.0, 0.0);
}

/// A button of the toolbar was pressed; the place is below it.
pub fn tool_pressed(id: &str, x: f32, y: f32) {
    match id {
        "menu" => menu::open_live(|| act::entries(actions::main_menu()), (x, y), 30.0),
        "connections" => menu::open_live(|| act::entries(actions::connections_button()), (x, y), 30.0),
        "favorites" => menu::open_places(favorites, (x, y), 30.0),
        _ => act::run(id),
    }
}

/// The favorites, which can be edited and removed there.
#[must_use]
pub fn favorites() -> Vec<Item> {
    let mut all: Vec<Item> = places::places()
        .into_iter()
        .map(|p| {
            let (a, b, c) = (p.id(), p.id(), p.id());
            let (icon, colour) = picture(&p);
            Item::new(p.name, move || app().go_to(&a, false)).detail(p.detail).picture(&icon, colour).edits(move || edit_favorite(&b), move || places::remove(&c))
        })
        .collect();
    all.push(Item::line());
    all.push(act::item("add-favorite"));
    all
}

pub fn edit_favorite(id: &str) {
    if let Some(f) = Favorite::edit(id) {
        crate::sheets::tool::open(f);
    }
}

/// Below the "+" of a pane's tabs.
#[must_use]
pub fn new_tab_menu() -> Vec<Item> {
    let mut all = act::entries(actions::new_tab_menu(app().tab().loc().server().is_some()));
    all.extend(shellship_model::sites::top().into_iter().map(|s| Item::new(s.title, move || app().go(home_of(&s.server), true)).picture(&s.sign.icon, tint(&s.sign))));
    all
}

/// The colour of a connection's icon.
pub(crate) fn tint(sign: &Sign) -> Option<Colour> {
    sign.rgb().and_then(Colour::parse)
}

/// The icon of a favorite, and its colour.
fn picture(p: &places::Place) -> (String, Option<Colour>) {
    // The desktops of Qt have one for a pair.
    let usual = if crate::qt() && p.right.is_some() { "view-split-left-right".into() } else { look::of(p.icon) };
    (if p.sign.icon.is_empty() { usual.into() } else { p.sign.icon.clone() }, tint(&p.sign))
}

pub(crate) fn home_of(s: &Server) -> Location {
    Location::Remote { server: s.clone(), path: String::new() }
}

// ---- the sidebar --------------------------------------------------------------------------------

#[derive(Clone)]
enum Spot {
    Title,
    /// Its id, and whether it is a favorite.
    Place(String, bool),
    Server(Server),
    Tag(&'static str),
}

#[derive(Default)]
pub struct Bars {
    spots: RefCell<Vec<Spot>>,
}

impl Bars {
    #[must_use]
    pub fn tools(&self) -> draw::Bars {
        let l = settings::peek(|s| s.toolbar.clone());
        let all = toolbar::items();
        draw::Bars {
            blend: l.blend,
            menu_bar: crate::act::menu_bar() && !app().screen().is_mac(),
            menu_titles: menu::bar().into_iter().map(|(t, _)| t.to_string()).collect(),
            tools: l.visible,
            tools_at: ToolsAt::of(l.position.as_str()),
            tools_start: zone(Zone::Start, &all),
            tools_center: zone(Zone::Center, &all),
            tools_end: zone(Zone::End, &all),
            tools_under: l.style == ToolbarStyle::TextUnderIcons,
            tools_pictures: l.style != ToolbarStyle::TextOnly,
            // One of the two always has every menu. The menu bar of macOS is at the top of the screen, often far away.
            tools_more: true,
            narrowed: app().tab().narrow.borrow().text.clone(),
        }
    }

    pub fn places(&self) -> Vec<Place> {
        let (mut spots, mut rows) = (Vec::new(), Vec::new());
        let title = |spots: &mut Vec<Spot>, rows: &mut Vec<Place>, text: &str| {
            spots.push(Spot::Title);
            rows.push(Place { title: text.into(), header: true, ..Place::blank() });
        };
        let here = app().tab();
        // GTK calls them as its menus do.
        title(&mut spots, &mut rows, for_gtk("Favorites", "Places"));
        for p in places::places() {
            let (id, (icon, tint)) = (p.id(), picture(&p));
            rows.push(Place { title: p.name, detail: p.detail, icon, tint, ..Place::blank() });
            spots.push(Spot::Place(id, p.shellship));
        }
        let servers = places::servers();
        if !servers.is_empty() {
            title(&mut spots, &mut rows, "Servers");
        }
        for s in servers {
            let sign = signs::of_server(&s);
            let tint = tint(&sign);
            // Qt does not show it there.
            let status = (!crate::qt()).then(|| conn::status(&s));
            rows.push(Place { title: shellship_model::sites::title(&s), detail: s.label(), icon: sign.icon, tint, server: true, connected: status == Some(Status::Online), connecting: status == Some(Status::Connecting), ..Place::blank() });
            spots.push(Spot::Server(s));
        }
        title(&mut spots, &mut rows, "Devices");
        for (path, name) in system().devices() {
            // GTK and Qt have the pictures of the desktop for them.
            let icon = match front() {
                Front::Gtk if system().is_removable(&path) => "drive-removable-media-symbolic",
                Front::Gtk => "drive-harddisk-symbolic",
                Front::Qt if path.parent().is_none() => "drive-harddisk-root",
                Front::Qt => "drive-harddisk",
                Front::Desktop => "drive",
            };
            // GNOME says where it is as its files do.
            let detail = for_gtk(places::tilde(&path), path.display().to_string());
            let title = if name.is_empty() { crate::words::FILE_SYSTEM.into() } else { name };
            rows.push(Place { title, aside: detail.clone(), detail, icon: icon.into(), ..Place::blank() });
            spots.push(Spot::Place(Location::Local(path).encode(), false));
        }
        title(&mut spots, &mut rows, "Tags");
        let now = here.narrow.borrow().tag.clone();
        for (id, label) in tags::COLOURS {
            // GTK has a tip for it.
            let detail = if front() == Front::Gtk { format!("Show only items tagged {label}") } else { String::new() };
            // Qt says it in the pane alone.
            rows.push(Place { title: (*label).into(), detail, colour: Some(crate::list::tag_colour(id)), on: !crate::qt() && now.as_deref() == Some(id), ..Place::blank() });
            spots.push(Spot::Tag(id));
        }
        self.spots.replace(spots);
        rows
    }

    pub fn place(&self, n: usize, new_tab: bool) {
        let spot = self.spots.borrow().get(n).cloned();
        match spot {
            Some(Spot::Place(id, _)) => app().go_to(&id, new_tab),
            Some(Spot::Server(s)) => app().go(home_of(&s), new_tab),
            Some(Spot::Tag(id)) => {
                let t = app().tab();
                let same = t.narrow.borrow().tag.as_deref() == Some(id);
                t.set_tag((!same).then(|| id.to_string()));
                app().toast(&if same { "Showing all items".to_string() } else { format!("Showing only items tagged {}. Click the tag again to show all.", crate::list::tag_label(id)) });
                app().change(SIDE);
            }
            _ => {}
        }
    }

    pub fn place_menu(&self, n: usize, at: (f32, f32)) {
        let spot = self.spots.borrow().get(n).cloned();
        let mut menu = match spot {
            Some(Spot::Place(id, true)) => {
                let (a, b) = (id.clone(), id);
                vec![
                    Item::new("Edit Favorite…", move || edit_favorite(&a)).pictured("document-edit"),
                    Item::new("Remove from Favorites", move || places::remove(&b)).pictured("list-remove"),
                ]
            }
            Some(Spot::Place(..)) => vec![],
            Some(Spot::Server(s)) => {
                let (label, off) = (s.label(), s.clone());
                let mut m = vec![Item::new("Edit Connection…", move || crate::sheets::connection::open(Some(&label))).pictured("document-edit")];
                // GTK and Qt have it in the menu of the pane and of the window.
                if desktop() && conn::status(&s) == Status::Online {
                    m.push(Item::new("Disconnect", move || app().disconnect(&off)));
                }
                m
            }
            _ => return,
        };
        // Those of GTK and Qt have only what a click with a key can't do.
        if desktop() {
            if !menu.is_empty() {
                menu.insert(0, Item::line());
            }
            menu.insert(0, Item::new("Open in New Tab", move || app().bars.place(n, true)));
        }
        if menu.is_empty() {
            return;
        }
        menu::open(menu, at, 0.0, 0.0);
    }
}

// ---- the panel at the bottom ------------------------------------------------------------------------

pub struct Bottom {
    pub shown: Cell<bool>,
    /// 0: transfers, 1: log, then what commands print.
    at: Cell<usize>,
    kind: Cell<Kind>,
    outputs: RefCell<Vec<Rc<Printed>>>,
    shown_jobs: RefCell<Vec<Rc<Job>>>,
    text: Rc<RefCell<Vec<(String, bool)>>>,
    lines: Rc<Rows<Line>>,
    /// The last line of the log that is in `text`.
    last: Cell<u64>,
    tick: Cell<i32>,
}

impl Bottom {
    pub(crate) fn new() -> Bottom {
        let text: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
        let t = text.clone();
        let lines = Rows::new(move |n| t.borrow().get(n).map(|(s, bad)| Line { detail: s.clone(), mark: if *bad { Mark::Problem } else { Mark::Usual }, ..Line::blank() }));
        Bottom { shown: Cell::new(false), at: Cell::new(0), kind: Cell::new(Kind::Transfers), outputs: RefCell::default(), shown_jobs: RefCell::default(), text, lines, last: Cell::new(0), tick: Cell::new(0) }
    }

    /// Show or hide one of its parts.
    pub fn toggle(&self, n: usize) {
        let there = self.shown.get() && self.at.get() == n;
        self.shown.set(!there);
        self.select(n);
        app().change(LAYOUT | TOOLS);
    }
    pub fn is_shown(&self, n: usize) -> bool {
        self.shown.get() && self.at.get() == n
    }
    pub fn open(&self, n: usize) {
        self.shown.set(true);
        self.select(n);
        app().change(LAYOUT | TOOLS);
    }

    pub fn select(&self, n: usize) {
        self.at.set(n);
        self.read_again();
        app().change(JOBS | TOOLS);
    }

    pub fn add_output(&self, p: &Rc<Printed>) {
        self.outputs.borrow_mut().push(p.clone());
        self.open(1 + self.outputs.borrow().len());
    }

    pub fn printed(&self, p: &Rc<Printed>) {
        if self.output().is_some_and(|o| Rc::ptr_eq(&o, p)) {
            self.read_again();
        }
    }

    #[cfg(feature = "shots")]
    pub fn has_output(&self) -> bool {
        !self.outputs.borrow().is_empty()
    }

    pub fn close_output(&self, n: usize) {
        if n < 2 || n - 2 >= self.outputs.borrow().len() {
            return;
        }
        let gone = self.outputs.borrow_mut().remove(n - 2);
        if gone.running.get() {
            (gone.stop)();
        }
        if self.at.get() >= n {
            self.select(self.at.get() - 1);
        }
        app().change(JOBS);
    }

    fn output(&self) -> Option<Rc<Printed>> {
        self.outputs.borrow().get(self.at.get().checked_sub(2)?).cloned()
    }

    /// All lines of the part that is shown.
    fn read_again(&self) {
        let mut t = self.text.borrow_mut();
        t.clear();
        self.last.set(0);
        if let Some(o) = self.output() {
            t.extend(o.text.borrow().lines().map(|l| (l.to_string(), false)));
        }
        let count = t.len();
        drop(t);
        self.lines.reset(count);
        if self.at.get() == 1 {
            self.more_log(self.kind.get());
        }
        self.tick.set(self.tick.get() + 1);
    }

    /// There is something new in a log.
    pub fn more_log(&self, kind: Kind) {
        if self.at.get() != 1 || kind != self.kind.get() {
            return;
        }
        let new = log::lines(kind, self.last.get());
        if let Some(l) = new.last() {
            self.last.set(l.number);
        }
        let count = {
            let mut t = self.text.borrow_mut();
            t.extend(new.into_iter().map(|l| (l.text, l.error)));
            t.len()
        };
        self.lines.refresh(count);
        self.tick.set(self.tick.get() + 1);
        app().change(JOBS);
    }

    /// What happens when all are done, by its place in the choice.
    pub fn then(&self, n: usize) {
        if let Some(t) = Then::ALL.get(n) {
            afterwards::choose(*t);
            app().change(JOBS);
        }
    }

    pub fn button(&self, id: &str, at: (f32, f32)) {
        match id {
            "then" => {
                let now = afterwards::next();
                let all = Then::ALL.iter().map(|t| Item::new(t.label(), move || {
                    afterwards::choose(*t);
                    app().change(JOBS);
                }).radio(*t == now)).collect();
                menu::open(all, at, 32.0, 0.0);
            }
            "pause" => {
                if jobs::jobs().iter().any(|j| *j.state.borrow() == State::Running) { jobs::pause_all() } else { jobs::resume_all() }
            }
            "log" => act::run("show-log"),
            "clear" => jobs::clear_finished(),
            "kind0" | "kind1" => {
                self.kind.set(Kind::ALL[usize::from(id == "kind1")].0);
                self.read_again();
            }
            "log-clear" => {
                log::clear(self.kind.get());
                self.read_again();
            }
            "log-copy" => crate::files::copy_text(&self.all_text()),
            "log-save" => {
                let text = self.all_text();
                crate::files::save_text("Save Log", "shellship.log", text);
            }
            "stop" => {
                if let Some(o) = self.output() {
                    (o.stop)();
                }
            }
            _ => {}
        }
        app().change(JOBS);
    }

    fn all_text(&self) -> String {
        self.text.borrow().iter().map(|(l, _)| format!("{l}\n")).collect()
    }

    /// A button in a line of the transfers.
    pub fn job(&self, n: usize, id: &str, at: (f32, f32)) {
        let Some(j) = self.shown_jobs.borrow().get(n).cloned() else { return };
        match id {
            "errors" => crate::sheets::small::errors(&j.errors.borrow()),
            "start" => jobs::start_now(&j),
            "pause" => jobs::pause(&j),
            "resume" => jobs::resume(&j),
            "retry" => jobs::retry(&j),
            "stop" => jobs::stop(&j),
            "remove" => jobs::remove(&j),
            "more" => {
                let (mut menu, mut limits) = (Vec::new(), Vec::new());
                for e in jobs::menu(&j) {
                    let (job, id) = (j.clone(), e.id.clone());
                    let i = Item::new(e.label, move || jobs::act(&job, &id));
                    match e.chosen {
                        Some(on) => limits.push(i.radio(on)),
                        None => menu.push(i),
                    }
                }
                if !limits.is_empty() {
                    menu.push(Item::sub("Speed Limit", move || limits.clone()));
                }
                menu::open(menu, at, 32.0, 0.0);
            }
            _ => {}
        }
        app().change(JOBS);
    }

    /// The line at the bottom of the window, and the panel while it is open.
    pub fn show(&self) -> (draw::Summary, Option<draw::Bottom>) {
        let all = jobs::shown();
        let summary = summary(&all);
        if !self.shown.get() {
            return (summary, None);
        }
        let mut panels = vec![panel("Transfers", false)];
        if self.has_log() {
            panels.push(panel("Log", false));
        }
        panels.extend(self.outputs.borrow().iter().map(|o| panel(&o.title, true)));
        let none = match self.at.get() {
            // GNOME says it as a whole sentence would.
            0 if all.is_empty() => for_gtk("No transfers yet", "No transfers"),
            1 if self.text.borrow().is_empty() => self.kind.get().empty(),
            _ => "",
        };
        let bottom = draw::Bottom {
            panels,
            panel: self.at.get(),
            panel_buttons: self.buttons(&all),
            then: (!desktop() && self.at.get() == 0).then(|| draw::Then {
                label: "When all are done".into(),
                choices: Then::ALL.map(|t| t.label().to_string()).into(),
                chosen: Then::ALL.iter().position(|t| *t == afterwards::next()).unwrap_or(0),
                tip: "For this time only".into(),
            }),
            jobs: all.iter().map(job).collect(),
            log: self.lines.clone(),
            panel_empty: none.into(),
            about: if self.at.get() == 0 { about(&all) } else { String::new() },
            foot: if self.at.get() == 0 { foot() } else { String::new() },
            log_tick: self.tick.get(),
        };
        self.shown_jobs.replace(all);
        (summary, Some(bottom))
    }

    /// GTK and Qt: it has a window of its own, as what a command prints.
    fn has_log(&self) -> bool {
        desktop()
    }

    fn buttons(&self, all: &[Rc<Job>]) -> Vec<Btn> {
        let text = |id: &str, label: &str, icon: &str| btn(id, label).icon(icon);
        match self.at.get() {
            0 => {
                let is = |s: State| all.iter().any(|j| *j.state.borrow() == s);
                let resume = !is(State::Running) && is(State::Paused);
                let then = afterwards::next();
                // GTK and Qt keep them usable, and have a choice for what comes then.
                let own = !desktop();
                let mut b = if own {
                    vec![Btn { tip: menu::tip("Log", "show-log"), ..text("log", "Log", for_gtk("shellship-log-symbolic", "list")) }]
                } else {
                    vec![btn("then", &format!("When all are done: {}", then.label())).opens()]
                };
                // The desktops have pictures of their own for this.
                let clear = match front() {
                    Front::Gtk => "edit-clear-all-symbolic",
                    Front::Qt => "clear-history",
                    Front::Desktop => "check",
                };
                b.extend([
                    text("pause", if resume { "Resume All" } else { "Pause All" }, if resume { "play" } else { "pause" }).when(own || is(State::Running) || is(State::Paused) || is(State::Queued)),
                    text("clear", "Clear Finished", clear).when(own || all.iter().any(|j| j.state.borrow().finished())),
                ]);
                b
            }
            1 => {
                let kinds = Kind::ALL.iter().enumerate().map(|(i, (k, label))| Btn { on: *k == self.kind.get(), ..btn(&format!("kind{i}"), label) });
                let some = !self.text.borrow().is_empty();
                kinds.chain([sign("log-copy", "copy", "Copy All").when(some), sign("log-save", "save", "Save…").when(some), sign("log-clear", "trash", "Clear").when(some)]).collect()
            }
            _ => {
                let running = self.output().is_some_and(|o| o.running.get());
                let mut b = vec![sign("log-copy", "copy", "Copy All")];
                if running {
                    b.insert(0, text("stop", "Stop", "stop"));
                }
                b
            }
        }
    }
}

fn count(all: &[Rc<Job>], f: fn(&State) -> bool) -> usize {
    all.iter().filter(|j| f(&j.state.borrow())).count()
}

fn about(all: &[Rc<Job>]) -> String {
    let n = |f| count(all, f);
    let (running, paused) = (n(|s| *s == State::Running), n(|s| *s == State::Paused));
    let (waiting, failed) = (n(|s| *s == State::Queued), n(|s| matches!(s, State::Failed(_))));
    if all.is_empty() { "Nothing running".into() } else { format!("{running} running · {paused} paused · {waiting} waiting · {failed} failed") }
}

/// How transfers are done, as set.
fn foot() -> String {
    settings::peek(|s| {
        let (n, by) = (s.transfers_at_once, if s.tar_folders { "tar stream" } else { "SFTP" });
        format!("{n} transfer{} at a time · retry dropped connections {} times · folders by {by}", if n == 1 { "" } else { "s" }, s.transfer_retries)
    })
}

/// The line at the bottom of the window in GTK, which is about the first transfer.
fn first(all: &[Rc<Job>], s: &mut draw::Summary) {
    let active: Vec<_> = all.iter().filter(|j| matches!(*j.state.borrow(), State::Running | State::Paused)).collect();
    let (waiting, failed) = (count(all, |s| *s == State::Queued), count(all, |s| matches!(s, State::Failed(_))));
    s.queue = [(waiting, "queued"), (failed, "failed")].iter().filter(|w| w.0 > 0).map(|(n, w)| format!("{n} {w}")).collect::<Vec<_>>().join(" · ");
    s.icon = "check".into();
    let Some(j) = active.first() else {
        let last = all.iter().find(|j| j.state.borrow().finished());
        s.summary = last.map_or("No transfers".into(), |j| format!("{} · {}", j.title(), jobs::status(j)));
        if last.is_some_and(|j| matches!(*j.state.borrow(), State::Failed(_))) {
            s.icon = "error".into();
        }
        return;
    };
    let verb = match j.op {
        Op::Delete => "Deleting",
        Op::Move => "Moving",
        Op::Copy => "Copying",
        Op::Properties => "Changing permissions of",
        Op::Compress => "Compressing",
        Op::Extract => "Extracting",
    };
    let running = active.iter().any(|j| *j.state.borrow() == State::Running);
    s.summary = format!("{verb} {}", j.title());
    s.busy = *j.state.borrow() == State::Running;
    s.summary_part = jobs::fraction(j).or(j.waits().then_some(0.0)).map(|p| p as f32);
    s.status = jobs::status(j);
    if active.len() > 1 {
        s.status.push_str(&format!("  ·  {} more", active.len() - 1));
    }
    s.pause = Some(sign("pause", if running { "pause" } else { "play" }, "Pause or resume all transfers"));
}

/// The line at the bottom of the window.
fn summary(all: &[Rc<Job>]) -> draw::Summary {
    let (keeping, keeping_bad) = shellship_model::keeping::summary();
    let is = |f| count(all, f);
    let (busy, paused) = (is(|s| matches!(s, State::Running | State::Queued)), is(|s| *s == State::Paused));
    let failed = is(|s| matches!(s, State::Failed(_)));
    let part = all.iter().find(|j| *j.state.borrow() == State::Running).and_then(|j| jobs::fraction(j));
    let words = [(busy, if busy == 1 { "transfer" } else { "transfers" }), (paused, "paused"), (failed, "failed")];
    let text: Vec<String> = words.iter().filter(|w| w.0 > 0).map(|(n, w)| format!("{n} {w}")).collect();
    // Hidden by the user it still says what runs and what went wrong.
    let shown = settings::peek(|s| s.status_bar) || !text.is_empty() || !keeping.is_empty();
    let part = part.map(|p| p as f32);
    let mut s = draw::Summary { shown, summary: text.join(", "), summary_part: part, keeping, keeping_bad, icon: String::new(), status: String::new(), queue: String::new(), busy: part.is_some(), pause: None };
    // GTK shows the first job with its buttons, Qt how many there are and how far; Windows and macOS have only the text above.
    match front() {
        Front::Gtk => first(all, &mut s),
        Front::Qt => s.summary = left(all, paused),
        Front::Desktop => {}
    }
    s
}

/// The same in Qt, which counts what is not finished and says how much of all of it is done.
fn left(all: &[Rc<Job>], paused: usize) -> String {
    let left: Vec<_> = all.iter().filter(|j| matches!(*j.state.borrow(), State::Running | State::Queued) || (*j.state.borrow() == State::Paused && !j.waits())).collect();
    let parts: Vec<f64> = left.iter().filter_map(|j| jobs::fraction(j)).collect();
    let mut text = match left.len() {
        0 if paused > 0 => format!("{paused} paused"),
        // It is a button there, which opens the panel.
        0 => "No transfers".into(),
        1 => "1 transfer".into(),
        n => format!("{n} transfers"),
    };
    if !left.is_empty() && !parts.is_empty() {
        text += &format!(" · {}%", (parts.iter().sum::<f64>() / parts.len() as f64 * 100.0) as i32);
    }
    text
}

fn panel(title: &str, closes: bool) -> draw::Panel {
    draw::Panel { title: title.into(), closes }
}

fn job(j: &Rc<Job>) -> draw::Job {
    let state = j.state.borrow().clone();
    let waits = j.waits();
    let mut b = Vec::new();
    if matches!(state, State::Failed(_)) && j.errors.borrow().len() > 1 {
        // GNOME writes tips as sentences, here and below.
        b.push(sign("errors", "list", for_gtk("Show all errors", "Show All Errors")));
    }
    let (queue, list) = for_gtk(("Remove from the queue", "Remove from the list"), ("Remove from List", "Remove from List"));
    let more = |b: &mut Vec<Btn>| {
        if !jobs::menu(j).is_empty() {
            b.push(sign("more", "more", "Order and Speed"));
        }
    };
    match state {
        State::Running => {
            if j.can_pause() {
                b.push(sign("pause", "pause", "Pause"));
            }
            more(&mut b);
            b.push(sign("stop", "stop", "Stop"));
        }
        State::Paused => {
            b.push(sign("resume", "play", "Resume"));
            more(&mut b);
            b.push(if waits { sign("remove", "close", queue) } else { sign("stop", "stop", "Stop") });
        }
        State::Queued => {
            b.extend([sign("start", "play", for_gtk("Start now", "Start Now")), sign("pause", "pause", "Pause")]);
            more(&mut b);
            b.push(sign("remove", "close", queue));
        }
        State::Done => b.push(sign("remove", "close", list)),
        State::Failed(_) | State::Stopped => b.extend([sign("retry", "reload", "Retry"), sign("remove", "close", list)]),
    }
    // Qt's bar stays, and is full then.
    let part = if crate::qt() && state == State::Done { Some(1.0) } else { jobs::fraction(j) };
    let (mut title, mut route) = (format!("{}{}", j.verb(), j.title()), j.route());
    // GTK has room for it below the title; Qt says it nowhere.
    if desktop() && !route.is_empty() {
        title = format!("{title}  {}", std::mem::take(&mut route));
    }
    draw::Job {
        title,
        route,
        stage: match state {
            State::Queued => Stage::Waiting,
            State::Running => Stage::Running,
            State::Paused => Stage::Paused,
            State::Done => Stage::Done,
            State::Failed(_) => Stage::Failed,
            State::Stopped => Stage::Stopped,
        },
        icon: match &state {
            // Qt's shows what is done, and its text how it ended.
            State::Done if !crate::qt() => "check".into(),
            State::Failed(_) if !crate::qt() => for_gtk("error", "warning").into(),
            State::Stopped if !crate::qt() => "stop".into(),
            _ => look::of(j.icon()).into(),
        },
        status: jobs::status(j),
        fraction: part.unwrap_or(0.0) as f32,
        busy: part.is_none() && state == State::Running,
        // Qt's lines are all as high as the others.
        bar: (crate::qt() || matches!(state, State::Running | State::Paused)) && !waits,
        bad: matches!(state, State::Failed(_)),
        buttons: b,
    }
}

