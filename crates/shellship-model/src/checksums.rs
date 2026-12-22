//! The Checksums window: the sums of the selected files, and those of the
//! files with the same names in the other pane's folder.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use shellship_core::sums;
use shellship_core::transfer::Progress;

pub use shellship_core::sums::Kind;

use crate::vfs::{FileEntry, Location};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sum {
    /// There is no such file on this side.
    None,
    Busy,
    Is(String),
    Failed(String),
}

impl Sum {
    pub fn text(&self) -> &str {
        match self {
            Sum::None => "",
            Sum::Busy => "…",
            Sum::Is(s) | Sum::Failed(s) => s,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    /// Of the selected file, and of the one in the other pane.
    pub sums: [Sum; 2],
}

impl Row {
    /// None: not known, or there is only one of them.
    pub fn same(&self) -> Option<bool> {
        match &self.sums {
            [Sum::Is(a), Sum::Is(b)] => Some(a == b),
            _ => None,
        }
    }
}

pub struct Sheet {
    dirs: [Location; 2],
    rows: RefCell<Vec<Row>>,
    kind: Cell<Kind>,
    /// The files are read over the network.
    reading: Cell<bool>,
    progress: RefCell<Arc<Progress>>,
    /// Counts the calculations: what an older one says is dropped.
    turn: Cell<u64>,
}

impl Drop for Sheet {
    fn drop(&mut self) {
        self.stop();
    }
}

enum News {
    Sum(usize, usize, Result<String, String>),
    Reading,
}

impl Sheet {
    /// `selected` of the folder `dir`; `there` are the files of the other pane's folder.
    pub fn new(dir: &Location, selected: &[FileEntry], other: &Location, there: &HashSet<String>) -> Result<Rc<Sheet>, &'static str> {
        let rows: Vec<Row> = selected
            .iter()
            .filter(|e| !e.is_dir)
            .map(|e| Row { name: e.name.clone(), sums: [Sum::Busy, if dir != other && there.contains(&e.name) { Sum::Busy } else { Sum::None }] })
            .collect();
        if rows.is_empty() {
            return Err("Select one or more files first");
        }
        Ok(Rc::new(Sheet { dirs: [dir.clone(), other.clone()], rows: RefCell::new(rows), kind: Cell::new(Kind::Sha256), reading: Cell::new(false), progress: Default::default(), turn: Cell::new(0) }))
    }

    pub fn title(&self) -> String {
        match self.rows.borrow().as_slice() {
            [one] => format!("Checksum of “{}”", one.name),
            many => format!("Checksums of {} Files", many.len()),
        }
    }

    /// Where the files are; None for a side without any.
    pub fn places(&self) -> [Option<String>; 2] {
        let two = self.rows.borrow().iter().any(|r| r.sums[1] != Sum::None);
        [Some(self.dirs[0].display()), two.then(|| self.dirs[1].display())]
    }

    pub fn rows(&self) -> std::cell::Ref<'_, Vec<Row>> {
        self.rows.borrow()
    }

    pub fn kind(&self) -> Kind {
        self.kind.get()
    }

    /// The window is closed.
    pub fn stop(&self) {
        self.progress.borrow().cancel();
    }

    /// Calculate all sums anew. `changed` is called when some are there, and at the end.
    pub fn calculate(self: &Rc<Self>, kind: Kind, changed: impl Fn() + 'static) {
        self.progress.replace(Arc::default()).cancel();
        self.kind.set(kind);
        self.reading.set(false);
        self.turn.set(self.turn.get() + 1);
        let (turn, progress) = (self.turn.get(), self.progress.borrow().clone());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        for side in 0..2 {
            let mut files = Vec::new();
            for (i, r) in self.rows.borrow_mut().iter_mut().enumerate().filter(|(_, r)| r.sums[side] != Sum::None) {
                r.sums[side] = Sum::Busy;
                files.push((i, self.dirs[side].join(&r.name)));
            }
            if !files.is_empty() {
                crate::exec::spawn_local(one_side(side, files, kind, progress.clone(), tx.clone()));
            }
        }
        drop(tx);
        let sheet = Rc::downgrade(self);
        crate::exec::spawn_local(async move {
            while let Some(first) = rx.recv().await {
                let Some(sheet) = sheet.upgrade().filter(|s| s.turn.get() == turn) else { return };
                // All that have come meanwhile are shown at once.
                for news in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    match news {
                        News::Reading => sheet.reading.set(true),
                        News::Sum(side, i, sum) => sheet.rows.borrow_mut()[i].sums[side] = sum.map_or_else(Sum::Failed, Sum::Is),
                    }
                }
                changed();
            }
        });
    }

    pub fn busy(&self) -> bool {
        self.rows.borrow().iter().flat_map(|r| &r.sums).any(|s| *s == Sum::Busy)
    }

    /// One line about all files.
    pub fn status(&self) -> String {
        let rows = self.rows.borrow();
        if self.busy() {
            let wait = if self.reading.get() { "The server has no command for this. The files are read from it, which takes as long as a download" } else { "Calculating…" };
            return wait.into();
        }
        let failed = rows.iter().flat_map(|r| &r.sums).filter(|s| matches!(s, Sum::Failed(_))).count();
        let (same, different) = (rows.iter().filter(|r| r.same() == Some(true)).count(), rows.iter().filter(|r| r.same() == Some(false)).count());
        let mut out = Vec::new();
        match (same, different) {
            (0, 0) => {}
            (1, 0) => out.push("The file is the same on both sides".to_string()),
            (n, 0) => out.push(format!("{n} files are the same on both sides")),
            (0, 1) => out.push("The files are different".to_string()),
            (_, n) => out.push(format!("{n} of {} files are different", same + n)),
        }
        if failed > 0 {
            out.push(format!("{failed} could not be read"));
        }
        out.join(". ")
    }

    /// What a sum from elsewhere says about the files here; empty while there is none.
    pub fn compare(&self, text: &str) -> String {
        // Often pasted with the name of the file.
        let Some(sum) = text.split_whitespace().next().map(str::to_ascii_lowercase) else { return String::new() };
        let kind = self.kind.get();
        if sum.len() != kind.digits() || !sum.bytes().all(|b| b.is_ascii_hexdigit()) {
            let other = Kind::ALL.iter().find(|k| k.digits() == sum.len()).filter(|_| sum.bytes().all(|b| b.is_ascii_hexdigit()));
            return other.map_or(format!("This is no {} sum", kind.label()), |k| format!("This looks like a sum of {}", k.label()));
        }
        let rows = self.rows.borrow();
        let has = |r: &&Row| r.sums.iter().any(|s| s.text() == sum);
        match rows.iter().find(has) {
            Some(r) => format!("It is the sum of “{}”", r.name),
            None if self.busy() => "Calculating…".into(),
            None => "It is not the sum of any of these files".into(),
        }
    }

    /// As `sha256sum` prints them, which can also check them.
    pub fn as_text(&self) -> String {
        let rows = self.rows.borrow();
        let mut out = String::new();
        for (side, dir) in self.places().iter().enumerate() {
            let Some(dir) = dir else { continue };
            if self.places()[1].is_some() {
                out.push_str(&format!("# {dir}\n"));
            }
            for r in rows.iter() {
                if let Sum::Is(s) = &r.sums[side] {
                    out.push_str(&format!("{s}  {}\n", r.name));
                }
            }
        }
        out
    }
}

async fn one_side(side: usize, files: Vec<(usize, Location)>, kind: Kind, progress: Arc<Progress>, tx: tokio::sync::mpsc::UnboundedSender<News>) {
    let fail = |e: &str, tx: &tokio::sync::mpsc::UnboundedSender<News>| {
        for (i, _) in &files {
            let _ = tx.send(News::Sum(side, *i, Err(e.into())));
        }
    };
    let Some(server) = files[0].1.server().cloned() else {
        crate::rt::blocking(move || {
            for (i, loc) in files {
                if let Location::Local(p) = loc {
                    let _ = tx.send(News::Sum(side, i, sums::local(&p, kind, &progress).map_err(|e| format!("{e:#}"))));
                }
            }
        })
        .await;
        return;
    };
    let conn = match crate::conn::get(&server).await {
        Ok(c) => c,
        Err(e) => return fail(&e, &tx),
    };
    let (paths, tx2): (Vec<(usize, String)>, _) = (files.iter().map(|(i, l)| (*i, l.path_string())).collect(), tx.clone());
    let result = crate::rt::run(async move {
        let names: Vec<&str> = paths.iter().map(|(_, p)| p.as_str()).collect();
        let each = |n: usize, r: anyhow::Result<String>| {
            let _ = tx2.send(News::Sum(side, paths[n].0, r.map_err(|e| format!("{e:#}"))));
        };
        let reading = || {
            let _ = tx2.send(News::Reading);
        };
        sums::remote(&conn.master, &conn.session, &names, kind, &progress, each, reading).await
    });
    if let Err(e) = result.await {
        fail(&format!("{e:#}"), &tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_sides() {
        let entry = |n: &str, is_dir| FileEntry { name: n.into(), is_dir, ..FileEntry::default() };
        let (a, b) = (Location::Local("/a".into()), Location::Local("/b".into()));
        let there: HashSet<String> = ["x".to_string()].into();
        assert!(Sheet::new(&a, &[entry("d", true)], &b, &there).is_err());
        let s = Sheet::new(&a, &[entry("x", false), entry("y", false), entry("d", true)], &b, &there).unwrap();
        assert_eq!((s.title().as_str(), s.places()), ("Checksums of 2 Files", [Some("/a".into()), Some("/b".into())]));
        assert!(s.busy());
        let sum = |c: char| Sum::Is(c.to_string().repeat(64));
        s.rows.borrow_mut()[0].sums = [sum('a'), sum('a')];
        s.rows.borrow_mut()[1].sums[0] = sum('b');
        assert_eq!(s.status(), "The file is the same on both sides");
        assert_eq!(s.compare(&format!("  {}  y", "B".repeat(64))), "It is the sum of “y”");
        assert_eq!(s.compare(&"c".repeat(64)), "It is not the sum of any of these files");
        assert_eq!((s.compare(&"c".repeat(32)), s.compare("hello"), s.compare(" ")), ("This looks like a sum of MD5".into(), "This is no SHA-256 sum".into(), String::new()));
        assert_eq!(s.as_text().lines().count(), 5);
        s.rows.borrow_mut()[0].sums[1] = sum('d');
        assert_eq!(s.status(), "The files are different");
        // The same folder in both panes.
        assert_eq!(Sheet::new(&a, &[entry("x", false)], &a, &there).unwrap().places()[1], None);
    }
}
