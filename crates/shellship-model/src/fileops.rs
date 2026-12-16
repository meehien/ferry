//! File operations' decisions, before any dialog: what a copy or move into a
//! folder would do (refuse, nothing, go ahead, or ask about clashing names),
//! "Keep Both" names, and the drag-and-drop payload.

use std::collections::HashSet;

use crate::jobs::{self, Item, Op};
use crate::vfs::{FileEntry, Location};

/// Items for `entries` of the folder `dir`.
pub fn items_in(dir: &Location, entries: &[FileEntry]) -> Vec<Item> {
    entries.iter().map(|e| Item { src: dir.join(&e.name), is_dir: e.is_dir, size: e.size, target_name: e.name.clone() }).collect()
}

/// Is `inner` the same as or inside `outer` (same machine)?
pub fn inside(inner: &Location, outer: &Location) -> bool {
    let (a, b) = (inner.path_string(), outer.path_string());
    inner.server() == outer.server() && (a == b || a.starts_with(&format!("{}/", b.trim_end_matches('/'))))
}

/// What copying or moving items into a folder comes to.
pub enum Plan {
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
pub fn plan_transfer(mut items: Vec<Item>, dest: &Location, taken: &HashSet<String>, is_move: bool) -> Plan {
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
    let same_folder = items.iter().all(|i| i.src.parent().as_ref() == Some(dest));
    let clashes: Vec<String> = items.iter().filter(|i| taken.contains(&i.target_name)).map(|i| i.target_name.clone()).collect();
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
}

/// Apply the answer: the items to queue (possibly none).
pub fn resolve(mut items: Vec<Item>, taken: &HashSet<String>, how: Resolve) -> Vec<Item> {
    match how {
        Resolve::Skip => items.retain(|i| !taken.contains(&i.target_name)),
        Resolve::KeepBoth => keep_both(&mut items, taken),
        Resolve::Replace => {}
    }
    items
}

/// Rename clashing items "name 2.ext", "name 3.ext"…
pub fn keep_both(items: &mut [Item], taken: &HashSet<String>) {
    let mut used = taken.clone();
    for i in items.iter_mut() {
        if used.contains(&i.target_name) {
            i.target_name = jobs::keep_both_name(&i.target_name, &used);
        }
        used.insert(i.target_name.clone());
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

/// What is wrong with `text` as a new name in a folder whose names are
/// `taken`; None if it is fine. Renaming: `initial` is the old name (keeping
/// it is not "taken", but there is nothing to do).
pub fn name_problem(text: &str, initial: &str, rename: bool, taken: &HashSet<String>) -> Option<&'static str> {
    if text.is_empty() || text == "." || text == ".." {
        Some("Enter a name.")
    } else if text.contains('/') {
        Some("Names can't contain “/”.")
    } else if !(rename && text == initial) && taken.contains(text) {
        Some("That name is already taken.")
    } else {
        None
    }
}

/// "New Folder", or "New Folder 2"… when taken.
pub fn new_folder_name(taken: &HashSet<String>) -> String {
    if taken.contains("New Folder") { jobs::keep_both_name("New Folder", taken) } else { "New Folder".into() }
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
        (format!("Move {what} to the Trash?"), "You can restore it from the Trash.".to_string(), "Move to Trash")
    } else if remote {
        (format!("Delete {what}?"), format!("This deletes it on {} permanently. Folders are deleted with everything in them.", dir.server().map(|s| s.label()).unwrap_or_default()), "Delete")
    } else {
        (format!("Delete {what} permanently?"), "It will not go to the Trash.".to_string(), "Delete")
    };
    (trash, Some(q))
}

/// "rwxr-xr-x" for a mode.
pub fn mode_string(m: u32) -> String {
    FileEntry { mode: Some(m), ..Default::default() }.perms()[1..].to_string()
}

/// Set permissions, locally or on the server, and on everything inside when `recursive`.
pub async fn chmod(target: &Location, mode: u32, recursive: bool) -> Result<(), String> {
    match target {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || -> Result<(), String> {
                use std::os::unix::fs::PermissionsExt;
                fn walk(p: &std::path::Path, mode: u32, rec: bool) -> std::io::Result<()> {
                    let m = p.symlink_metadata()?;
                    if m.file_type().is_symlink() {
                        return Ok(());
                    }
                    // Folders keep their x bits where the file mode has r (as chmod -R X would).
                    let eff = if m.is_dir() { mode | ((mode & 0o444) >> 2) } else { mode };
                    std::fs::set_permissions(p, std::fs::Permissions::from_mode(if rec { eff } else { mode }))?;
                    if rec && m.is_dir() {
                        for e in std::fs::read_dir(p)? {
                            walk(&e?.path(), mode, true)?;
                        }
                    }
                    Ok(())
                }
                walk(&p, mode, recursive).map_err(|e| format!("{}: {e}", p.display()))
            })
            .await
        }
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await?;
            let path = path.clone();
            crate::rt::run(async move {
                if recursive {
                    let cmd = format!("chmod -R {:o} -- {}", mode, shellship_core::ssh::shell_quote(&path));
                    conn.master.exec(&cmd).await.map(|_| ())
                } else {
                    let attrs = shellship_core::sftp::Attrs { permissions: Some(mode), ..Default::default() };
                    shellship_core::sftp::expect_ok(conn.session.send_setstat(&path, &attrs)?.wait().await?)
                }
            })
            .await
            .map_err(|e| format!("{e:#}"))
        }
    }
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
        let taken: HashSet<String> = ["a".to_string()].into();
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
