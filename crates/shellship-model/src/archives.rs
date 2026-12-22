//! Packing and extracting archives: the window for a new one, and the
//! transfers that do the work, see [`shellship_core::archive`].

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use shellship_core::archive::Format;

use crate::fileops;
use crate::jobs;
use crate::options::Row;
use crate::renames;
use crate::tool::{self, News, Tell, Tool};
use crate::vfs::{FileEntry, Location};

const FORMATS: [(Format, &str, &str); 5] = [
    (Format::Zip, "zip", "zip, which every system can open"),
    (Format::Gzip, "gz", "tar.gz"),
    (Format::Zstd, "zst", "tar.zst, small and fast"),
    (Format::Xz, "xz", "tar.xz, the smallest and slowest"),
    (Format::Tar, "tar", "tar, not compressed"),
];

thread_local! {
    /// The format of the last one is offered again.
    static LAST: Cell<Format> = const { Cell::new(Format::Zip) };
}

pub fn is_archive(e: &FileEntry) -> bool {
    !e.is_dir && Format::of(&e.name).is_some()
}

/// Extract those of `entries` that are archives into their folder. False: none is.
pub fn extract(dir: &Location, entries: &[FileEntry]) -> bool {
    let archives: Vec<FileEntry> = entries.iter().filter(|e| is_archive(e)).cloned().collect();
    if !archives.is_empty() {
        jobs::extract(fileops::items_in(dir, &archives), dir.clone());
    }
    !archives.is_empty()
}

pub struct Compress {
    dir: Location,
    entries: Vec<FileEntry>,
    taken: HashSet<String>,
    name: RefCell<String>,
}

impl Compress {
    /// `entries` of the folder `dir`, whose names are `taken`.
    pub fn open(dir: &Location, entries: Vec<FileEntry>, taken: HashSet<String>) -> Rc<dyn Tool> {
        let name = match entries.as_slice() {
            [one] if one.is_dir => one.name.clone(),
            [one] => renames::split(&one.name).0.into(),
            _ => Some(dir.name()).filter(|n| !n.is_empty() && !n.contains('/')).unwrap_or_else(|| "Archive".into()),
        };
        let free = |n: usize| if n == 1 { name.clone() } else { format!("{name} {n}") };
        let name = (1..).map(free).find(|n| !taken.contains(&format!("{n}{}", LAST.get().ending()))).unwrap_or_default();
        Rc::new(Compress { dir: dir.clone(), entries, taken, name: RefCell::new(name) })
    }

    fn file(&self) -> String {
        format!("{}{}", self.name.borrow(), LAST.get().ending())
    }
}

impl Tool for Compress {
    fn title(&self) -> String {
        match self.entries.as_slice() {
            [one] => format!("Compress “{}”", one.name),
            many => format!("Compress {} Items", many.len()),
        }
    }

    fn rows(&self) -> Vec<Row> {
        vec![tool::text("name", "Name", &format!("The ending {} is added", LAST.get().ending()), "", &self.name.borrow()), tool::choice("format", "Format", "", &FORMATS, LAST.get())]
    }

    fn set(&self, id: &str, value: &str) {
        match id {
            "name" => *self.name.borrow_mut() = value.into(),
            _ => LAST.set(tool::chosen(&FORMATS, value, LAST.get())),
        }
    }

    fn status(&self) -> String {
        if self.name.borrow().is_empty() {
            return "The archive needs a name".into();
        }
        fileops::name_problem(&self.file(), "", false, &self.taken).unwrap_or_default().into()
    }

    fn button(&self) -> (String, bool) {
        ("Compress".into(), self.status().is_empty())
    }

    fn press(self: Rc<Self>, tell: Tell) {
        jobs::compress(fileops::items_in(&self.dir, &self.entries), self.dir.join(&self.file()));
        tell(News::Done(self.dir.clone(), None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_archives() {
        let entry = |name: &str, is_dir| FileEntry { name: name.into(), is_dir, ..FileEntry::default() };
        let dir = Location::Local("/srv/photos".into());
        let open = |entries: &[FileEntry], taken: &[&str]| Compress::open(&dir, entries.to_vec(), taken.iter().map(|t| t.to_string()).collect());
        let name = |t: &Rc<dyn Tool>| t.row_of("name").unwrap().value;
        assert_eq!(name(&open(&[entry("a.b", true)], &[])), "a.b");
        assert_eq!(name(&open(&[entry("a.txt", false)], &["a.zip", "a 2.zip"])), "a 3");
        let t = open(&[entry("a", false), entry("b", true)], &["photos.tar"]);
        assert_eq!((name(&t).as_str(), t.button().1, t.title().as_str()), ("photos", true, "Compress 2 Items"));
        t.set("format", "tar");
        assert!(!t.button().1 && !t.status().is_empty());
        t.set("name", "");
        assert!(!t.button().1);
        LAST.set(Format::Zip);
        assert!(is_archive(&entry("x.TGZ", false)) && !is_archive(&entry("x.zip", true)) && !is_archive(&entry("x.txt", false)));
    }
}
