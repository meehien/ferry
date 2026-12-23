//! Saved syncs that go on: a folder of this computer is watched, and what
//! changes in it is done in the other folder as well. The system tells of the
//! changes, so nothing happens while there are none.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use shellship_core::sync::{Action, Meta, of_local};
use shellship_core::transfer::{Progress, is_not_found};
use shellship_core::watch::{self, Change};
use tokio::sync::mpsc::UnboundedSender;

use crate::jobs::{self, Item, Op};
use crate::saved;
use crate::sync::{self, Plan};
use crate::vfs::Location;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Working,
    /// With what is left alone, if something is.
    InSync(String),
    Problem(String),
}

/// What wakes a sync up.
enum Heard {
    Of(Change),
    /// The user or a new connection.
    Again,
    /// Some time has passed since it went wrong.
    Later,
}

struct Keeper {
    name: String,
    plan: Plan,
    state: RefCell<State>,
    ended: Cell<bool>,
    tell: UnboundedSender<Heard>,
    /// Nobody is there to help: it is told each state, and tries again by itself.
    alone: Option<Box<dyn Fn(&State)>>,
}

/// Pauses before another try: they double from the first one to the last one.
const PAUSES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(300)];

thread_local! {
    static KEEPERS: RefCell<Vec<Rc<Keeper>>> = const { RefCell::new(Vec::new()) };
    static CONNECTIONS: Cell<bool> = const { Cell::new(false) };
}

fn keepers() -> Vec<Rc<Keeper>> {
    KEEPERS.with(|k| k.borrow().clone())
}

fn find(name: &str) -> Option<Rc<Keeper>> {
    keepers().into_iter().find(|k| k.name == name)
}

/// Why this one cannot go on by itself.
pub fn problem(plan: &Plan) -> Option<&'static str> {
    match plan.ends() {
        None => Some("Only for one direction"),
        Some((Location::Remote { .. }, _)) => Some("Only changes on this computer can be noticed"),
        Some(_) => plan.problem(),
    }
}

/// Keep the saved sync `name` going from now on, also after the next start.
pub fn keep(name: &str, on: bool) {
    saved::change(name, |v| {
        if on {
            v.insert("keep".into(), "true".into());
        } else {
            v.remove("keep");
        }
    });
    if on { start_all() } else { forget(name) }
}

/// It ends, until the next [`start_all`].
pub fn forget(name: &str) {
    if let Some(k) = find(name) {
        k.ended.set(true);
        let _ = k.tell.send(Heard::Again);
        KEEPERS.with(|all| all.borrow_mut().retain(|o| !Rc::ptr_eq(o, &k)));
        jobs::announce();
    }
}

/// Those that are to be kept, and do not run yet. (Also at startup.)
pub fn start_all() {
    for v in saved::all() {
        let Some(name) = v.get("name").filter(|_| v.get("keep").is_some_and(|k| k == "true")) else { continue };
        if let Some(plan) = Plan::read(&v).filter(|p| find(name).is_none() && problem(p).is_none()) {
            start(name, plan, None);
        }
    }
}

/// Keep this one going, which is not saved, until the program ends. Without a
/// connection it tries again from time to time. ([`problem`] is None.)
pub fn alone(name: &str, plan: Plan, each: impl Fn(&State) + 'static) {
    start(name, plan, Some(Box::new(each)));
}

/// Compare all of it now.
pub fn again(name: &str) {
    if let Some(k) = find(name) {
        let _ = k.tell.send(Heard::Again);
    }
}

/// None: it is not kept in sync. True: something is wrong.
pub fn state(name: &str) -> Option<(String, bool)> {
    find(name).map(|k| match &*k.state.borrow() {
        State::Working => ("Working…".into(), false),
        State::InSync(but) if but.is_empty() => ("Kept in sync".into(), false),
        State::InSync(but) => (format!("Kept in sync, {but}"), false),
        State::Problem(e) => (format!("Not in sync: {e}"), true),
    })
}

/// For the main window; empty when no folder is kept in sync. True: something is wrong.
pub fn summary() -> (String, bool) {
    let all = keepers();
    if let Some(k) = all.iter().find(|k| matches!(*k.state.borrow(), State::Problem(_))) {
        return (format!("“{}” is not in sync", k.name), true);
    }
    match all.as_slice() {
        [] => (String::new(), false),
        [one] => (format!("“{}” is kept in sync", one.name), false),
        many => (format!("{} folders are kept in sync", many.len()), false),
    }
}

fn start(name: &str, plan: Plan, alone: Option<Box<dyn Fn(&State)>>) {
    let (tell, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let k = Rc::new(Keeper { name: name.into(), plan, state: RefCell::new(State::Working), ended: Cell::new(false), tell: tell.clone(), alone });
    KEEPERS.with(|all| all.borrow_mut().push(k.clone()));
    if !CONNECTIONS.replace(true) {
        crate::conn::watch(|server, status| {
            if status == crate::conn::Status::Online {
                for k in keepers().iter().filter(|k| matches!(*k.state.borrow(), State::Problem(_)) && k.plan.ends().is_some_and(|e| e.1.server() == Some(server))) {
                    let _ = k.tell.send(Heard::Again);
                }
            }
            true
        });
    }
    crate::exec::spawn_local(async move {
        let Some((Location::Local(root), _)) = k.plan.ends().map(|(a, b)| (a.clone(), b.clone())) else { return };
        let mut watch = None;
        let mut todo = vec![Change::Lost];
        let mut pause = PAUSES[0];
        while !k.ended.get() {
            k.set(State::Working);
            let mut lost = todo.contains(&Change::Lost);
            let result = async {
                if watch.is_none() {
                    lost = true;
                    let (root, tell) = (root.clone(), tell.clone());
                    let each = move |c| {
                        let _ = tell.send(Heard::Of(c));
                    };
                    watch = Some(crate::rt::blocking(move || watch::folder(&root, each)).await.map_err(|e| format!("{e:#}"))?);
                }
                if lost || k.plan.opts.existing { k.all().await.map(|but| (but, false)) } else { k.some(&root, &todo).await }
            }
            .await;
            if k.ended.get() {
                break;
            }
            todo.clear();
            match result {
                Ok((_, true)) => {
                    todo.push(Change::Lost);
                    continue;
                }
                Ok((but, false)) => {
                    pause = PAUSES[0];
                    k.set(State::InSync(but));
                }
                // One file can be gone again by now, so all is looked at once.
                Err(_) if !lost => {
                    todo.push(Change::Lost);
                    continue;
                }
                Err(e) => {
                    crate::log::transfer(true, format!("“{}” is not in sync: {e}", k.name));
                    k.set(State::Problem(e));
                    todo.push(Change::Lost);
                    // The folder can be another one when it is there again.
                    if !root.is_dir() {
                        watch = None;
                    }
                    if k.alone.is_some() {
                        let tell = tell.clone();
                        crate::exec::after(pause, move || _ = tell.send(Heard::Later));
                        pause = (pause * 2).min(PAUSES[1]);
                    }
                }
            }
            let mut next = heard.recv().await;
            while let Some(h) = next {
                match h {
                    Heard::Of(c) => todo.push(c),
                    Heard::Again => todo.push(Change::Lost),
                    // It can be in order again since then.
                    Heard::Later if todo.is_empty() => {
                        next = heard.recv().await;
                        continue;
                    }
                    Heard::Later => {}
                }
                next = heard.try_recv().ok();
            }
        }
    });
}

impl Keeper {
    fn set(&self, s: State) {
        if let Some(tell) = &self.alone {
            tell(&s);
        }
        *self.state.borrow_mut() = s;
        jobs::announce();
    }

    /// Do these, one kind after the other.
    async fn run(&self, all: Vec<sync::Work>) -> Result<(), String> {
        for w in all {
            if self.ended.get() {
                break;
            }
            if let Some(e) = jobs::quietly(w.op, w.items, w.dest, w.trash, w.rules).await.why {
                return Err(e);
            }
        }
        Ok(())
    }

    /// Compare both folders. The result says what is left alone.
    async fn all(&self) -> Result<String, String> {
        let seen = sync::look(&self.plan, &Arc::new(Progress::default()), |_| ()).await?;
        if seen.deletes_all(&self.plan.opts) {
            return Err(sync::EMPTY.into());
        }
        let mut diffs = seen.compare(&self.plan.opts);
        let before = diffs.len();
        diffs.retain(|d| d.action != Action::Conflict);
        self.run(sync::work(&self.plan, &diffs)).await?;
        Ok(match before - diffs.len() {
            0 => String::new(),
            1 => "but one name is a file on one side and a folder on the other".into(),
            n => format!("but {n} names are a file on one side and a folder on the other"),
        })
    }

    /// Only what changed. True: all has to be compared to be sure.
    async fn some(&self, root: &Path, changes: &[Change]) -> Result<(String, bool), String> {
        let Some((from, to)) = self.plan.ends() else { return Ok(Default::default()) };
        let (scope, delete) = (&self.plan.scope, self.plan.opts.delete);
        let mut paths: BTreeSet<String> = changes.iter().filter_map(|c| if let Change::At(p) = c { Some(p.clone()) } else { None }).collect();
        let mut again = false;
        let there = |rel: &str| look_at(to.join(rel));

        // A new name is less work than another copy.
        for (old, new) in changes.iter().filter_map(|c| if let Change::Renamed(a, b) = c { Some((a, b)) } else { None }) {
            let Some(now) = here(root, new).await? else { continue };
            if !delete || scope.leaves_out(old, now.is_dir) || scope.leaves_out(new, now.is_dir) {
                continue;
            }
            let Some(was) = there(old).await?.filter(|m| m.is_dir == now.is_dir) else { continue };
            if there(new).await?.is_some() || here(root, old).await?.is_some() {
                continue;
            }
            let item = Item { src: to.join(old), is_dir: now.is_dir, size: now.size, target_name: new.clone() };
            if let Some(e) = jobs::quietly(Op::Move, vec![item], Some(to.clone()), false, Default::default()).await.why {
                return Err(e);
            }
            paths.remove(old);
            let inside = format!("{old}/");
            again |= now.is_dir && paths.iter().any(|p| p.starts_with(&inside));
            if now.is_dir || was.size == now.size && was.mtime == now.mtime {
                paths.remove(new);
            }
        }

        let (mut copy, mut gone) = (Vec::new(), Vec::new());
        for rel in &paths {
            // It is in a folder that goes as a whole.
            if copy.iter().any(|i: &Item| i.is_dir && rel.starts_with(&format!("{}/", i.target_name))) {
                continue;
            }
            match here(root, rel).await? {
                Some(m) if !scope.leaves_out(rel, m.is_dir) => {
                    // What came into a new folder before it was watched is found by comparing.
                    again |= m.is_dir;
                    copy.push(Item { src: from.join(rel), is_dir: m.is_dir, size: m.size, target_name: rel.clone() });
                }
                None if delete && !is_other(root, rel) && !scope.leaves_out(rel, false) => match there(rel).await? {
                    None => {}
                    // Something in it can be left out, and stays.
                    Some(m) if m.is_dir => again = true,
                    Some(m) => gone.push(Item { src: to.join(rel), is_dir: false, size: m.size, target_name: rel.clone() }),
                },
                _ => {}
            }
        }
        let rules = self.plan.rules(from, to);
        let mut all = Vec::new();
        if !copy.is_empty() {
            all.push(sync::Work { op: Op::Copy, items: copy, dest: Some(to.clone()), trash: false, rules });
        }
        if !gone.is_empty() {
            all.push(sync::Work { op: Op::Delete, items: gone, dest: None, trash: to.server().is_none(), rules: Default::default() });
        }
        self.run(all).await?;
        // The last comparison said what is left alone.
        Ok((String::new(), again))
    }
}

/// A file or folder of this computer. Links and devices are none.
async fn here(root: &Path, rel: &str) -> Result<Option<Meta>, String> {
    let path: PathBuf = root.join(rel);
    match crate::rt::blocking(move || path.symlink_metadata().map_err(|e| (e.kind(), format!("{}: {e}", path.display())))).await {
        Ok(m) => Ok((m.is_dir() || m.is_file()).then(|| of_local(&m))),
        Err((std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory, _)) => Ok(None),
        Err((_, e)) => Err(e),
    }
}

/// There is something with this name that is not copied.
fn is_other(root: &Path, rel: &str) -> bool {
    root.join(rel).symlink_metadata().is_ok()
}

/// In the other folder.
async fn look_at(loc: Location) -> Result<Option<Meta>, String> {
    match loc {
        Location::Local(p) => here(&p, "").await,
        Location::Remote { server, path } => {
            let conn = crate::conn::get(&server).await?;
            match crate::rt::run(async move { conn.session.lstat(&path).await }).await {
                Ok(a) => Ok(Some(Meta { is_dir: a.is_dir(), size: a.size.unwrap_or(0), mtime: a.mtime.map(i64::from) })),
                Err(e) if is_not_found(&e) => Ok(None),
                Err(e) => Err(format!("{e:#}")),
            }
        }
    }
}
