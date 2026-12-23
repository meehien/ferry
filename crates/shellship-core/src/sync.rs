//! Compare two folders with everything in them, and say what makes them agree.
//!
//! Links, and what the rules leave out, are never copied or deleted: a folder
//! that has some of them is not deleted as a whole.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::rules::Masks;
use crate::sftp::Session;
use crate::transfer::Progress;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meta {
    pub is_dir: bool,
    pub size: u64,
    pub mtime: Option<i64>,
}

/// A folder's content. Paths are relative, as "a/b.txt".
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub all: BTreeMap<String, Meta>,
    /// Left out: links, hidden files, what the masks say.
    pub out: BTreeSet<String>,
}

/// What is looked at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub masks: Masks,
    pub hidden: bool,
    pub subfolders: bool,
    /// Only these names of the folder, and what is in them.
    pub only: Option<BTreeSet<String>>,
}

impl Scope {
    fn leaves_out_one(&self, rel: &str, folder: bool) -> bool {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        !self.hidden && name.starts_with('.') || folder && !self.subfolders || name.ends_with(crate::place::SUFFIX) || self.masks.matches(rel, folder)
    }

    /// Is this path left out, or a folder that it is in?
    pub fn leaves_out(&self, rel: &str, folder: bool) -> bool {
        let top = rel.split('/').next().unwrap_or(rel);
        self.only.as_ref().is_some_and(|o| !o.contains(top)) || self.leaves_out_one(rel, folder) || above(rel).any(|a| self.leaves_out_one(a, true))
    }
}

/// The folders that a path is in, the nearest one first.
fn above(rel: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(rel.rsplit_once('/').map(|p| p.0), |r| r.rsplit_once('/').map(|p| p.0))
}

/// What of a folder is in it.
fn below<'a, T>(all: &'a BTreeMap<String, T>, folder: &str) -> impl Iterator<Item = (&'a str, &'a T)> {
    let start = format!("{folder}/");
    all.range(start.clone()..).take_while(move |(k, _)| k.starts_with(&start)).map(|(k, v)| (k.as_str(), v))
}

impl Tree {
    /// True: a folder to look into.
    fn add(&mut self, scope: &Scope, rel: String, link: bool, m: Meta) -> bool {
        if !rel.contains('/') && scope.only.as_ref().is_some_and(|o| !o.contains(&rel)) {
            return false;
        }
        if link || scope.leaves_out_one(&rel, m.is_dir) {
            self.out.insert(rel);
            return false;
        }
        self.all.insert(rel, m);
        m.is_dir
    }

    fn has_left_out(&self, folder: &str) -> bool {
        let start = format!("{folder}/");
        self.out.range(start.clone()..).next().is_some_and(|o| o.starts_with(&start))
    }

    /// Of a file, or of all files in a folder.
    pub fn size(&self, rel: &str) -> u64 {
        self.all.get(rel).map_or(0, |m| m.size) + below(&self.all, rel).map(|(_, m)| m.size).sum::<u64>()
    }

    /// It blocks.
    pub fn local(root: &Path, scope: &Scope) -> Result<Tree> {
        let mut tree = Tree::default();
        let mut dirs = vec![String::new()];
        while let Some(rel) = dirs.pop() {
            let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
            // Files that were not listed would look like deleted ones: an error ends it all.
            for e in std::fs::read_dir(&dir).with_context(|| dir.display().to_string())? {
                let e = e.with_context(|| dir.display().to_string())?;
                let child = join(&rel, &e.file_name().to_string_lossy());
                let m = match e.path().symlink_metadata() {
                    Ok(m) => m,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e).context(child),
                };
                // Pipes and devices are no files to copy.
                let other = !m.is_dir() && !m.is_file();
                if tree.add(scope, child.clone(), other, of_local(&m)) {
                    dirs.push(child);
                }
            }
        }
        Ok(tree)
    }

    pub async fn remote(session: &Session, root: &str, scope: &Scope) -> Result<Tree> {
        let mut tree = Tree::default();
        let mut tasks = tokio::task::JoinSet::new();
        let mut queue = vec![String::new()];
        loop {
            // Up to 16 listings in flight.
            while tasks.len() < 16 {
                let Some(rel) = queue.pop() else { break };
                let path = if rel.is_empty() { root.to_string() } else { format!("{}/{rel}", root.trim_end_matches('/')) };
                let s = session.clone();
                tasks.spawn(async move { (rel, s.read_dir(&path).await.with_context(|| path.clone())) });
            }
            let Some(done) = tasks.join_next().await else { return Ok(tree) };
            let (rel, entries) = done?;
            let mut entries = entries?;
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            let mut used = std::collections::HashSet::new();
            for e in entries {
                let child = join(&rel, &e.name);
                // This computer has no such name, or takes it for another one's.
                if cfg!(windows) && !crate::rules::can_be_here(&e.name) || cfg!(any(windows, target_os = "macos")) && !used.insert(crate::transfer::fold(&e.name)) {
                    tree.out.insert(child);
                    continue;
                }
                let is_dir = e.attrs.is_dir();
                // Some servers do not say what it is.
                let other = !is_dir && e.attrs.permissions.is_some_and(|p| !matches!(p & 0o170000, 0 | 0o100000));
                let m = Meta { is_dir, size: if is_dir { 0 } else { e.attrs.size.unwrap_or(0) }, mtime: e.attrs.mtime.map(i64::from) };
                if tree.add(scope, child.clone(), other, m) {
                    queue.push(child);
                }
            }
        }
    }
}

#[must_use]
pub fn of_local(m: &std::fs::Metadata) -> Meta {
    let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    Meta { is_dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() }, mtime }
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.into() } else { format!("{folder}/{name}") }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    ToRight,
    ToLeft,
    Both,
}

/// What makes two files the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    #[default]
    Time,
    Size,
    /// Their checksums, see [`unclear`].
    Content,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Opts {
    pub mode: Mode,
    pub by: By,
    /// Delete what the source does not have. Not for [`Mode::Both`].
    pub delete: bool,
    /// Only files that are on both sides.
    pub existing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CopyRight,
    CopyLeft,
    DeleteRight,
    DeleteLeft,
    /// On the right [`Diff::from`] gets the name that it has on the left.
    MoveRight,
    MoveLeft,
    /// Nothing is known to be right.
    Conflict,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diff {
    pub rel: String,
    pub action: Action,
    pub is_dir: bool,
    pub left: Option<Meta>,
    pub right: Option<Meta>,
    /// Of a moved file or folder: where it is on the other side.
    pub from: Option<String>,
    /// Of the file, or of all files in the folder.
    pub size: u64,
    pub reason: &'static str,
}

impl Diff {
    /// The same in the other direction. None: there is no other one.
    #[must_use]
    pub fn reversed(&self) -> Option<Diff> {
        use Action::*;
        let action = match (self.action, self.left.is_some() && self.right.is_some()) {
            (CopyRight, true) => CopyLeft,
            (CopyLeft, true) => CopyRight,
            (CopyRight, false) => DeleteLeft,
            (DeleteLeft, _) => CopyRight,
            (CopyLeft, false) => DeleteRight,
            (DeleteRight, _) => CopyLeft,
            (MoveRight, _) => MoveLeft,
            (MoveLeft, _) => MoveRight,
            (Conflict, _) => return None,
        };
        let mut d = Diff { action, ..self.clone() };
        if let (Some(l), Some(r), false) = (self.left, self.right, self.is_dir) {
            d.size = if action == CopyLeft { r.size } else { l.size };
        }
        if let (MoveRight | MoveLeft, Some(from)) = (action, &mut d.from) {
            std::mem::swap(from, &mut d.rel);
        }
        Some(d)
    }

    /// One that nothing decides, in a direction that the user chose.
    #[must_use]
    pub fn decided(&self, action: Action) -> Option<Diff> {
        let both = matches!((self.left, self.right), (Some(l), Some(r)) if !l.is_dir && !r.is_dir);
        (both && matches!(action, Action::CopyLeft | Action::CopyRight)).then(|| Diff { action, size: if action == Action::CopyLeft { self.right } else { self.left }.map_or(0, |m| m.size), ..self.clone() })
    }
}

/// Checksums of the files on the left and on the right.
pub type Sums = [HashMap<String, String>; 2];

fn same_time(a: &Meta, b: &Meta) -> bool {
    // FAT and some servers keep 2-second times.
    matches!((a.mtime, b.mtime), (Some(x), Some(y)) if (x - y).abs() <= 2)
}

/// The files whose checksums [`compare`] needs for [`By::Content`].
#[must_use]
pub fn unclear(left: &Tree, right: &Tree, o: &Opts) -> [Vec<String>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    if o.by != By::Content {
        return out;
    }
    let files = |a: &Tree, b: &Tree| a.all.iter().filter(|(rel, m)| !m.is_dir && !b.all.contains_key(*rel)).map(|(rel, m)| (rel.clone(), m.size)).collect::<Vec<_>>();
    for (rel, l) in &left.all {
        if right.all.get(rel).is_some_and(|r| !l.is_dir && !r.is_dir && l.size == r.size && l.size > 0) {
            out[0].push(rel.clone());
            out[1].push(rel.clone());
        }
    }
    // Those on one side can have another name on the other one.
    if o.delete && !o.existing && o.mode != Mode::Both {
        let only = [files(left, right), files(right, left)];
        for side in 0..2 {
            let sizes: BTreeSet<u64> = only[1 - side].iter().map(|f| f.1).collect();
            out[side].extend(only[side].iter().filter(|f| f.1 > 0 && sizes.contains(&f.1)).map(|f| f.0.clone()));
        }
    }
    out
}

/// What to do to make the folders agree.
#[must_use]
pub fn compare(left: &Tree, right: &Tree, o: &Opts, sums: &Sums) -> Vec<Diff> {
    use Action::*;
    let keys: BTreeSet<&String> = left.all.keys().chain(right.all.keys()).collect();
    let mut out: Vec<Diff> = Vec::new();
    // Folders with one line for everything in them.
    let mut whole: BTreeSet<&str> = BTreeSet::new();
    for rel in keys {
        if above(rel).any(|a| whole.contains(a)) {
            continue;
        }
        let (l, r) = (left.all.get(rel).copied(), right.all.get(rel).copied());
        let is_dir = l.or(r).is_some_and(|m| m.is_dir);
        let mut add = |action, reason| {
            let size = match action {
                CopyRight | DeleteLeft | MoveRight => left.size(rel),
                CopyLeft | DeleteRight | MoveLeft => right.size(rel),
                Conflict => 0,
            };
            out.push(Diff { rel: rel.clone(), action, is_dir, left: l, right: r, from: None, size, reason });
        };
        match (l, r) {
            (Some(a), Some(b)) if a.is_dir != b.is_dir => {
                whole.insert(rel);
                add(Conflict, "a file on one side, a folder on the other");
            }
            (Some(a), Some(_)) if a.is_dir => {}
            (Some(a), Some(b)) => {
                let newer_left = a.mtime.unwrap_or(0) > b.mtime.unwrap_or(0);
                let same = a.size == b.size
                    && match o.by {
                        By::Time => same_time(&a, &b) || a.mtime.is_none() || b.mtime.is_none(),
                        By::Size => true,
                        By::Content if a.size == 0 => true,
                        By::Content => match (sums[0].get(rel), sums[1].get(rel)) {
                            (Some(x), Some(y)) => x == y,
                            _ => {
                                add(Conflict, "could not be read");
                                continue;
                            }
                        },
                    };
                match o.mode {
                    _ if same => {}
                    Mode::ToRight => add(CopyRight, if newer_left { "newer on the left" } else { "different" }),
                    Mode::ToLeft => add(CopyLeft, if newer_left { "different" } else { "newer on the right" }),
                    Mode::Both if same_time(&a, &b) || a.mtime.is_none() || b.mtime.is_none() => add(Conflict, "different, with the same time"),
                    Mode::Both if newer_left => add(CopyRight, "newer on the left"),
                    Mode::Both => add(CopyLeft, "newer on the right"),
                }
            }
            (None, None) => {}
            (l, _) => {
                let on_left = l.is_some();
                let (here, there) = if on_left { (left, right) } else { (right, left) };
                let copy = o.mode == Mode::Both || (o.mode == Mode::ToRight) == on_left;
                if there.out.contains(rel) || o.existing || !copy && !o.delete {
                    whole.insert(rel);
                } else if copy {
                    whole.insert(rel);
                    add(if on_left { CopyRight } else { CopyLeft }, if on_left { "only on the left" } else { "only on the right" });
                } else if !(is_dir && here.has_left_out(rel)) {
                    whole.insert(rel);
                    add(if on_left { DeleteLeft } else { DeleteRight }, if on_left { "not on the right" } else { "not on the left" });
                }
            }
        }
    }
    if o.delete && o.mode != Mode::Both {
        moves(&mut out, left, right, o, sums);
    }
    out
}

/// A file or folder that is only on the left, and an equal one that is only on
/// the right: it got another name or place. There must be exactly one of each.
fn moves(all: &mut Vec<Diff>, left: &Tree, right: &Tree, o: &Opts, sums: &Sums) {
    type Print = Vec<(String, bool, u64, String)>;
    if o.by == By::Size {
        return;
    }
    let print = |side: usize, d: &Diff| -> Option<(Print, Vec<Option<i64>>)> {
        let tree = [left, right][side];
        if tree.has_left_out(&d.rel) {
            return None;
        }
        let (mut print, mut times, mut files) = (Vec::new(), Vec::new(), false);
        let own = tree.all.get(&d.rel).map(|m| (d.rel.as_str(), m));
        for (rel, m) in own.into_iter().chain(below(&tree.all, &d.rel)) {
            let mut sum = String::new();
            if !m.is_dir {
                files |= m.size > 0;
                if o.by == By::Content && m.size > 0 {
                    sum = sums[side].get(rel)?.clone();
                } else {
                    times.push(m.mtime);
                }
            }
            print.push((rel[d.rel.len()..].to_string(), m.is_dir, m.size, sum));
        }
        // Empty files are all equal.
        files.then_some((print, times))
    };
    let to_right = o.mode == Mode::ToRight;
    let (copy, delete) = if to_right { (Action::CopyRight, Action::DeleteRight) } else { (Action::CopyLeft, Action::DeleteLeft) };
    let source = usize::from(!to_right);
    let mut found: HashMap<Print, [Vec<(usize, Vec<Option<i64>>)>; 2]> = HashMap::new();
    for (n, d) in all.iter().enumerate() {
        let new = d.action == copy && (d.left.is_none() || d.right.is_none());
        if !new && d.action != delete {
            continue;
        }
        if let Some((p, times)) = print(if new { source } else { 1 - source }, d) {
            found.entry(p).or_default()[usize::from(!new)].push((n, times));
        }
    }
    let mut gone = BTreeSet::new();
    for [new, old] in found.into_values() {
        if let ([(n, a)], [(m, b)]) = (new.as_slice(), old.as_slice())
            && (o.by == By::Content || a.iter().zip(b).all(|(a, b)| matches!((a, b), (Some(a), Some(b)) if (a - b).abs() <= 2)))
        {
            all[*n].from = Some(all[*m].rel.clone());
            all[*n].action = if to_right { Action::MoveRight } else { Action::MoveLeft };
            all[*n].reason = "moved or renamed";
            gone.insert(*m);
        }
    }
    let mut n = 0;
    all.retain(|_| {
        n += 1;
        !gone.contains(&(n - 1))
    });
}

/// Of files on this computer, for [`compare`]. Those that can't be read have none. It blocks.
pub fn sums_local(root: &Path, files: &[String], progress: &Progress) -> Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    for f in files {
        match crate::sums::local(&root.join(f), crate::sums::Kind::Sha256, progress) {
            Ok(s) => {
                out.insert(f.clone(), s);
            }
            Err(e) if crate::transfer::is_cancelled(&e) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(out)
}

/// The same on a server; `reading`: the files have to be read from there for it.
pub async fn sums_remote(m: &crate::ssh::Master, s: &Session, root: &str, files: &[String], progress: &Arc<Progress>, reading: impl FnMut()) -> Result<HashMap<String, String>> {
    let paths: Vec<String> = files.iter().map(|f| format!("{}/{f}", root.trim_end_matches('/'))).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut out = HashMap::new();
    let each = |n: usize, r: Result<String>| {
        if let Ok(sum) = r {
            out.insert(files[n].clone(), sum);
        }
    };
    crate::sums::remote(m, s, &paths, crate::sums::Kind::Sha256, progress, each, reading).await?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(items: &[(&str, bool, u64, i64)]) -> Tree {
        Tree { all: items.iter().map(|(p, d, s, m)| (p.to_string(), Meta { is_dir: *d, size: *s, mtime: Some(*m) })).collect(), out: BTreeSet::new() }
    }

    fn short(d: &[Diff]) -> Vec<(&str, Action, Option<&str>)> {
        d.iter().map(|d| (d.rel.as_str(), d.action, d.from.as_deref())).collect()
    }

    fn mirror() -> Opts {
        Opts { delete: true, ..Opts::default() }
    }

    #[test]
    fn one_way_and_both() {
        let left = t(&[("a.txt", false, 1, 100), ("dir", true, 0, 0), ("dir/x", false, 5, 100), ("new", true, 0, 0), ("new.txt", false, 9, 9), ("new/y", false, 1, 1), ("same", false, 3, 50), ("conf", true, 0, 0), ("conf/in", false, 1, 1)]);
        let right = t(&[("a.txt", false, 2, 200), ("dir", true, 0, 0), ("dir/x", false, 5, 101), ("old.txt", false, 1, 1), ("same", false, 3, 51), ("conf", false, 1, 1)]);
        let d = compare(&left, &right, &mirror(), &Sums::default());
        use Action::*;
        // The content of new and conf has no lines of its own; dir/x and same are within 2 s.
        assert_eq!(short(&d), [("a.txt", CopyRight, None), ("conf", Conflict, None), ("new", CopyRight, None), ("new.txt", CopyRight, None), ("old.txt", DeleteRight, None)]);
        assert_eq!(d[2].size, 1);
        let both = compare(&left, &right, &Opts { mode: Mode::Both, ..mirror() }, &Sums::default());
        assert_eq!((both[0].action, both.last().unwrap().action), (CopyLeft, CopyLeft));
        let existing = compare(&left, &right, &Opts { existing: true, ..mirror() }, &Sums::default());
        assert_eq!(short(&existing), [("a.txt", CopyRight, None), ("conf", Conflict, None)]);
    }

    #[test]
    fn what_is_left_out_stays() {
        let mut left = t(&[]);
        let mut right = t(&[("d", true, 0, 0), ("d/a", false, 1, 1), ("d/sub", true, 0, 0), ("d/sub/b", false, 1, 1), ("link", true, 0, 0), ("link/x", false, 1, 1)]);
        right.out.insert("d/.git".into());
        left.out.insert("link".into());
        let d = compare(&left, &right, &mirror(), &Sums::default());
        assert_eq!(short(&d), [("d/a", Action::DeleteRight, None), ("d/sub", Action::DeleteRight, None)]);
    }

    #[test]
    fn moved() {
        use Action::*;
        let left = t(&[("b.iso", false, 9, 70), ("in", true, 0, 0), ("in/c", false, 5, 5), ("one", false, 7, 7), ("empty", false, 0, 1)]);
        let right = t(&[("a.iso", false, 9, 70), ("was", true, 0, 0), ("was/c", false, 5, 6), ("x1", false, 7, 7), ("x2", false, 7, 7), ("hollow", false, 0, 1)]);
        let d = compare(&left, &right, &mirror(), &Sums::default());
        // Two could be "one", and an empty file tells nothing.
        assert_eq!(short(&d), [("b.iso", MoveRight, Some("a.iso")), ("empty", CopyRight, None), ("hollow", DeleteRight, None), ("in", MoveRight, Some("was")), ("one", CopyRight, None), ("x1", DeleteRight, None), ("x2", DeleteRight, None)]);
        let back = d[0].reversed().unwrap();
        assert_eq!(short(std::slice::from_ref(&back)), [("a.iso", MoveLeft, Some("b.iso"))]);
        assert_eq!(back.reversed().unwrap(), d[0]);
        // Without "delete", and by size alone, it is a new file.
        assert_eq!(compare(&left, &right, &Opts::default(), &Sums::default())[0].action, CopyRight);
        assert_eq!(compare(&left, &right, &Opts { by: By::Size, ..mirror() }, &Sums::default())[1].action, CopyRight);
    }

    #[test]
    fn by_content() {
        use Action::*;
        let left = t(&[("a", false, 3, 1), ("b", false, 3, 1), ("bad", false, 3, 1), ("new", false, 8, 1), ("z", false, 0, 1)]);
        let right = t(&[("a", false, 3, 99), ("b", false, 3, 1), ("bad", false, 3, 1), ("old", false, 8, 50), ("z", false, 0, 9)]);
        let o = Opts { by: By::Content, ..mirror() };
        assert_eq!(unclear(&left, &right, &o), [["a", "b", "bad", "new"].map(String::from).to_vec(), ["a", "b", "bad", "old"].map(String::from).to_vec()]);
        let s = |all: &[(&str, &str)]| all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<HashMap<_, _>>();
        let sums = [s(&[("a", "1"), ("b", "1"), ("bad", "1"), ("new", "5")]), s(&[("a", "1"), ("b", "2"), ("old", "5")])];
        assert_eq!(short(&compare(&left, &right, &o, &sums)), [("b", CopyRight, None), ("bad", Conflict, None), ("new", MoveRight, Some("old"))]);
    }

    #[test]
    fn reversed_and_decided() {
        let left = t(&[("a", false, 1, 5), ("n", false, 1, 1)]);
        let right = t(&[("a", false, 2, 5)]);
        let d = compare(&left, &right, &Opts { mode: Mode::Both, ..Opts::default() }, &Sums::default());
        assert_eq!((d[0].action, d[0].reversed()), (Action::Conflict, None));
        assert_eq!(d[0].decided(Action::CopyLeft).unwrap().action, Action::CopyLeft);
        assert_eq!(d[1].reversed().unwrap().action, Action::DeleteLeft);
        assert_eq!(d[1].decided(Action::CopyLeft), None);
    }

    #[test]
    fn local_scan() {
        let base = std::env::temp_dir().join(format!("shellship-sync-{}", std::process::id()));
        std::fs::create_dir_all(base.join("d/e")).unwrap();
        std::fs::write(base.join("d/e/f.txt"), b"abc").unwrap();
        std::fs::write(base.join("d/x.log"), b"abc").unwrap();
        std::fs::write(base.join(".hidden"), b"").unwrap();
        crate::os::make_link(Path::new("d"), &base.join("link")).unwrap();
        let scope = Scope { masks: Masks::parse("*.log"), hidden: false, subfolders: true, only: None };
        let tree = Tree::local(&base, &scope).unwrap();
        assert_eq!(tree.all.keys().collect::<Vec<_>>(), ["d", "d/e", "d/e/f.txt"]);
        assert_eq!(tree.out.iter().collect::<Vec<_>>(), [".hidden", "d/x.log", "link"]);
        assert_eq!((tree.size("d"), tree.has_left_out("d"), tree.has_left_out("d/e")), (3, true, false));
        assert_eq!(Tree::local(&base, &Scope { hidden: true, subfolders: false, ..scope.clone() }).unwrap().all.len(), 1);
        assert!(Tree::local(&base, &Scope { only: Some(["none".to_string()].into()), ..scope.clone() }).unwrap().all.is_empty());
        assert!(scope.leaves_out("d/x.log", false) && scope.leaves_out(".h/a/b", false) && !scope.leaves_out("d/e/f.txt", false));
        assert!(Tree::local(&base.join("missing"), &scope).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }
}
