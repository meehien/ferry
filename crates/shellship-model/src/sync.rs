//! Compare and Sync: two folders with everything in them. The window lists the
//! differences with what is done for each; the user leaves some out or turns
//! them round, and the rest becomes ordinary transfers.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use shellship_core::rules::{Masks, Replace, Rules};
use shellship_core::sync::{self, Action, By, Diff, Meta, Mode, Opts, Scope, Sums, Tree};
use shellship_core::transfer::Progress;

use crate::fmt;
use crate::jobs::{Item, Op};
use crate::options::{Row, Shape};
use crate::saved;
use crate::tool::{self, Line, Mark, News, Tell, Tool};
use crate::vfs::Location;

const MODES: [(Mode, &str, &str); 3] = [(Mode::ToRight, "right", "Left → Right"), (Mode::ToLeft, "left", "Left ← Right"), (Mode::Both, "both", "Both Ways, Newer Wins")];
const BY: [(By, &str, &str); 3] = [(By::Time, "time", "Size and time"), (By::Size, "size", "Size"), (By::Content, "content", "Checksum")];

/// Two folders and how they are made equal: what is saved with a name.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub left: Location,
    pub right: Location,
    pub scope: Scope,
    pub opts: Opts,
}

impl Plan {
    pub fn new(left: &Location, right: &Location) -> Plan {
        let masks = crate::copying::normal(left.server(), right).masks;
        let hidden = crate::settings::peek(|s| s.view.show_hidden);
        Plan { left: left.clone(), right: right.clone(), scope: Scope { masks, hidden, subfolders: true, only: None }, opts: Opts::default() }
    }

    pub fn read(m: &BTreeMap<String, String>) -> Option<Plan> {
        let get = |id: &str| m.get(id).map_or("", String::as_str);
        let on = |id: &str| get(id) == "true";
        Some(Plan {
            left: Location::decode(get("left"))?,
            right: Location::decode(get("right"))?,
            scope: Scope { masks: Masks::parse(get("leave-out")), hidden: on("hidden"), subfolders: on("subfolders"), only: None },
            opts: Opts { mode: tool::chosen(&MODES, get("mode"), Mode::ToRight), by: tool::chosen(&BY, get("by"), By::Time), delete: on("delete"), existing: on("existing") },
        })
    }

    pub fn write(&self) -> BTreeMap<String, String> {
        let (s, o) = (&self.scope, &self.opts);
        [
            ("left", self.left.encode()),
            ("right", self.right.encode()),
            ("leave-out", s.masks.to_string()),
            ("hidden", s.hidden.to_string()),
            ("subfolders", s.subfolders.to_string()),
            ("mode", MODES.iter().find(|a| a.0 == o.mode).map_or("", |a| a.1).into()),
            ("by", BY.iter().find(|a| a.0 == o.by).map_or("", |a| a.1).into()),
            ("delete", o.delete.to_string()),
            ("existing", o.existing.to_string()),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into()
    }

    /// Why this cannot be done.
    pub fn problem(&self) -> Option<&'static str> {
        let open = |l: &Location| !matches!(l, Location::Remote { path, .. } if path.is_empty());
        if !open(&self.left) || !open(&self.right) {
            return Some("Wait until both folders have opened");
        }
        if self.left == self.right {
            return Some("Both sides are the same folder");
        }
        (crate::fileops::inside(&self.left, &self.right) || crate::fileops::inside(&self.right, &self.left)).then_some("One of the folders is in the other one")
    }

    /// Of the folder that is copied from, and the other one. None: both ways.
    pub fn ends(&self) -> Option<(&Location, &Location)> {
        match self.opts.mode {
            Mode::ToRight => Some((&self.left, &self.right)),
            Mode::ToLeft => Some((&self.right, &self.left)),
            Mode::Both => None,
        }
    }

    /// "→" and the like, between the names of the folders.
    pub fn arrow(&self) -> &'static str {
        match self.opts.mode {
            Mode::ToRight => "→",
            Mode::ToLeft => "←",
            Mode::Both => "↔",
        }
    }

    pub(crate) fn rules(&self, src: &Location, dest: &Location) -> Rules {
        Rules { masks: self.scope.masks.clone(), hidden: self.scope.hidden, empty_folders: true, replace: Replace::All, ..crate::copying::normal(src.server(), dest) }
    }
}

/// Why nothing was done after [`Seen::deletes_all`].
pub const EMPTY: &str = "The folder is empty, so nothing was deleted in the other one";

/// Both folders as they are now, with the checksums that are needed.
#[derive(Debug, Default)]
pub struct Seen {
    pub trees: [Tree; 2],
    sums: Sums,
}

impl Seen {
    pub fn compare(&self, o: &Opts) -> Vec<Diff> {
        sync::compare(&self.trees[0], &self.trees[1], o, &self.sums)
    }

    /// With "delete" on, all in the other folder would go, because this one
    /// has nothing. A disk that is not mounted looks like this.
    pub fn deletes_all(&self, o: &Opts) -> bool {
        let (source, target) = match o.mode {
            Mode::ToRight => (0, 1),
            Mode::ToLeft => (1, 0),
            Mode::Both => return false,
        };
        o.delete && self.trees[source].all.is_empty() && self.trees[source].out.is_empty() && !self.trees[target].all.is_empty()
    }
}

async fn scan(loc: &Location, scope: &Scope) -> Result<Tree, String> {
    let (scope, text) = (scope.clone(), |e: anyhow::Error| format!("{e:#}"));
    match loc {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || Tree::local(&p, &scope)).await.map_err(text)
        }
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move { Tree::remote(&conn.session, &path, &scope).await }).await.map_err(text)
        }
    }
}

async fn sums(loc: &Location, files: Vec<String>, progress: Arc<Progress>, reading: impl FnMut() + Send + 'static) -> Result<std::collections::HashMap<String, String>, String> {
    if files.is_empty() {
        return Ok(Default::default());
    }
    let text = |e: anyhow::Error| format!("{e:#}");
    match loc {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || sync::sums_local(&p, &files, &progress)).await.map_err(text)
        }
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move { sync::sums_remote(&conn.master, &conn.session, &path, &files, &progress, reading).await }).await.map_err(text)
        }
    }
}

/// `says` is called with what takes long.
pub async fn look(plan: &Plan, progress: &Arc<Progress>, says: impl Fn(&'static str) + Clone + Send + 'static) -> Result<Seen, String> {
    let (left, right) = tokio::join!(scan(&plan.left, &plan.scope), scan(&plan.right, &plan.scope));
    let trees = [left?, right?];
    let [a, b] = sync::unclear(&trees[0], &trees[1], &plan.opts);
    if !a.is_empty() || !b.is_empty() {
        says("Calculating checksums…");
    }
    let reading = move || says("The server has no command for checksums. The files are read from it, which takes as long as a download");
    let (a, b) = tokio::join!(sums(&plan.left, a, progress.clone(), reading.clone()), sums(&plan.right, b, progress.clone(), reading));
    Ok(Seen { trees, sums: [a?, b?] })
}

/// A transfer that does a part of it.
pub struct Work {
    pub op: Op,
    pub items: Vec<Item>,
    pub dest: Option<Location>,
    pub trash: bool,
    pub rules: Rules,
}

/// All that `chosen` needs. Copies each way, new names, and deletions (to the
/// trash on this computer).
pub fn work(plan: &Plan, chosen: &[Diff]) -> Vec<Work> {
    let mut out = Vec::new();
    for (op, action, from, to) in [
        (Op::Move, Action::MoveRight, &plan.right, &plan.right),
        (Op::Move, Action::MoveLeft, &plan.left, &plan.left),
        (Op::Copy, Action::CopyRight, &plan.left, &plan.right),
        (Op::Copy, Action::CopyLeft, &plan.right, &plan.left),
        (Op::Delete, Action::DeleteRight, &plan.right, &plan.right),
        (Op::Delete, Action::DeleteLeft, &plan.left, &plan.left),
    ] {
        let items: Vec<Item> = chosen
            .iter()
            .filter(|d| d.action == action)
            .map(|d| Item { src: from.join(d.from.as_ref().filter(|_| op == Op::Move).unwrap_or(&d.rel)), is_dir: d.is_dir, size: d.size, target_name: d.rel.clone() })
            .collect();
        if !items.is_empty() {
            let trash = op == Op::Delete && from.server().is_none();
            out.push(Work { op, items, dest: (op != Op::Delete).then(|| to.clone()), trash, rules: plan.rules(from, to) });
        }
    }
    out
}

// ---- the window ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Show {
    #[default]
    All,
    New,
    Changed,
    Moved,
    Deleted,
    Conflicts,
    Skipped,
}

const SHOW: [(Show, &str, &str); 7] = [
    (Show::All, "all", "Everything"),
    (Show::New, "new", "New"),
    (Show::Changed, "changed", "Changed"),
    (Show::Moved, "moved", "Moved"),
    (Show::Deleted, "deleted", "Deleted"),
    (Show::Conflicts, "conflicts", "Conflicts"),
    (Show::Skipped, "skipped", "Left Out"),
];

struct Entry {
    diff: Diff,
    on: bool,
}

impl Entry {
    fn is(&self, show: Show) -> bool {
        use Action::*;
        let one_side = self.diff.left.is_none() || self.diff.right.is_none();
        match show {
            Show::All => true,
            Show::New => matches!(self.diff.action, CopyRight | CopyLeft) && one_side,
            Show::Changed => matches!(self.diff.action, CopyRight | CopyLeft) && !one_side,
            Show::Moved => matches!(self.diff.action, MoveRight | MoveLeft),
            Show::Deleted => matches!(self.diff.action, DeleteRight | DeleteLeft),
            Show::Conflicts => self.diff.action == Conflict,
            Show::Skipped => !self.on && self.diff.action != Conflict,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum State {
    #[default]
    New,
    Busy(&'static str),
    Compared,
    Failed(String),
}

pub struct Sync {
    plan: RefCell<Plan>,
    /// Its name, when it is saved.
    name: RefCell<String>,
    /// Names that are selected in the pane it was opened from.
    selected: BTreeSet<String>,
    at_once: bool,
    seen: RefCell<Option<Seen>>,
    all: RefCell<Vec<Entry>>,
    show: Cell<Show>,
    /// The entries in the table.
    shown: RefCell<Vec<usize>>,
    state: RefCell<State>,
    progress: RefCell<Arc<Progress>>,
    turn: Cell<u64>,
}

impl Sync {
    /// The folders of the two panes. `selected`: names in the active one.
    pub fn open(left: &Location, right: &Location, selected: Vec<String>) -> Rc<dyn Tool> {
        Rc::new(Sync::new(Plan::new(left, right), "", selected.into_iter().collect(), false))
    }

    pub(crate) fn saved(name: &str, plan: Plan) -> Rc<dyn Tool> {
        Rc::new(Sync::new(plan, name, BTreeSet::new(), true))
    }

    fn new(plan: Plan, name: &str, selected: BTreeSet<String>, at_once: bool) -> Sync {
        Sync {
            plan: RefCell::new(plan),
            name: RefCell::new(name.into()),
            selected,
            at_once,
            seen: RefCell::default(),
            all: RefCell::default(),
            show: Cell::default(),
            shown: RefCell::default(),
            state: RefCell::default(),
            progress: RefCell::default(),
            turn: Cell::new(0),
        }
    }

    fn busy(&self) -> bool {
        matches!(*self.state.borrow(), State::Busy(_))
    }

    /// What is listed is no longer true.
    fn forget(&self) {
        self.progress.borrow().cancel();
        self.turn.set(self.turn.get() + 1);
        self.seen.take();
        self.all.take();
        self.shown.take();
        *self.state.borrow_mut() = State::New;
    }

    fn list(&self) {
        let diffs = match &*self.seen.borrow() {
            Some(s) => s.compare(&self.plan.borrow().opts),
            None => return,
        };
        *self.all.borrow_mut() = diffs.into_iter().map(|diff| Entry { on: diff.action != Action::Conflict, diff }).collect();
        self.filter();
    }

    fn filter(&self) {
        let show = self.show.get();
        *self.shown.borrow_mut() = self.all.borrow().iter().enumerate().filter(|(_, e)| e.is(show)).map(|(n, _)| n).collect();
    }

    fn compare(self: Rc<Self>, tell: Tell) {
        self.forget();
        *self.state.borrow_mut() = State::Busy("Comparing…");
        let turn = self.turn.get();
        let progress = Arc::new(Progress::default());
        *self.progress.borrow_mut() = progress.clone();
        tell(News::Changed);
        let plan = self.plan.borrow().clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (me, t) = (Rc::downgrade(&self), tell.clone());
        crate::exec::spawn_local(async move {
            while let Some(what) = rx.recv().await {
                let Some(me) = me.upgrade().filter(|m| m.turn.get() == turn && m.busy()) else { return };
                *me.state.borrow_mut() = State::Busy(what);
                t(News::Changed);
            }
        });
        crate::exec::spawn_local(async move {
            let seen = look(&plan, &progress, move |what| {
                let _ = tx.send(what);
            })
            .await;
            if self.turn.get() != turn {
                return;
            }
            match seen {
                Ok(s) => {
                    *self.seen.borrow_mut() = Some(s);
                    *self.state.borrow_mut() = State::Compared;
                    self.show.set(Show::All);
                    self.list();
                }
                Err(e) => *self.state.borrow_mut() = State::Failed(e),
            }
            tell(News::Options);
        });
    }

    fn chosen(&self) -> Vec<Diff> {
        self.all.borrow().iter().filter(|e| e.on).map(|e| e.diff.clone()).collect()
    }

    fn save(&self, name: &str) {
        let plan = self.plan.borrow().clone();
        saved::put(name, "sync", plan.write());
        *self.name.borrow_mut() = name.into();
    }

    fn suggested(&self) -> String {
        if self.name.borrow().is_empty() {
            let p = self.plan.borrow();
            saved::free_name(&format!("{} {} {}", p.left.name(), p.arrow(), p.right.name()))
        } else {
            self.name.borrow().clone()
        }
    }
}

fn describe(m: Option<Meta>) -> String {
    match m {
        None => "—".into(),
        Some(m) if m.is_dir => "Folder".into(),
        Some(m) => format!("{}, {}", fmt::human_size(m.size), fmt::time(m.mtime)),
    }
}

impl Tool for Sync {
    fn title(&self) -> String {
        "Compare and Sync".into()
    }

    fn window(&self) -> &'static str {
        "sync"
    }

    fn rows(&self) -> Vec<Row> {
        let p = self.plan.borrow();
        let mut delete = tool::switch("delete", "Delete what the source does not have", "", p.opts.delete && p.opts.mode != Mode::Both);
        delete.enabled = p.opts.mode != Mode::Both;
        let mut show = tool::choice("show", "Show", "", &SHOW, self.show.get());
        show.enabled = *self.state.borrow() == State::Compared;
        let mut rows = vec![
            tool::row("left", "Left", "", Shape::Example, p.left.display()),
            tool::row("right", "Right", "", Shape::Example, p.right.display()),
            tool::choice("mode", "Direction", "", &MODES, p.opts.mode),
            tool::choice("by", "Compare by", "", &BY, p.opts.by),
            delete,
            tool::switch("existing", "Only files that are on both sides", "", p.opts.existing),
            tool::switch("subfolders", "Include subfolders", "", p.scope.subfolders),
            tool::switch("hidden", "Include hidden files", "", p.scope.hidden),
            tool::text("leave-out", "Leave out", "", "*.log; .git/; /build", &p.scope.masks.to_string()),
            show,
        ];
        if !self.selected.is_empty() {
            let title = format!("Only the selected item{}", if self.selected.len() == 1 { "" } else { "s" });
            rows.insert(8, tool::switch("only", &title, "", p.scope.only.is_some()));
        }
        rows
    }

    fn halves(&self) -> bool {
        true
    }

    fn set(&self, id: &str, value: &str) {
        if id == "show" {
            self.show.set(tool::chosen(&SHOW, value, Show::All));
            return self.filter();
        }
        let before = self.plan.borrow().clone();
        {
            let mut p = self.plan.borrow_mut();
            let on = value == "true";
            match id {
                "mode" => p.opts.mode = tool::chosen(&MODES, value, p.opts.mode),
                "by" => p.opts.by = tool::chosen(&BY, value, p.opts.by),
                "delete" => p.opts.delete = on,
                "existing" => p.opts.existing = on,
                "leave-out" => p.scope.masks = Masks::parse(value),
                "hidden" => p.scope.hidden = on,
                "subfolders" => p.scope.subfolders = on,
                "only" => p.scope.only = on.then(|| self.selected.clone()),
                _ => {}
            }
        }
        let now = self.plan.borrow().clone();
        if now == before {
            return;
        }
        // The folders are still as they were seen; only checksums can be missing.
        let enough = now.scope == before.scope && now.opts.by != By::Content && *self.state.borrow() == State::Compared;
        if enough { self.list() } else { self.forget() }
    }

    fn columns(&self) -> Vec<&'static str> {
        vec!["Name", "Action", "Left", "Right"]
    }

    fn checks(&self) -> bool {
        true
    }

    fn count(&self) -> usize {
        self.shown.borrow().len()
    }

    fn line(&self, n: usize) -> Line {
        let (all, shown) = (self.all.borrow(), self.shown.borrow());
        let Some(e) = shown.get(n).and_then(|n| all.get(*n)) else { return Line::default() };
        let d = &e.diff;
        let slash = if d.is_dir { "/" } else { "" };
        let name = match &d.from {
            Some(from) => format!("{from}{slash} → {}{slash}", d.rel),
            None => format!("{}{slash}", d.rel),
        };
        let action = match d.action {
            Action::CopyRight => "Copy to the right",
            Action::CopyLeft => "Copy to the left",
            Action::DeleteRight => "Delete on the right",
            Action::DeleteLeft => "Delete on the left",
            Action::MoveRight => "Move on the right",
            Action::MoveLeft => "Move on the left",
            Action::Conflict => "Conflict",
        };
        let conflict = d.action == Action::Conflict;
        Line {
            hint: format!("{name}\n{}", d.reason),
            cells: vec![name, action.into(), describe(d.left), describe(d.right)],
            mark: if conflict { Mark::Problem } else if e.on { Mark::None } else { Mark::Dim },
            check: (!conflict).then_some(e.on),
        }
    }

    fn status(&self) -> String {
        if let Some(p) = self.plan.borrow().problem() {
            return p.into();
        }
        match &*self.state.borrow() {
            State::New => String::new(),
            State::Busy(what) => (*what).into(),
            State::Failed(e) => format!("Can't compare: {e}"),
            State::Compared => {
                let all = self.all.borrow();
                if all.is_empty() {
                    return "Both sides are the same".into();
                }
                let of = |show: &[Show]| all.iter().filter(|e| e.on && show.iter().any(|s| e.is(*s))).collect::<Vec<_>>();
                let copies = of(&[Show::New, Show::Changed]);
                let mut out = Vec::new();
                if !copies.is_empty() {
                    out.push(format!("{} to copy ({})", copies.len(), fmt::human_size(copies.iter().map(|e| e.diff.size).sum())));
                }
                let conflicts = all.iter().filter(|e| e.is(Show::Conflicts)).count();
                for (n, what) in [(of(&[Show::Moved]).len(), "to move"), (of(&[Show::Deleted]).len(), "to delete"), (all.iter().filter(|e| e.is(Show::Skipped)).count(), "left out")] {
                    if n > 0 {
                        out.push(format!("{n} {what}"));
                    }
                }
                if conflicts > 0 {
                    out.push(format!("{conflicts} conflict{}", if conflicts == 1 { "" } else { "s" }));
                }
                out.join(", ")
            }
        }
    }

    fn button(&self) -> (String, bool) {
        if self.plan.borrow().problem().is_some() {
            return ("Compare".into(), false);
        }
        match &*self.state.borrow() {
            State::New | State::Failed(_) => ("Compare".into(), true),
            State::Busy(_) => ("Stop".into(), true),
            State::Compared => ("Sync".into(), self.all.borrow().iter().any(|e| e.on)),
        }
    }

    fn buttons(&self) -> Vec<(&'static str, &'static str, bool)> {
        let p = self.plan.borrow();
        let fine = p.problem().is_none();
        vec![
            ("save", "Save…", fine),
            ("keep", "Keep in Sync", fine && crate::keeping::problem(&p).is_none()),
            ("again", "Compare Again", *self.state.borrow() == State::Compared),
        ]
    }

    fn menu(&self, lines: &[usize]) -> Vec<(&'static str, &'static str)> {
        let (all, shown) = (self.all.borrow(), self.shown.borrow());
        let of: Vec<&Entry> = lines.iter().filter_map(|n| shown.get(*n)).filter_map(|n| all.get(*n)).collect();
        let mut out = Vec::new();
        if of.iter().any(|e| e.on) {
            out.push(("skip", "Leave Out"));
        }
        if of.iter().any(|e| !e.on && e.diff.action != Action::Conflict) {
            out.push(("include", "Include"));
        }
        if of.iter().any(|e| e.diff.reversed().is_some()) {
            out.push(("reverse", "Reverse Direction"));
        }
        if of.iter().any(|e| e.diff.action == Action::Conflict && e.diff.decided(Action::CopyRight).is_some()) {
            out.push(("to-right", "Copy to the Right"));
            out.push(("to-left", "Copy to the Left"));
        }
        out
    }

    fn act(self: Rc<Self>, id: &str, lines: &[usize], tell: &Tell) {
        match id {
            "again" => return self.compare(tell.clone()),
            "save" => return tell(News::Ask { title: "Save Sync".into(), value: self.suggested() }),
            "keep" => {
                let name = self.suggested();
                self.save(&name);
                crate::keeping::keep(&name, true);
                return tell(News::Close);
            }
            _ => {}
        }
        {
            let shown = self.shown.borrow();
            let mut all = self.all.borrow_mut();
            for n in lines.iter().filter_map(|n| shown.get(*n)) {
                let Some(e) = all.get_mut(*n) else { continue };
                let conflict = e.diff.action == Action::Conflict;
                match id {
                    "check" if !conflict => e.on = !e.on,
                    "skip" => e.on = false,
                    "include" if !conflict => e.on = true,
                    "reverse" => {
                        if let Some(d) = e.diff.reversed() {
                            *e = Entry { diff: d, on: true };
                        }
                    }
                    "to-right" | "to-left" if conflict => {
                        if let Some(d) = e.diff.decided(if id == "to-right" { Action::CopyRight } else { Action::CopyLeft }) {
                            *e = Entry { diff: d, on: true };
                        }
                    }
                    _ => {}
                }
            }
        }
        // The lines stay where they are, also when the filter would hide them now.
        tell(News::Changed);
    }

    fn answered(self: Rc<Self>, text: &str, tell: &Tell) {
        self.save(text);
        tell(News::Changed);
    }

    fn begin(self: Rc<Self>, tell: Tell) {
        if self.at_once && self.plan.borrow().problem().is_none() {
            self.compare(tell);
        }
    }

    fn press(self: Rc<Self>, tell: Tell) {
        if self.busy() {
            self.forget();
            return tell(News::Changed);
        }
        if *self.state.borrow() != State::Compared {
            return self.compare(tell);
        }
        for w in work(&self.plan.borrow(), &self.chosen()) {
            match w.dest {
                Some(dest) => crate::jobs::add_with(w.op, w.items, dest, w.rules),
                None => crate::jobs::add(w.op, w.items, None, w.trash),
            };
        }
        tell(News::Started);
    }

    fn close(&self) {
        self.progress.borrow().cancel();
        self.turn.set(self.turn.get() + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(size: u64, mtime: i64) -> Meta {
        Meta { is_dir: false, size, mtime: Some(mtime) }
    }

    fn compared() -> Rc<Sync> {
        let s = Sync::new(Plan::new(&Location::Local("/a".into()), &Location::Local("/b".into())), "", ["x".to_string()].into(), false);
        let mut seen = Seen::default();
        seen.trees[0].all = [("new".to_string(), meta(5, 9)), ("both".into(), meta(1, 9)), ("now".into(), meta(7, 7))].into();
        seen.trees[1].all = [("gone".to_string(), meta(6, 9)), ("both".into(), meta(2, 9)), ("was".into(), meta(7, 7))].into();
        *s.seen.borrow_mut() = Some(seen);
        *s.state.borrow_mut() = State::Compared;
        s.list();
        Rc::new(s)
    }

    #[test]
    fn plans_are_saved() {
        crate::options::tests::in_a_file(|_| {
            let mut p = Plan::new(&Location::Local("/a b".into()), &Location::decode("sftp|h||/srv").unwrap());
            p.scope.masks = Masks::parse("*.log; /build");
            p.opts = Opts { mode: Mode::ToLeft, by: By::Content, delete: true, existing: true };
            assert_eq!(Plan::read(&p.write()), Some(p.clone()));
            assert_eq!(Plan::read(&BTreeMap::new()), None);
            p.left = p.right.clone();
            assert!(p.problem().is_some());
            p.left = p.right.join("in");
            assert!(p.problem().is_some());
        });
    }

    #[test]
    fn preview() {
        crate::options::tests::in_a_file(|_| {
            let s = compared();
            assert_eq!((s.count(), s.status().as_str()), (3, "3 to copy (13 B)"), "{}", s.status());
            s.set("delete", "true");
            assert_eq!(s.status().split(" (").next(), Some("2 to copy"));
            assert!(s.status().ends_with("1 to move, 1 to delete"), "{}", s.status());
            assert_eq!(s.line(3).cells[..2], ["was → now", "Move on the right"]);
            let tell: Tell = Rc::new(|_| ());
            // "gone" is turned round, so that it is copied to the left.
            assert_eq!(s.menu(&[1]), [("skip", "Leave Out"), ("reverse", "Reverse Direction")]);
            s.clone().act("reverse", &[1], &tell);
            s.clone().act("check", &[0], &tell);
            assert_eq!((s.line(0).check, s.line(0).mark, s.line(1).cells[1].as_str()), (Some(false), Mark::Dim, "Copy to the left"));
            let plan = s.plan.borrow().clone();
            let w = work(&plan, &s.chosen());
            let path = |l: &Location| l.path_string().replace(std::path::MAIN_SEPARATOR, "/");
            let short: Vec<_> = w.iter().map(|w| (w.op, path(&w.items[0].src), w.items[0].target_name.clone(), w.dest.as_ref().map(path))).collect();
            assert_eq!(
                short,
                [
                    (Op::Move, "/b/was".into(), "now".into(), Some("/b".into())),
                    (Op::Copy, "/a/new".into(), "new".to_string(), Some("/b".to_string())),
                    (Op::Copy, "/b/gone".into(), "gone".into(), Some("/a".into())),
                ]
            );
            s.set("show", "skipped");
            assert_eq!((s.count(), s.line(0).cells[0].as_str()), (1, "both"));
            // Both ways it is not known which one is right.
            s.set("mode", "both");
            assert!(s.status().ends_with("1 conflict"), "{}", s.status());
            s.set("show", "conflicts");
            assert_eq!((s.line(0).check, s.menu(&[0]).len()), (None, 2));
            s.clone().act("to-left", &[0], &tell);
            assert!(!s.status().contains("conflict"));
            // Other masks need another look.
            s.set("leave-out", "*.o");
            assert_eq!((s.count(), s.button().0.as_str()), (0, "Compare"));
        });
    }
}
