//! The sizes of the folders in a list. They are counted in the background
//! while the list is shown, and each one appears when it is known.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;

use shellship_core::ops;
use shellship_core::transfer::Progress;
use tokio::sync::mpsc::UnboundedSender;

use crate::vfs::{FileEntry, Location};

/// Folders on this computer that are counted at the same time.
const AT_ONCE: usize = 4;

/// For one tab.
#[derive(Default)]
pub struct Sizes {
    dir: RefCell<Option<Location>>,
    /// By name, with the time that the folder had.
    known: RefCell<HashMap<String, (Option<i64>, u64)>>,
    progress: RefCell<Arc<Progress>>,
    turn: Cell<u64>,
}

impl Sizes {
    /// For the new list `entries` of `dir`. Sizes that are known go in at once,
    /// and `tell` is called when there are more, see [`Sizes::fill`]. With
    /// `again` everything is counted, else what is new or has another time.
    pub fn begin(self: &Rc<Self>, dir: &Location, wanted: bool, again: bool, entries: &mut [FileEntry], tell: impl Fn() + 'static) {
        self.stop();
        if self.dir.borrow().as_ref() != Some(dir) {
            self.known.borrow_mut().clear();
            *self.dir.borrow_mut() = Some(dir.clone());
        }
        if !wanted {
            self.known.borrow_mut().clear();
            for e in entries.iter_mut().filter(|e| e.is_dir) {
                (e.size, e.counted) = (0, false);
            }
            return;
        }
        self.fill(entries);
        let known = self.known.borrow();
        let folders: Vec<(String, Option<i64>)> = entries
            .iter()
            .filter(|e| e.is_dir && !e.is_link && e.is_item())
            .filter(|e| again || known.get(&e.name).is_none_or(|k| k.0 != e.mtime))
            .map(|e| (e.name.clone(), e.mtime))
            .collect();
        drop(known);
        if folders.is_empty() {
            return;
        }
        let (progress, turn) = (Arc::new(Progress::default()), self.turn.get());
        *self.progress.borrow_mut() = progress.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let paths = folders.iter().map(|f| dir.join(&f.0)).collect();
        crate::exec::spawn_local(count(paths, progress, tx));
        let weak = Rc::downgrade(self);
        crate::exec::spawn_local(async move {
            while let Some(first) = rx.recv().await {
                let Some(me) = weak.upgrade().filter(|me| me.turn.get() == turn) else { return };
                // All that have come meanwhile are shown at once.
                for (i, size) in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    if let Some((name, time)) = folders.get(i) {
                        me.known.borrow_mut().insert(name.clone(), (*time, size));
                    }
                }
                tell();
            }
        });
    }

    /// Put what is known into the list. True: something changed.
    pub fn fill(&self, entries: &mut [FileEntry]) -> bool {
        let known = self.known.borrow();
        let mut changed = false;
        for e in entries.iter_mut().filter(|e| e.is_dir) {
            changed |= self.fill_one(&known, e);
        }
        changed
    }

    fn fill_one(&self, known: &HashMap<String, (Option<i64>, u64)>, e: &mut FileEntry) -> bool {
        match known.get(&e.name) {
            Some((_, size)) if !e.counted || e.size != *size => {
                (e.size, e.counted) = (*size, true);
                true
            }
            _ => false,
        }
    }

    /// Of one folder in the list.
    pub fn of(&self, name: &str) -> Option<u64> {
        self.known.borrow().get(name).map(|k| k.1)
    }

    pub fn stop(&self) {
        self.turn.set(self.turn.get() + 1);
        self.progress.borrow().cancel();
    }
}

impl Drop for Sizes {
    fn drop(&mut self) {
        self.progress.borrow().cancel();
    }
}

/// What cannot be counted stays without a size.
async fn count(folders: Vec<Location>, progress: Arc<Progress>, tx: UnboundedSender<(usize, u64)>) {
    if let Some(Location::Remote { server, .. }) = folders.first() {
        let Ok(conn) = crate::conn::get(server).await else { return };
        let paths: Vec<String> = folders.iter().map(Location::path_string).collect();
        let _ = crate::rt::run(async move {
            ops::folder_sizes(&conn.master, &paths, &progress, |i, size| {
                let _ = tx.send((i, size));
            })
            .await
        })
        .await;
        return;
    }
    let left = Arc::new(Mutex::new(folders.into_iter().enumerate()));
    for _ in 0..AT_ONCE {
        let (left, progress, tx) = (left.clone(), progress.clone(), tx.clone());
        crate::exec::spawn_local(crate::rt::blocking(move || {
            loop {
                let next = left.lock().unwrap().next();
                let Some((i, Location::Local(p))) = next else { return };
                let Some(size) = ops::folder_size(&p, &progress) else { return };
                let _ = tx.send((i, size));
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counted() {
        let top = shellship_core::private::new_temp_dir("shellship-sizes").unwrap();
        std::fs::create_dir_all(top.join("a/b/c")).unwrap();
        for (f, n) in [("a/one", 10), ("a/b/two", 200), ("a/b/c/three", 3000)] {
            std::fs::write(top.join(f), vec![0; n]).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("/", top.join("a/all")).unwrap();
        let progress = Progress::default();
        assert_eq!((ops::folder_size(&top.join("a"), &progress), ops::folder_size(&top.join("gone"), &progress)), (Some(3210), Some(0)));
        progress.cancel();
        assert_eq!(ops::folder_size(&top, &progress), None);
        std::fs::remove_dir_all(top).unwrap();

        let s = Rc::new(Sizes::default());
        s.known.borrow_mut().insert("a".into(), (Some(1), 7));
        let mut list = [("a", true), ("a", false), ("b", true)].map(|(n, is_dir)| FileEntry { name: n.into(), is_dir, ..FileEntry::default() });
        assert!(s.fill(&mut list) && !s.fill(&mut list));
        assert_eq!(list.each_ref().map(FileEntry::size_text), ["7 B", "0 B", "—"].map(String::from));
        // Another folder knows nothing of these.
        s.begin(&Location::Local("/x".into()), false, false, &mut list, || {});
        assert_eq!((list[0].counted, s.of("a")), (false, None));
    }
}
