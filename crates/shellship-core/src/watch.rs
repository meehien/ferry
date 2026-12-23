//! Hear of changes in a folder of this computer and in everything in it. The
//! system tells: nothing is looked at from time to time.

use std::path::Path;

use anyhow::{Context, Result};
use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RenameMode};
use notify::{Config, ErrorKind, Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};

/// Paths are relative to the folder, as "a/b.txt".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// It is new, has another content, or is gone.
    At(String),
    Renamed(String, String),
    /// Too much happened, or the folder itself is gone: compare all of it.
    Lost,
}

/// It ends when this is dropped.
pub struct Watch(#[allow(dead_code)] RecommendedWatcher);

/// It blocks for a moment, longer for many folders. `each` is called on a thread.
pub fn folder(root: &Path, each: impl Fn(Change) + Send + 'static) -> Result<Watch> {
    let root = root.canonicalize().with_context(|| root.display().to_string())?;
    let at = root.clone();
    // Windows tells of a new name in two events, one right after the other.
    let mut old = None;
    let heard = move |e: notify::Result<Event>| match e {
        Ok(e) if e.need_rescan() => each(Change::Lost),
        Ok(e) if cfg!(windows) && e.kind == EventKind::Modify(ModifyKind::Name(RenameMode::From)) => old = changes(&at, &e).pop(),
        Ok(e) => {
            let mut all = changes(&at, &e);
            match (old.take(), all.as_slice()) {
                (Some(Change::At(from)), [Change::At(to)]) if e.kind == EventKind::Modify(ModifyKind::Name(RenameMode::To)) => all = vec![Change::Renamed(from, to.clone())],
                (before, _) => all.splice(0..0, before).for_each(drop),
            }
            all.into_iter().for_each(&each);
        }
        Err(_) => each(Change::Lost),
    };
    let mut w = RecommendedWatcher::new(heard, config())?;
    w.watch(&root, RecursiveMode::Recursive).map_err(|e| match e.kind {
        ErrorKind::MaxFilesWatch => anyhow::anyhow!("this folder has more folders in it than the system can watch (fs.inotify.max_user_watches)"),
        _ => e.into(),
    })?;
    Ok(Watch(w))
}

/// Only the folder itself: `each` is called for whatever its list shows, also
/// new permissions.
pub fn list(folder: &Path, each: impl Fn() + Send + 'static) -> Result<Watch> {
    let heard = move |e: notify::Result<Event>| {
        if !e.is_ok_and(|e| matches!(e.kind, EventKind::Access(_)) && e.kind != EventKind::Access(AccessKind::Close(AccessMode::Write))) {
            each();
        }
    };
    let mut w = RecommendedWatcher::new(heard, config())?;
    w.watch(folder, RecursiveMode::NonRecursive)?;
    Ok(Watch(w))
}

fn config() -> Config {
    Config::default().with_follow_symlinks(false).with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE)
}

fn changes(root: &Path, e: &Event) -> Vec<Change> {
    let rel = |p: &Path| p.strip_prefix(root).ok().map(|p| p.iter().map(|n| n.to_string_lossy()).collect::<Vec<_>>().join("/"));
    match e.kind {
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
            if let [from, to] = e.paths.as_slice()
                && let (Some(from), Some(to)) = (rel(from), rel(to))
            {
                return vec![Change::Renamed(from, to)];
            }
        }
        // A file is complete when it is closed. One with a second name has no such event.
        EventKind::Create(CreateKind::File) | EventKind::Modify(ModifyKind::Data(_)) if cfg!(target_os = "linux") => {
            let linked = |p: &Path| p.symlink_metadata().is_ok_and(|m| crate::os::names(p, &m) > 1);
            if !matches!(e.kind, EventKind::Create(_)) || !e.paths.iter().any(|p| linked(p)) {
                return Vec::new();
            }
        }
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => {}
        // Permissions and times alone are no content.
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => return Vec::new(),
        _ => {}
    }
    e.paths.iter().filter_map(|p| rel(p)).map(|r| if r.is_empty() { Change::Lost } else { Change::At(r) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn hears_of_changes() {
        let base = std::env::temp_dir().join(format!("shellship-watch-{}", std::process::id()));
        std::fs::create_dir_all(base.join("old")).unwrap();
        let (tx, rx) = mpsc::channel();
        let w = folder(&base, move |c| {
            let _ = tx.send(c);
        })
        .unwrap();
        let next = |wanted: Change| {
            let mut seen = Vec::new();
            while !seen.contains(&wanted) {
                seen.push(rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{wanted:?} did not come, only {seen:?}")));
            }
        };
        std::fs::write(base.join("old/a.txt"), "x").unwrap();
        next(Change::At("old/a.txt".into()));
        std::fs::rename(base.join("old/a.txt"), base.join("old/b.txt")).unwrap();
        next(if cfg!(target_os = "macos") { Change::At("old/b.txt".into()) } else { Change::Renamed("old/a.txt".into(), "old/b.txt".into()) });
        std::fs::rename(base.join("old/b.txt"), base.join("b.txt")).unwrap();
        next(if cfg!(target_os = "linux") { Change::Renamed("old/b.txt".into(), "b.txt".into()) } else { Change::At("b.txt".into()) });
        std::fs::create_dir(base.join("new")).unwrap();
        next(Change::At("new".into()));
        std::fs::remove_file(base.join("b.txt")).unwrap();
        next(Change::At("b.txt".into()));
        // What only reads says nothing.
        while rx.try_recv().is_ok() {}
        let _ = std::fs::read_dir(&base).unwrap().count();
        std::fs::write(base.join("last"), "x").unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Change::At("last".into())));
        drop(w);
        let end = std::iter::repeat_with(|| rx.recv_timeout(Duration::from_secs(5))).find_map(Result::err);
        assert_eq!(end, Some(mpsc::RecvTimeoutError::Disconnected));
        assert!(folder(&base.join("missing"), |_| ()).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }
}
