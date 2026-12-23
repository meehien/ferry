//! The names in a folder: which ones it can store, and which ones it takes for
//! the same.

use std::borrow::Cow;
use std::collections::HashSet;

use shellship_core::os::FOLDS_CASE;
use shellship_core::rules::can_be_here;
use shellship_core::transfer::{fold, folds_case};

use crate::vfs::Location;

/// The names that are taken in a folder.
#[derive(Clone)]
pub struct Names {
    /// “A” and “a” are one name there.
    folds: bool,
    all: HashSet<String>,
    folded: HashSet<String>,
}

impl Names {
    fn with(folds: bool, all: HashSet<String>) -> Names {
        Names { folds, folded: all.iter().map(|n| fold(n)).collect(), all }
    }

    /// The same folder without any.
    pub fn none(&self) -> Names {
        Names::with(self.folds, HashSet::new())
    }

    /// Those of the folder `dir`, as its system usually has them.
    pub fn of(dir: &Location, all: HashSet<String>) -> Names {
        Names::with(folds(dir), all)
    }

    /// For `new` ones that `dir` gets. When it matters the folder itself is asked.
    pub fn for_new<'a>(dir: &Location, all: HashSet<String>, new: impl Iterator<Item = &'a str>) -> Names {
        let mut n = Names::with(false, all);
        if let Location::Local(p) = dir {
            let mut seen = HashSet::new();
            let close = new.into_iter().any(|name| {
                let f = fold(name);
                n.folded.contains(&f) && !n.all.contains(name) || !seen.insert(f)
            });
            n.folds = close && folds_case(p);
        }
        n
    }

    pub fn key<'a>(&self, name: &'a str) -> Cow<'a, str> {
        if self.folds { fold(name).into() } else { name.into() }
    }

    pub fn has(&self, name: &str) -> bool {
        self.all.contains(name) || self.folds && self.folded.contains(&fold(name))
    }

    pub fn add(&mut self, name: &str) {
        self.folded.insert(fold(name));
        self.all.insert(name.into());
    }

    /// The name, or “name 2.ext”, “name 3.ext”… when it is taken. No system
    /// takes the new one for one that is there.
    pub fn free(&self, name: &str) -> String {
        if !self.has(name) {
            return name.into();
        }
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
            _ => (name, String::new()),
        };
        (2..).map(|n| format!("{stem} {n}{ext}")).find(|c| !self.folded.contains(&fold(c))).expect("some free name")
    }
}

/// Does the system of this folder usually take “A” for “a”?
pub fn folds(dir: &Location) -> bool {
    FOLDS_CASE && dir.server().is_none()
}

/// Why nothing in `dir` can have this name.
pub fn problem(dir: &Location, name: &str) -> Option<&'static str> {
    if ["", ".", ".."].contains(&name) {
        Some("Enter a name.")
    } else if name.contains('/') {
        Some("Names can't contain “/”.")
    } else if cfg!(windows) && dir.server().is_none() && !can_be_here(name) {
        Some(if name.ends_with(['.', ' ']) {
            "Names can't end with a dot or a space."
        } else if name.contains(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\') || (c as u32) < 32) {
            "Names can't contain < > : \" | ? * \\"
        } else {
            "Windows keeps this name for a device."
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taken() {
        let all = || HashSet::from(["a.txt", "a 2.txt", "Dir", ".env"].map(String::from));
        let there = Location::decode("sftp|h||/srv").unwrap();
        let n = Names::of(&there, all());
        assert_eq!(["a.txt", "b", "Dir", "dir", ".env"].map(|x| n.free(x)), ["a 3.txt", "b", "Dir 2", "dir", ".env 2"]);
        let n = Names::with(true, all());
        assert_eq!((n.free("dir"), n.free("A.TXT"), n.has("DIR")), ("dir 2".into(), "A 3.TXT".into(), true));
        let dir = shellship_core::private::new_temp_dir("shellship-names").unwrap();
        let here = Location::Local(dir.clone());
        let one = |name| Names::for_new(&here, all(), [name].into_iter()).has(name);
        assert_eq!((one("Dir"), one("dir"), one("e")), (true, FOLDS_CASE, false));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn possible() {
        let (here, there) = (Location::Local("/".into()), Location::decode("sftp|h||/srv").unwrap());
        for n in ["a:b", "a.", "nul.txt", "a\\b"] {
            assert_eq!((problem(&here, n).is_some(), problem(&there, n)), (cfg!(windows), None), "{n}");
        }
        assert!(["", "..", "a/b"].iter().all(|n| problem(&there, n).is_some()));
        assert_eq!(problem(&here, "a 100%25.txt"), None);
    }
}
