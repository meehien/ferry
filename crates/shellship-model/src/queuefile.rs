//! The transfers that are not finished, kept for the next start.
//!
//! Each running ShellShip has a file of its own in `$XDG_STATE_HOME/shellship/queue`,
//! and keeps it locked. A file that nobody has locked was left by a ShellShip that
//! has ended, also by a crash: the next one takes it over.

use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use shellship_core::rules::{Masks, Replace, Rules};

use crate::jobs::{Item, Op};
use crate::keyfile::KeyFile;
use crate::vfs::Location;

/// A transfer as it is in the file.
#[derive(Debug)]
pub(crate) struct Saved {
    pub op: Op,
    pub items: Vec<Item>,
    pub dest: Option<Location>,
    pub trash: bool,
    pub rules: Rules,
    /// So many items are done, and the next one may be in part.
    pub done: usize,
    /// Those of them that had errors.
    pub again: Vec<usize>,
    pub begun: bool,
    pub limit: Option<u32>,
    /// It had failed with this.
    pub error: Option<String>,
}

const OPS: [(Op, &str); 5] = [(Op::Copy, "copy"), (Op::Move, "move"), (Op::Delete, "delete"), (Op::Compress, "compress"), (Op::Extract, "extract")];
const REPLACE: [(Replace, &str); 3] = [(Replace::All, "all"), (Replace::Older, "older"), (Replace::Different, "different")];

/// What stays the same while a transfer waits and runs. None: it cannot be
/// written down (a name here that is no text).
pub(crate) fn fixed(op: Op, items: &[Item], dest: Option<&Location>, trash: bool, rules: &Rules) -> Option<String> {
    let is_text = |l: &Location| matches!(l, Location::Remote { .. }) || matches!(l, Location::Local(p) if p.to_str().is_some());
    if !items.iter().map(|i| &i.src).chain(dest).all(is_text) {
        return None;
    }
    let f = KeyFile::new();
    let g = "x";
    f.set_string(g, "op", OPS.iter().find(|o| o.0 == op)?.1);
    if let Some(d) = dest {
        f.set_string(g, "to", &d.encode());
    }
    f.set_boolean(g, "trash", trash);
    let list = |key: &str, all: Vec<String>| f.set_string_list(g, key, &all.iter().map(String::as_str).collect::<Vec<_>>());
    list("from", items.iter().map(|i| i.src.encode()).collect());
    list("names", items.iter().map(|i| i.target_name.clone()).collect());
    list("sizes", items.iter().map(|i| if i.is_dir { "folder".into() } else { i.size.to_string() }).collect());
    f.set_string(g, "leave-out", &rules.masks.to_string());
    f.set_string(g, "replace", REPLACE.iter().find(|r| r.0 == rules.replace)?.1);
    for (key, on) in [("hidden", rules.hidden), ("empty-folders", rules.empty_folders), ("folder-times", rules.folder_times), ("safe-names", rules.safe_names), ("verify", rules.verify)] {
        f.set_boolean(g, key, on);
    }
    for (key, mode) in [("file-mode", rules.file_mode), ("folder-mode", rules.folder_mode)] {
        if let Some(m) = mode {
            f.set_string(g, key, &format!("{m:o}"));
        }
    }
    f.to_data().split_once('\n').map(|(_, rest)| rest.to_string())
}

/// What changes, to follow [`fixed`].
pub(crate) fn changing(done: usize, again: &[usize], begun: bool, limit: Option<u32>, error: Option<&str>) -> String {
    let f = KeyFile::new();
    let g = "x";
    f.set_string(g, "done", &done.to_string());
    if !again.is_empty() {
        f.set_string(g, "again", &again.iter().map(usize::to_string).collect::<Vec<_>>().join(" "));
    }
    f.set_boolean(g, "begun", begun);
    if let Some(l) = limit {
        f.set_string(g, "limit", &l.to_string());
    }
    if let Some(e) = error {
        f.set_string(g, "error", e);
    }
    f.to_data().split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default()
}

fn parse(text: &str) -> Vec<Saved> {
    let f = KeyFile::parse(text);
    f.groups().iter().filter_map(|g| read(&f, g)).collect()
}

fn read(f: &KeyFile, g: &str) -> Option<Saved> {
    let op = f.string(g, "op").ok()?;
    let op = OPS.iter().find(|o| o.1 == op)?.0;
    let list = |key: &str| f.string_list(g, key).unwrap_or_default();
    let (from, names, sizes) = (list("from"), list("names"), list("sizes"));
    if from.is_empty() || from.len() != names.len() || from.len() != sizes.len() {
        return None;
    }
    let items = from.iter().zip(names).zip(sizes).map(|((src, target_name), size)| {
        let is_dir = size == "folder";
        Some(Item { src: Location::decode(src)?, is_dir, size: if is_dir { 0 } else { size.parse().ok()? }, target_name })
    });
    let dest = f.string(g, "to").ok().and_then(|d| Location::decode(&d));
    if op != Op::Delete && dest.is_none() {
        return None;
    }
    let plain = Rules::default();
    let on = |key: &str, otherwise: bool| f.boolean(g, key).unwrap_or(otherwise);
    let mode = |key: &str| f.string(g, key).ok().and_then(|m| u32::from_str_radix(&m, 8).ok());
    let replace = f.string(g, "replace").unwrap_or_default();
    let items = items.collect::<Option<Vec<Item>>>()?;
    let done = f.string(g, "done").ok().and_then(|n| n.parse().ok()).unwrap_or(0).min(items.len());
    Some(Saved {
        op,
        dest,
        // Without the word nothing is deleted for good.
        trash: on("trash", true),
        rules: Rules {
            masks: Masks::parse(&f.string(g, "leave-out").unwrap_or_default()),
            hidden: on("hidden", plain.hidden),
            empty_folders: on("empty-folders", plain.empty_folders),
            replace: REPLACE.iter().find(|r| r.1 == replace).map_or(plain.replace, |r| r.0),
            file_mode: mode("file-mode"),
            folder_mode: mode("folder-mode"),
            folder_times: on("folder-times", plain.folder_times),
            safe_names: on("safe-names", plain.safe_names),
            verify: on("verify", plain.verify),
        },
        done,
        again: f.string(g, "again").unwrap_or_default().split(' ').filter_map(|n| n.parse().ok()).filter(|n| *n < done).collect(),
        items,
        begun: on("begun", false),
        limit: f.string(g, "limit").ok().and_then(|l| l.parse().ok()),
        error: f.string(g, "error").ok(),
    })
}

fn folder() -> PathBuf {
    shellship_core::private::portable_dir().map_or_else(|| crate::util::state_dir().join("shellship"), PathBuf::from).join("queue")
}

/// Files of a ShellShip that has ended. They stay until [`Left::forget`], so that
/// nothing is lost in between.
pub(crate) struct Left(Vec<(PathBuf, File)>);

impl Left {
    pub fn forget(self) {
        for (path, _locked) in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(crate) fn take_over() -> (Vec<Saved>, Left) {
    take_over_in(&folder())
}

fn take_over_in(dir: &Path) -> (Vec<Saved>, Left) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "ini")).collect();
    paths.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    let (mut all, mut left) = (Vec::new(), Vec::new());
    for path in paths {
        let Ok(mut file) = File::open(&path) else { continue };
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => continue,
            // A file system without locks: another ShellShip may be at work with it.
            Err(TryLockError::Error(_)) => continue,
        }
        // Its owner may have put a newer one there since it was opened.
        let same = |a: std::fs::Metadata, b: std::fs::Metadata| (a.dev(), a.ino()) == (b.dev(), b.ino());
        if !file.metadata().ok().zip(path.metadata().ok()).is_some_and(|(a, b)| same(a, b)) {
            continue;
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_ok() {
            all.extend(parse(&text));
        }
        left.push((path, file));
    }
    (all, Left(left))
}

/// This ShellShip's own file.
struct Own {
    /// While there is one.
    file: Option<(PathBuf, File)>,
    /// The newest text that was written has this number.
    number: u64,
}

static OWN: Mutex<Own> = Mutex::new(Own { file: None, number: 0 });

/// Write the text of all groups; empty: no file. Older texts that come late are left out.
pub(crate) fn write(number: u64, text: &str) -> std::io::Result<()> {
    write_in(&folder(), &OWN, number, text)
}

fn write_in(dir: &Path, own: &Mutex<Own>, number: u64, text: &str) -> std::io::Result<()> {
    let mut own = own.lock().unwrap();
    if number <= own.number {
        return Ok(());
    }
    own.number = number;
    if text.is_empty() {
        if let Some((path, _locked)) = own.file.take() {
            std::fs::remove_file(path)?;
        }
        return Ok(());
    }
    shellship_core::private::make_dir(dir)?;
    let path = own.file.as_ref().map(|f| f.0.clone()).unwrap_or_else(|| dir.join(format!("{:016x}.ini", crate::util::unique())));
    let new = path.with_extension("new");
    let mut file = File::options().read(true).write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    let _ = file.try_lock();
    file.write_all(text.as_bytes())?;
    std::fs::rename(&new, &path)?;
    own.file = Some((path, file));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::Server;

    #[test]
    fn there_and_back() {
        let items = vec![
            Item { src: Location::Local("/home/u/a;b\nc=[d]".into()), is_dir: false, size: 5, target_name: "a 2;".into() },
            Item { src: Location::Remote { server: Server { host: "me@box".into(), port: Some(22) }, path: "/srv/ é|x".into() }, is_dir: true, size: 0, target_name: "\\x".into() },
        ];
        let rules = Rules { masks: Masks::parse("*.log; /.git/"), hidden: false, replace: Replace::Older, file_mode: Some(0o640), safe_names: true, verify: true, ..Rules::default() };
        let dest = Location::Local("/tmp/to".into());
        let text = format!("[1]\n{}{}\n[2]\n{}{}", fixed(Op::Move, &items, Some(&dest), false, &rules).unwrap(), changing(1, &[0], true, Some(500), Some("no\nspace")),
            fixed(Op::Delete, &items[..1], None, true, &Rules::default()).unwrap(), changing(0, &[], false, None, None));
        let back = parse(&text);
        assert_eq!(back.len(), 2);
        let (a, b) = (&back[0], &back[1]);
        let same = |a: &Item, b: &Item| (&a.src, a.is_dir, a.size, &a.target_name) == (&b.src, b.is_dir, b.size, &b.target_name);
        assert!(a.items.iter().zip(&items).all(|(a, b)| same(a, b)) && a.items.len() == 2, "{a:?}");
        assert_eq!((a.op, a.dest.as_ref(), a.trash, &a.rules), (Op::Move, Some(&dest), false, &rules));
        assert_eq!((a.done, a.again.as_slice(), a.begun, a.limit, a.error.as_deref()), (1, &[0][..], true, Some(500), Some("no\nspace")));
        assert!(b.again.is_empty());
        assert_eq!((b.op, b.trash, b.done, b.begun, b.limit, b.error.is_none()), (Op::Delete, true, 0, false, None, true));
        // Nothing comes of a damaged one.
        assert!(parse(&text.replace("names=", "nam=")).is_empty() && parse("[1]\nop=copy\nfrom=local|/x;\nnames=x;\nsizes=1;\n").is_empty());
        use std::os::unix::ffi::OsStrExt;
        let odd = Item { src: Location::Local(std::ffi::OsStr::from_bytes(b"/\xff").into()), is_dir: false, size: 0, target_name: "x".into() };
        assert!(fixed(Op::Delete, &[odd], None, true, &Rules::default()).is_none());
    }

    #[test]
    fn one_file_for_each() {
        let dir = shellship_core::private::new_temp_dir("shellship-queuefile").unwrap().join("queue");
        let (a, b) = (Mutex::new(Own { file: None, number: 0 }), Mutex::new(Own { file: None, number: 0 }));
        let one = |n: &str| format!("[1]\nop=delete\nfrom=local|/{n};\nnames={n};\nsizes=1;\n");
        let count = || std::fs::read_dir(&dir).unwrap().count();
        let names = |s: &[Saved]| s.iter().map(|s| s.items[0].target_name.clone()).collect::<Vec<_>>();
        write_in(&dir, &a, 2, &one("a2")).unwrap();
        write_in(&dir, &a, 1, &one("a1")).unwrap();
        write_in(&dir, &b, 1, &one("b")).unwrap();
        assert_eq!(count(), 2);
        assert!(take_over_in(&dir).0.is_empty(), "both are at work");
        // The first one ends. (A program that another test starts has the file open too for a moment.)
        a.into_inner().unwrap().file.unwrap().1.unlock().unwrap();
        let (found, left) = take_over_in(&dir);
        assert_eq!(names(&found), ["a2"]);
        assert!(take_over_in(&dir).0.is_empty(), "a third one does not get it too");
        assert_eq!(count(), 2);
        left.forget();
        write_in(&dir, &b, 2, "").unwrap();
        assert_eq!(count(), 0);
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}
