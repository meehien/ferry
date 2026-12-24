//! What is around the panes: the menu bar, the toolbar, the sidebar, and the
//! panel at the bottom with the transfers, the log and what commands print.

use std::cell::{Cell, RefCell};

use std::rc::Rc;

use shellship_model::actions::{self, Entry};
use shellship_model::afterwards::{self, Then};
use shellship_model::conn::{self, Status};
use shellship_model::favorite::Favorite;
use shellship_model::jobs::{self, Job, State};
use shellship_model::log::{self, Kind};
use shellship_model::settings::{self, ToolbarStyle, Zone};
use shellship_model::signs::{self, Sign};
use shellship_model::vfs::{Location, Server};
use shellship_model::toolbar::{self, Kind as Shape, MenuLine};
use shellship_model::{places, tags};
use slint::{ComponentHandle, Model, ModelRc};

use crate::act;
use crate::app::{JOBS, LAYOUT, SIDE, TOOLS, app};
use crate::host::Printed;
use crate::menus::Item;
use crate::models::{Lazy, reuse};
use crate::sheet::{Btn, sign};
use crate::ui;

// ---- the menu bar ------------------------------------------------------------------------------

#[must_use]
pub fn menu_titles() -> Vec<&'static str> {
    actions::menu_bar().iter().filter_map(|e| if let Entry::Sub(t, _) = e { Some(*t) } else { None }).collect()
}

/// Open a menu of the bar. A click on the open one closes it.
pub fn title(n: i32, x: f32, y: f32, click: bool) {
    let a = app();
    if a.menus.is_open() && a.bar_menu.get() == n {
        if click {
            a.menus.close();
        }
        return;
    }
    if let Some(Entry::Sub(_, inside)) = actions::menu_bar().into_iter().filter(|e| matches!(e, Entry::Sub(..))).nth(n as usize) {
        a.bar_menu.set(n);
        a.menus.open_live(move || act::entries(inside.clone()), (x, y), 0.0);
    }
}

/// With the arrow keys to the next menu of the bar. The interface answers with its place.
pub fn beside(step: i32) {
    let a = app();
    let count = menu_titles().len() as i32;
    let n = (a.bar_menu.get() + step).rem_euclid(count);
    a.menus.close();
    a.bar_menu.set(n);
}

// ---- the toolbar -------------------------------------------------------------------------------

fn tool(id: &str, label: &str, icon: &str, tip: &str) -> ui::Tool {
    let (enabled, on) = act::state(id);
    ui::Tool { id: id.into(), label: label.into(), icon: icon.into(), tip: tip.into(), shown: false, on: on == Some(true), enabled, kind: "".into(), place: "".into() }
}

fn zone(z: Zone, all: &[toolbar::Item]) -> Vec<ui::Tool> {
    let l = settings::peek(|s| s.toolbar.clone());
    let mut out = Vec::new();
    for (n, p) in l.zone(z).iter().enumerate().filter_map(|(n, id)| Some((n, all.iter().find(|p| p.id == *id)?))) {
        let with_keys = |label: &str, id: &str| crate::menus::keys(&actions::tip(label, id));
        let text = l.shows_label(&p.id, p.main);
        let from = out.len();
        match p.kind {
            Shape::Action | Shape::Toggle => out.push(ui::Tool { shown: text, ..tool(&p.action, &p.label, p.icon, &crate::menus::keys(&p.tip)) }),
            Shape::Favorites => out.push(ui::Tool { shown: text, ..tool("favorites", &p.label, p.icon, &p.tip) }),
            Shape::Connections => out.push(ui::Tool { shown: text, ..tool("connections", &p.label, p.icon, &p.tip) }),
            Shape::BackForward => out.extend([("back", "Back"), ("forward", "Forward")].map(|(id, label)| tool(id, label, id, &with_keys(label, id)))),
            Shape::Views => out.extend([("list", "List"), ("icons", "Icons"), ("columns", "Columns")].map(|(id, label)| {
                let action = format!("view-mode::{id}");
                tool(&action, label, &format!("view-{id}"), &with_keys(label, &action))
            })),
            Shape::Search => out.push(ui::Tool { kind: "search".into(), ..tool(&p.action, &p.label, p.icon, &crate::menus::keys(&p.tip)) }),
            Shape::Separator => out.push(ui::Tool { kind: "separator".into(), ..ui::Tool::default() }),
            Shape::Space => out.push(ui::Tool { kind: "space".into(), ..ui::Tool::default() }),
            Shape::Flexible => out.push(ui::Tool { kind: "flexible".into(), ..ui::Tool::default() }),
        }
        // For the menu of the right button.
        out[from..].iter_mut().for_each(|t| t.place = format!("{}:{n}", z.id()).into());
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
    app().menus.open(items(at, toolbar::menu(at)), (x, y), 0.0, 0.0);
}

/// The buttons that have no room, from number `from`.
pub fn rest_menu(from: usize, x: f32, y: f32) {
    let all = toolbar::items();
    let rest = [Zone::Start, Zone::Center, Zone::End].into_iter().flat_map(|z| zone(z, &all)).skip(from).filter(|t| !["space", "flexible"].contains(&t.kind.as_str()));
    let items = rest.map(|t| match t.kind.as_str() {
        "separator" => Item::line(),
        _ => Item::new(t.label.as_str(), move || tool_pressed(&t.id, x, y)).on(t.on).when(t.enabled),
    });
    app().menus.open(items.collect(), (x, y), 0.0, 0.0);
}

/// A button of the toolbar was pressed; the place is below it.
pub fn tool_pressed(id: &str, x: f32, y: f32) {
    let a = app();
    match id {
        "menu" => a.menus.open_live(|| act::entries(actions::main_menu()), (x, y), 30.0),
        "connections" => a.menus.open_live(|| act::entries(actions::connections_button()), (x, y), 30.0),
        "favorites" => a.menus.open_live(favorites, (x, y), 30.0),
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
            Item::new(p.name, move || app().go_to(&a, false)).picture(&icon, colour).edits(move || edit_favorite(&b), move || places::remove(&c))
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
    let mut all = vec![act::item("new-tab"), Item::line(), Item::heading("Places")];
    all.extend(places::places().into_iter().map(|p| {
        let (id, (icon, colour)) = (p.id(), picture(&p));
        Item::new(p.name, move || app().go_to(&id, true)).picture(&icon, colour)
    }));
    let servers = places::servers();
    if !servers.is_empty() {
        all.push(Item::line());
        all.push(Item::heading("Servers"));
        all.extend(servers.into_iter().map(|s| {
            let sign = signs::of_server(&s);
            Item::new(shellship_model::sites::title(&s), move || app().go(home_of(&s), true)).picture(&sign.icon, tint(&sign))
        }));
    }
    all.push(Item::line());
    all.push(act::item("connect"));
    all
}

/// The colour of a connection's icon.
pub(crate) fn tint(sign: &Sign) -> Option<slint::Color> {
    sign.rgb().map(crate::models::colour)
}

/// The icon of a favorite, and its colour.
fn picture(p: &places::Place) -> (String, Option<slint::Color>) {
    (if p.sign.icon.is_empty() { crate::icons::of(p.icon).into() } else { p.sign.icon.clone() }, tint(&p.sign))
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
    pub fn show_tools(&self, ui: &ui::AppWindow) {
        let l = settings::peek(|s| s.toolbar.clone());
        ui.global::<ui::Act>().set_narrowed(app().tab().narrow.borrow().text.as_str().into());
        ui.set_blend(l.blend);
        ui.set_tools_at(l.position.as_str().into());
        ui.set_menu_bar(l.menu_bar && !app().mac());
        ui.set_menu_titles(crate::app::titles(&menu_titles()));
        ui.set_tools(l.visible);
        ui.set_tools_under(l.style == ToolbarStyle::TextUnderIcons);
        ui.set_tools_pictures(l.style != ToolbarStyle::TextOnly);
        // One of the two always has every menu. The menu bar of macOS is at the top of the screen, often far away.
        ui.set_tools_more(!l.menu_bar || app().mac());
        let all = toolbar::items();
        ui.set_tools_start(reuse(Some(&ui.get_tools_start()), zone(Zone::Start, &all)));
        ui.set_tools_center(reuse(Some(&ui.get_tools_center()), zone(Zone::Center, &all)));
        ui.set_tools_end(reuse(Some(&ui.get_tools_end()), zone(Zone::End, &all)));
    }

    pub fn show_places(&self, ui: &ui::AppWindow) {
        let (mut spots, mut rows) = (Vec::new(), Vec::new());
        let title = |spots: &mut Vec<Spot>, rows: &mut Vec<ui::Place>, text: &str| {
            spots.push(Spot::Title);
            rows.push(ui::Place { title: text.into(), header: true, ..Default::default() });
        };
        let here = app().tab();
        title(&mut spots, &mut rows, "Places");
        for p in places::places() {
            let (id, (icon, colour)) = (p.id(), picture(&p));
            rows.push(ui::Place { title: p.name.into(), detail: p.detail.into(), icon: icon.into(), tinted: colour.is_some(), colour: colour.unwrap_or_default(), ..Default::default() });
            spots.push(Spot::Place(id, p.shellship));
        }
        let servers = places::servers();
        if !servers.is_empty() {
            title(&mut spots, &mut rows, "Servers");
        }
        for s in servers {
            let sign = signs::of_server(&s);
            let colour = tint(&sign);
            rows.push(ui::Place { title: shellship_model::sites::title(&s).into(), detail: s.label().into(), icon: sign.icon.into(), tinted: colour.is_some(), colour: colour.unwrap_or_default(), connected: conn::status(&s) == Status::Online, ..Default::default() });
            spots.push(Spot::Server(s));
        }
        title(&mut spots, &mut rows, "Devices");
        for (path, name) in crate::system::devices() {
            rows.push(ui::Place { title: name.into(), detail: path.display().to_string().into(), icon: "drive".into(), ..Default::default() });
            spots.push(Spot::Place(Location::Local(path).encode(), false));
        }
        title(&mut spots, &mut rows, "Tags");
        let now = here.narrow.borrow().tag.clone();
        for (id, label) in tags::COLOURS {
            rows.push(ui::Place { title: (*label).into(), coloured: true, colour: crate::list::tag_colour(id), on: now.as_deref() == Some(id), ..Default::default() });
            spots.push(Spot::Tag(id));
        }
        self.spots.replace(spots);
        ui.set_places(reuse(Some(&ui.get_places()), rows));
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
        let open = move || Item::new("Open in New Tab", move || app().bars.place(n, true));
        let menu = match spot {
            Some(Spot::Place(id, true)) => {
                let (a, b) = (id.clone(), id);
                vec![
                    open(),
                    Item::line(),
                    Item::new("Edit Favorite…", move || edit_favorite(&a)),
                    Item::new("Remove from Favorites", move || places::remove(&b)),
                ]
            }
            Some(Spot::Place(..)) => vec![open()],
            Some(Spot::Server(s)) => {
                let (label, off) = (s.label(), s.clone());
                let mut m = vec![open(), Item::line(), Item::new("Edit Connection…", move || crate::sheets::connection::open(Some(&label)))];
                if conn::status(&s) == Status::Online {
                    m.push(Item::new("Disconnect", move || app().disconnect(&off)));
                }
                m
            }
            _ => return,
        };
        app().menus.open(menu, at, 0.0, 0.0);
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
    lines: Rc<Lazy<ui::Line>>,
    /// The last line of the log that is in `text`.
    last: Cell<u64>,
    tick: Cell<i32>,
}

impl Bottom {
    pub(crate) fn new() -> Bottom {
        let text: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
        let t = text.clone();
        let lines = Lazy::new(move |n| t.borrow().get(n).map(|(s, bad)| ui::Line { detail: s.as_str().into(), mark: if *bad { 2 } else { 0 }, ..Default::default() }));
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

    pub fn button(&self, id: &str, at: (f32, f32)) {
        match id {
            "then" => {
                let now = afterwards::next();
                let all = Then::ALL.iter().map(|t| Item::new(t.label(), move || {
                    afterwards::choose(*t);
                    app().change(JOBS);
                }).radio(*t == now)).collect();
                app().menus.open(all, at, 32.0, 0.0);
            }
            "pause" => {
                if jobs::jobs().iter().any(|j| *j.state.borrow() == State::Running) { jobs::pause_all() } else { jobs::resume_all() }
            }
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
                app().menus.open(menu, at, 32.0, 0.0);
            }
            _ => {}
        }
        app().change(JOBS);
    }

    pub fn show(&self, ui: &ui::AppWindow) {
        let all = jobs::shown();
        self.summary(ui, &all);
        if !self.shown.get() {
            return;
        }
        let mut panels = vec![panel("Transfers", false), panel("Log", false)];
        panels.extend(self.outputs.borrow().iter().map(|o| panel(&o.title, true)));
        ui.set_panels(reuse(Some(&ui.get_panels()), panels));
        ui.set_panel(self.at.get() as i32);
        ui.set_panel_buttons(reuse(Some(&ui.get_panel_buttons()), self.buttons(&all)));
        let old = ui.get_jobs();
        let rows = all.iter().enumerate().map(|(n, j)| job(j, old.row_data(n).as_ref())).collect();
        ui.set_jobs(reuse(Some(&old), rows));
        let none = match self.at.get() {
            0 if all.is_empty() => "No transfers",
            1 if self.text.borrow().is_empty() => self.kind.get().empty(),
            _ => "",
        };
        ui.set_panel_empty(none.into());
        ui.set_log(ModelRc::from(self.lines.clone() as Rc<dyn Model<Data = ui::Line>>));
        ui.set_log_tick(self.tick.get());
        self.shown_jobs.replace(all);
    }

    fn buttons(&self, all: &[Rc<Job>]) -> Vec<Btn> {
        let text = |id: &str, label: &str, icon: &str| crate::sheet::btn(id, label).icon(icon);
        match self.at.get() {
            0 => {
                let is = |s: State| all.iter().any(|j| *j.state.borrow() == s);
                let resume = !is(State::Running) && is(State::Paused);
                let then = afterwards::next();
                vec![
                    crate::sheet::btn("then", &format!("When all are done: {}", then.label())),
                    text("pause", if resume { "Resume All" } else { "Pause All" }, if resume { "play" } else { "pause" }).when(is(State::Running) || is(State::Paused) || is(State::Queued)),
                    text("clear", "Clear Finished", "check").when(all.iter().any(|j| j.state.borrow().finished())),
                ]
            }
            1 => {
                let kinds = Kind::ALL.iter().enumerate().map(|(i, (k, label))| Btn { on: *k == self.kind.get(), ..crate::sheet::btn(&format!("kind{i}"), label) });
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

    /// The line at the bottom of the window.
    fn summary(&self, ui: &ui::AppWindow, all: &[Rc<Job>]) {
        let (text, bad) = shellship_model::keeping::summary();
        ui.set_keeping(text.into());
        ui.set_keeping_bad(bad);
        let is = |f: fn(&State) -> bool| all.iter().filter(|j| f(&j.state.borrow())).count();
        let (busy, paused) = (is(|s| matches!(s, State::Running | State::Queued)), is(|s| *s == State::Paused));
        let failed = is(|s| matches!(s, State::Failed(_)));
        let part = all.iter().find(|j| *j.state.borrow() == State::Running).and_then(jobs_part);
        let words = [(busy, if busy == 1 { "transfer" } else { "transfers" }), (paused, "paused"), (failed, "failed")];
        let text: Vec<String> = words.iter().filter(|w| w.0 > 0).map(|(n, w)| format!("{n} {w}")).collect();
        ui.set_summary(text.join(", ").into());
        ui.set_summary_part(part.map_or(-1.0, |p| p as f32));
    }
}

fn jobs_part(j: &Rc<Job>) -> Option<f64> {
    jobs::fraction(j)
}

fn panel(title: &str, closes: bool) -> ui::Panel {
    ui::Panel { title: title.into(), closes }
}

fn job(j: &Rc<Job>, old: Option<&ui::Job>) -> ui::Job {
    let state = j.state.borrow().clone();
    let waits = j.waits();
    let mut b = Vec::new();
    if matches!(state, State::Failed(_)) && j.errors.borrow().len() > 1 {
        b.push(sign("errors", "list", "Show All Errors"));
    }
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
            b.push(if waits { sign("remove", "close", "Remove from List") } else { sign("stop", "stop", "Stop") });
        }
        State::Queued => {
            b.extend([sign("start", "play", "Start Now"), sign("pause", "pause", "Pause")]);
            more(&mut b);
            b.push(sign("remove", "close", "Remove from List"));
        }
        State::Done => b.push(sign("remove", "close", "Remove from List")),
        State::Failed(_) | State::Stopped => b.extend([sign("retry", "reload", "Retry"), sign("remove", "close", "Remove from List")]),
    }
    let part = jobs::fraction(j);
    let route = j.route();
    ui::Job {
        title: format!("{}{}{}{route}", j.verb(), j.title(), if route.is_empty() { "" } else { "  " }).into(),
        icon: match &state {
            State::Done => "check",
            State::Failed(_) => "warning",
            State::Stopped => "stop",
            _ => crate::icons::of(j.icon()),
        }
        .into(),
        status: jobs::status(j).into(),
        fraction: part.unwrap_or(0.0) as f32,
        busy: part.is_none() && state == State::Running,
        bar: matches!(state, State::Running | State::Paused) && !waits,
        bad: matches!(state, State::Failed(_)),
        buttons: reuse(old.map(|o| &o.buttons), b),
    }
}

