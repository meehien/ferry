//! File operations' decisions, before any dialog: what a copy or move into a
//! folder would do (refuse, nothing, go ahead, or ask about clashing names),
//! "Keep Both" names, and the drag-and-drop payload.

use std::collections::HashSet;
use std::path::Path;

use shellship_core::os;
use shellship_core::rules::{Replace, Rules, safe_name};

use crate::copying::{self, Form};
use crate::jobs::{self, Item, Op};
use crate::names::{self, Names};
use crate::vfs::{FileEntry, Location};

/// Items for `entries` of the folder `dir`.
pub fn items_in(dir: &Location, entries: &[FileEntry]) -> Vec<Item> {
    entries.iter().map(|e| Item { src: dir.join(&e.name), is_dir: e.is_dir, size: e.size, target_name: e.name.clone() }).collect()
}

/// Is `inner` the same as or inside `outer` (same machine)?
pub fn inside(inner: &Location, outer: &Location) -> bool {
    let of = |l: &Location| if names::folds(l) { shellship_core::transfer::fold(&l.path_string()) } else { l.path_string() };
    // The parts of a server's path are the same as here.
    inner.server() == outer.server() && Path::new(&of(inner)).starts_with(of(outer))
}

/// What copying or moving items into a folder comes to.
enum Plan {
    /// Not possible; the message says why.
    Refuse(String),
    /// Nothing to do (moving items into the folder they are in).
    Nothing,
    /// Queue these as they are.
    Go(Op, Vec<Item>),
    /// Some names exist there: ask Skip, Keep Both or Replace, then [`resolve`].
    Ask { op: Op, items: Vec<Item>, clashes: Vec<String> },
}

/// Plan copying (or moving) `items` into `dest`, whose names are `taken`.
/// Duplicating in place always keeps both.
fn plan_transfer(mut items: Vec<Item>, dest: &Location, taken: &Names, is_move: bool) -> Plan {
    if dest.server().is_some_and(|_| matches!(dest, Location::Remote { path, .. } if path.is_empty())) {
        return Plan::Refuse("Wait until the server's folder has opened".into());
    }
    if let Some(i) = items.iter().find(|i| i.is_dir && inside(dest, &i.src)) {
        return Plan::Refuse(format!("Can't copy “{}” into itself", i.target_name));
    }
    items.retain(|i| i.src.parent().as_ref() != Some(dest) || !is_move);
    if items.is_empty() {
        return Plan::Nothing;
    }
    // Two from different folders, or with names that are one there.
    let mut own = taken.none();
    for i in &mut items {
        i.target_name = own.free(&i.target_name);
        own.add(&i.target_name);
    }
    let same_folder = items.iter().all(|i| i.src.parent().as_ref() == Some(dest));
    let clashes: Vec<String> = items.iter().filter(|i| taken.has(&i.target_name)).map(|i| i.target_name.clone()).collect();
    let op = if is_move { Op::Move } else { Op::Copy };
    if clashes.is_empty() {
        return Plan::Go(op, items);
    }
    if same_folder {
        keep_both(&mut items, taken);
        return Plan::Go(op, items);
    }
    Plan::Ask { op, items, clashes }
}

/// The user's answer to clashing names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolve {
    Skip,
    KeepBoth,
    Replace,
    /// Only files that are older than the new ones.
    Older,
    /// Only files with another size or time.
    Different,
}

impl Resolve {
    /// None: ask.
    pub(crate) fn parse(id: &str) -> Option<Resolve> {
        match id {
            "replace" => Some(Resolve::Replace),
            "older" => Some(Resolve::Older),
            "different" => Some(Resolve::Different),
            "skip" => Some(Resolve::Skip),
            "keep" => Some(Resolve::KeepBoth),
            _ => None,
        }
    }
}

/// Apply the answer: the items to queue (possibly none).
fn resolve(mut items: Vec<Item>, taken: &Names, how: Resolve) -> Vec<Item> {
    match how {
        Resolve::Skip => items.retain(|i| !taken.has(&i.target_name)),
        Resolve::KeepBoth => keep_both(&mut items, taken),
        Resolve::Replace | Resolve::Older | Resolve::Different => {}
    }
    items
}

/// What became of a copy or move.
pub enum Start {
    /// Not possible; the message says why.
    Refuse(String),
    Nothing,
    Queued,
    /// The names of some items are taken.
    Ask(Question),
}

/// Which names are taken, and what waits for the answer.
pub struct Question {
    pub heading: String,
    pub text: String,
    op: Op,
    items: Vec<Item>,
    dest: Location,
    taken: Names,
    rules: Rules,
}

impl Question {
    /// "Replace Older" is possible. A move would delete the files that it leaves out.
    pub fn older(&self) -> bool {
        self.op == Op::Copy
    }

    pub fn answer(mut self, how: Resolve) {
        self.rules.replace = match how {
            Resolve::Older => Replace::Older,
            Resolve::Different => Replace::Different,
            _ => Replace::All,
        };
        let items = resolve(self.items, &self.taken, how);
        if !items.is_empty() {
            jobs::add_with(self.op, items, self.dest, self.rules);
        }
    }
}

/// Copy or move `items` into `dest`, whose names are `taken`. `form`: with
/// the options of this copy, instead of those of the settings.
pub fn transfer(mut items: Vec<Item>, dest: &Location, taken: HashSet<String>, is_move: bool, form: Option<&Form>) -> Start {
    if items.is_empty() {
        return Start::Nothing;
    }
    let mut rules = form.map_or_else(|| copying::normal(items[0].src.server(), dest), Form::rules);
    if is_move {
        rules = copying::everything(rules);
    }
    items.retain(|i| !rules.leaves_out(Path::new(&i.target_name), i.is_dir));
    if items.is_empty() {
        return Start::Refuse(format!("The {} leave out everything that is selected", if form.is_some() { "options" } else { "transfer settings" }));
    }
    if rules.safe_names || cfg!(windows) && dest.server().is_none() && items[0].src.server().is_some() {
        for i in &mut items {
            i.target_name = safe_name(&i.target_name);
        }
    }
    let taken = Names::for_new(dest, taken, items.iter().map(|i| i.target_name.as_str()));
    let (op, items, clashes) = match plan_transfer(items, dest, &taken, is_move) {
        Plan::Refuse(why) => return Start::Refuse(why),
        Plan::Nothing => return Start::Nothing,
        Plan::Go(op, items) => {
            jobs::add_with(op, items, dest.clone(), rules);
            return Start::Queued;
        }
        Plan::Ask { op, items, clashes } => (op, items, clashes),
    };
    let heading = match clashes.as_slice() {
        [one] => format!("“{one}” Already Exists"),
        many => format!("{} Items Already Exist", many.len()),
    };
    let mut names = clashes.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    if clashes.len() > 6 {
        names.push_str(&format!(" and {} more", clashes.len() - 6));
    }
    let mut text = format!("In “{}”: {names}.\n\nReplace overwrites files and merges folders.", dest.name());
    if op == Op::Copy {
        text.push_str(" Replace Older does this only for files that are older than the new ones.");
    }
    let q = Question { heading, text, op, items, dest: dest.clone(), taken, rules };
    let answer = form.map_or_else(|| Resolve::parse(&crate::settings::peek(|s| s.taken_names.clone())), Form::existing);
    match answer.filter(|a| *a != Resolve::Older || q.older()) {
        Some(how) => {
            q.answer(how);
            Start::Queued
        }
        None => Start::Ask(q),
    }
}

/// Copy `items` within their own folder `dir`, under free names.
pub fn duplicate(items: Vec<Item>, dir: &Location, taken: HashSet<String>) -> Start {
    if items.is_empty() {
        return Start::Refuse("Select files or folders to duplicate first".into());
    }
    let rules = copying::everything(copying::normal(dir.server(), dir));
    match plan_transfer(items, dir, &Names::of(dir, taken), false) {
        Plan::Go(op, items) => {
            jobs::add_with(op, items, dir.clone(), rules);
            Start::Queued
        }
        Plan::Refuse(why) => Start::Refuse(why),
        Plan::Nothing | Plan::Ask { .. } => Start::Nothing,
    }
}

/// Rename clashing items "name 2.ext", "name 3.ext"…
fn keep_both(items: &mut [Item], taken: &Names) {
    let mut used = taken.clone();
    for i in items.iter_mut() {
        i.target_name = used.free(&i.target_name);
        used.add(&i.target_name);
    }
}

/// ShellShip's own drag payload: one line per item, "D|size|location" or "F|size|location".
pub fn encode_drag(items: &[Item]) -> String {
    let mut s = String::from("shellship-items\n");
    for i in items {
        s.push_str(&format!("{}|{}|{}\n", if i.is_dir { 'D' } else { 'F' }, i.size, i.src.encode()));
    }
    s
}

pub fn decode_drag(s: &str) -> Option<Vec<Item>> {
    let mut lines = s.lines();
    if lines.next()? != "shellship-items" {
        return None;
    }
    lines
        .map(|l| {
            let (kind, rest) = l.split_once('|')?;
            let (size, loc) = rest.split_once('|')?;
            let src = Location::decode(loc)?;
            Some(Item { target_name: src.name(), is_dir: kind == "D", size: size.parse().ok()?, src })
        })
        .collect()
}

/// Items for local files dropped from another application.
pub fn items_from_files(files: &[std::path::PathBuf]) -> Vec<Item> {
    files
        .iter()
        .filter_map(|p| {
            let m = std::fs::metadata(p).ok()?;
            let src = Location::Local(p.clone());
            Some(Item { target_name: src.name(), is_dir: m.is_dir(), size: m.len(), src })
        })
        .collect()
}

/// What is wrong with `text` as a new name in the folder `dir`, whose names are
/// `taken`; None if it is fine. Renaming: `initial` is the old name (keeping
/// it is not "taken", but there is nothing to do).
pub fn name_problem(dir: &Location, text: &str, initial: &str, rename: bool, taken: &HashSet<String>) -> Option<&'static str> {
    names::problem(dir, text).or_else(|| {
        let folds = names::folds(dir);
        let same = |a: &str| a == text || folds && shellship_core::transfer::fold(a) == shellship_core::transfer::fold(text);
        let free = rename && same(initial) || !taken.contains(text) && !(folds && taken.iter().any(|t| same(t)));
        (!free).then_some("That name is already taken.")
    })
}

/// "New Folder", or "New Folder 2"… when taken.
pub fn new_folder_name(dir: &Location, taken: &HashSet<String>) -> String {
    Names::of(dir, taken.clone()).free("New Folder")
}

/// The same for a new file.
pub fn new_file_name(dir: &Location, taken: &HashSet<String>) -> String {
    Names::of(dir, taken.clone()).free("New File")
}

/// Create the folder `loc`.
pub async fn make_folder(loc: &Location) -> Result<(), String> {
    match loc {
        Location::Local(p) => std::fs::create_dir(p).map_err(|e| e.to_string()),
        Location::Remote { server, path } => {
            let c = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move { c.session.mkdir(&path).await }).await.map_err(|e| format!("{e:#}"))
        }
    }
}

/// Create the empty file `loc`, which must not exist.
pub async fn make_file(loc: &Location) -> Result<(), String> {
    match loc {
        Location::Local(p) => std::fs::File::create_new(p).map(|_| ()).map_err(|e| e.to_string()),
        Location::Remote { server, path } => {
            let c = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move { shellship_core::ops::make_file(&c.session, &path).await }).await.map_err(|e| format!("{e:#}"))
        }
    }
}

/// Make `loc` a symbolic link to `target`. `exists`: it is one, and gets a new target.
pub async fn make_link(loc: &Location, target: &str, exists: bool) -> Result<(), String> {
    let target = target.to_string();
    match loc {
        Location::Local(p) if !exists => os::make_link(Path::new(&target), p).map_err(|e| e.to_string()),
        Location::Local(p) => {
            let temp = p.with_file_name(format!(".shellship-link-{:016x}", shellship_core::random()));
            os::make_link(Path::new(&target), &temp).and_then(|()| std::fs::rename(&temp, p)).map_err(|e| {
                let _ = std::fs::remove_file(&temp);
                e.to_string()
            })
        }
        Location::Remote { server, path } => {
            let c = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move { shellship_core::ops::make_link(&c.session, &target, &path, exists).await }).await.map_err(|e| format!("{e:#}"))
        }
    }
}

/// Where the link `loc` leads, as it is written in it.
pub async fn link_target(loc: &Location) -> Result<String, String> {
    match loc {
        Location::Local(p) => std::fs::read_link(p).map(|t| t.to_string_lossy().into_owned()).map_err(|e| e.to_string()),
        Location::Remote { server, path } => {
            let c = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move { c.session.readlink(&path).await }).await.map_err(|e| format!("{e:#}"))
        }
    }
}

/// The folder and name of what the link `loc` leads to.
pub async fn original(loc: &Location) -> Result<(Location, String), String> {
    let target = link_target(loc).await?;
    let failed = |e: String| format!("“{}” leads to “{target}”: {e}", loc.name());
    let place = match loc.parent() {
        Some(dir) if !loc.is_full(&target) => dir.within(&target),
        _ => loc.at(&target),
    };
    let plain = !["", ".", ".."].contains(&loc.last_part(&target));
    // The folder with its links and dots followed, but not the target: it can be a link itself.
    let place = match &place {
        Location::Local(p) => {
            p.symlink_metadata().map_err(|e| failed(e.to_string()))?;
            let real = match (p.parent(), p.file_name()) {
                (Some(dir), Some(name)) if plain => os::real_path(dir).map(|d| d.join(name)),
                _ => os::real_path(p),
            };
            Location::Local(real.map_err(|e| failed(e.to_string()))?)
        }
        Location::Remote { server, path } => {
            let c = crate::conn::get(server).await?;
            let path = path.trim_end_matches('/').to_string();
            let found = crate::rt::run(async move {
                c.session.lstat(&path).await?;
                match path.rsplit_once('/') {
                    Some((dir, name)) if plain => c.session.realpath(if dir.is_empty() { "/" } else { dir }).await.map(|d| format!("{}/{name}", d.trim_end_matches('/'))),
                    _ => c.session.realpath(&path).await,
                }
            });
            place.at(&found.await.map_err(|e: anyhow::Error| failed(format!("{e:#}")))?)
        }
    };
    let name = place.name();
    Ok((place.parent().ok_or_else(|| format!("“{}” leads to the top folder", loc.name()))?, name))
}

/// Create the folder `name` in `dir`, and move `items` of `dir` into it.
pub async fn make_folder_with(dir: &Location, name: &str, items: Vec<Item>) -> Result<(), String> {
    let folder = dir.join(name);
    make_folder(&folder).await?;
    jobs::add(Op::Move, items, Some(folder), false);
    Ok(())
}

/// Rename `old` to `new` in the folder `dir`.
pub async fn rename(dir: &Location, old: &str, new: &str) -> Result<(), String> {
    match (dir.join(old), dir.join(new)) {
        (Location::Local(a), Location::Local(b)) => std::fs::rename(a, b).map_err(|e| e.to_string()),
        (Location::Remote { server, path: a }, Location::Remote { path: b, .. }) => {
            let c = crate::conn::get(&server).await?;
            crate::rt::run(async move { c.session.rename(&a, &b).await }).await.map_err(|e| format!("{e:#}"))
        }
        _ => unreachable!("same folder"),
    }
}

/// What the system calls it.
pub const TRASH: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
pub const MOVE_TO_TRASH: &str = if cfg!(windows) { "Move to Recycle Bin" } else { "Move to Trash" };

/// Deleting: whether local items go to the trash, and the question to ask
/// first (heading, body, button), or None when no question is wanted
/// (trash, with confirmation switched off in Settings).
pub fn delete_plan(names: &[String], dir: &Location, permanent: bool) -> (bool, Option<(String, String, &'static str)>) {
    let remote = dir.server().is_some();
    let trash = !remote && !permanent;
    if trash && !crate::settings::get().confirm_delete {
        return (true, None);
    }
    let what = match names {
        [one] => format!("“{one}”"),
        many => format!("{} items", many.len()),
    };
    let q = if trash {
        (format!("Move {what} to the {TRASH}?"), String::new(), MOVE_TO_TRASH)
    } else if remote {
        (format!("Delete {what}?"), format!("This deletes it on {} permanently. Folders are deleted with everything in them.", dir.server().map(|s| s.label()).unwrap_or_default()), "Delete")
    } else {
        (format!("Delete {what} permanently?"), String::new(), "Delete")
    };
    (trash, Some(q))
}

/// The total size of `items` (location, is folder, size of a file): folders
/// are counted (locally, or with `du` on servers). None when a server cannot say.
pub async fn total_size(items: Vec<(Location, bool, u64)>) -> Option<u64> {
    let mut total: u64 = items.iter().filter(|(_, d, _)| !d).map(|(_, _, s)| s).sum();
    let dirs: Vec<Location> = items.into_iter().filter(|(_, d, _)| *d).map(|(l, _, _)| l).collect();
    let local: Vec<std::path::PathBuf> = dirs.iter().filter_map(|d| match d { Location::Local(p) => Some(p.clone()), _ => None }).collect();
    if !local.is_empty() {
        total += crate::rt::blocking(move || shellship_core::ops::local_size(&local.iter().map(|p| p.as_path()).collect::<Vec<_>>())).await;
    }
    for d in &dirs {
        if let Location::Remote { server, path } = d {
            let c = crate::conn::get(server).await.ok()?;
            let p = vec![path.clone()];
            total += crate::rt::run(async move { shellship_core::ops::remote_size(&c.master, &p).await }).await?;
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::Server;

    #[test]
    fn plans() {
        let dest = Location::Local("/d".into());
        let item = |p: &str, dir: bool| Item { src: Location::Local(p.into()), is_dir: dir, size: 1, target_name: p.rsplit('/').next().unwrap().into() };
        let taken = Names::of(&dest, ["a".to_string()].into());
        assert!(matches!(plan_transfer(vec![item("/s/b", false)], &dest, &taken, false), Plan::Go(Op::Copy, _)));
        assert!(matches!(plan_transfer(vec![item("/d/a", false)], &dest, &taken, true), Plan::Nothing));
        assert!(matches!(plan_transfer(vec![item("/", true)], &dest, &taken, false), Plan::Refuse(_)));
        let Plan::Go(_, dup) = plan_transfer(vec![item("/d/a", false)], &dest, &taken, false) else { panic!() };
        assert_eq!(dup[0].target_name, "a 2");
        let Plan::Ask { items, clashes, .. } = plan_transfer(vec![item("/s/a", false), item("/s/c", false)], &dest, &taken, true) else { panic!() };
        assert_eq!(clashes, ["a"]);
        assert_eq!(resolve(items.clone(), &taken, Resolve::Skip).len(), 1);
        assert_eq!(resolve(items, &taken, Resolve::KeepBoth)[0].target_name, "a 2");
    }

    #[test]
    fn what_a_copy_leaves_out() {
        crate::options::tests::in_a_file(|_| {
            let item = |n: &str| Item { src: Location::Local(format!("/s/{n}").into()), is_dir: false, size: 1, target_name: n.into() };
            let dest = Location::Local("/nowhere/d".into());
            crate::options::set("leave-out", "*.log").unwrap();
            let start = |n: &[&str], taken: &[&str], is_move| transfer(n.iter().map(|n| item(n)).collect(), &dest, taken.iter().map(|n| n.to_string()).collect(), is_move, None);
            assert!(matches!(start(&["a.log"], &[], false), Start::Refuse(_)));
            let Start::Ask(q) = start(&["a.log", "b"], &["a.log", "b"], false) else { panic!() };
            assert!(q.heading == "“b” Already Exists" && q.older() && q.items.len() == 1);
            // A move takes everything.
            let Start::Ask(q) = start(&["a.log", "b"], &["a.log", "b"], true) else { panic!() };
            assert!(q.items.len() == 2 && !q.older() && q.rules.masks.is_empty());
            // The settings can answer; "older" is no answer for a move.
            crate::options::set("taken-names", "older").unwrap();
            assert!(matches!(start(&["b"], &["b"], true), Start::Ask(_)));
        });
    }

    #[test]
    fn drag_round_trip() {
        let items = vec![
            Item { src: Location::Local("/tmp/a b".into()), is_dir: false, size: 12, target_name: "a b".into() },
            Item { src: Location::Remote { server: Server::new("h"), path: "/srv/x".into() }, is_dir: true, size: 0, target_name: "x".into() },
        ];
        let back = decode_drag(&encode_drag(&items)).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].src, items[0].src);
        assert!(back[1].is_dir);
        assert_eq!(back[1].target_name, "x");
        assert!(decode_drag("something else").is_none());
    }

    #[test]
    fn nesting() {
        let a = Location::Local("/home/u/a".into());
        assert!(inside(&Location::Local("/home/u/a/b".into()), &a));
        assert!(inside(&a, &a));
        assert!(!inside(&Location::Local("/home/u/ab".into()), &a));
        let r = Location::Remote { server: Server::new("h"), path: "/home/u/a/b".into() };
        assert!(!inside(&r, &a));
    }
}
