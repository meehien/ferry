//! A tab's navigation: back and forward lists, and the Sync Browsing rule
//! that repeats a step into a subfolder, or up, in the other pane.

use crate::vfs::{FileEntry, Location};

#[derive(Default, Debug)]
pub struct History {
    back: Vec<Location>,
    forward: Vec<Location>,
}

impl History {
    /// A move from `from` to `to` (no entry when it is the same place).
    pub fn visit(&mut self, from: Location, to: &Location) {
        if from != *to {
            self.back.push(from);
            self.forward.clear();
        }
    }

    /// Step back from `current`: the place to go to.
    pub fn back(&mut self, current: Location) -> Option<Location> {
        let prev = self.back.pop()?;
        self.forward.push(current);
        Some(prev)
    }

    /// Step forward from `current`: the place to go to.
    pub fn forward(&mut self, current: Location) -> Option<Location> {
        let next = self.forward.pop()?;
        self.back.push(current);
        Some(next)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

/// What Sync Browsing repeats in the other pane after a step from `from` to `to`.
#[derive(Debug, PartialEq, Eq)]
pub enum Mirror {
    /// Into the subfolder of this name.
    Into(String),
    /// Up to the parent, selecting the folder left.
    Up,
}

pub fn mirror_step(from: &Location, to: &Location) -> Option<Mirror> {
    if to.parent().as_ref() == Some(from) {
        Some(Mirror::Into(to.name()))
    } else if from.parent().as_ref() == Some(to) {
        Some(Mirror::Up)
    } else {
        None
    }
}

/// What a list is narrowed to for the moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Narrow {
    /// Only items with this tag (sidebar Tags).
    pub tag: Option<String>,
    /// Only names with this text in them, or like a pattern with * and ?.
    pub text: String,
}

impl Narrow {
    pub fn fits(&self, name: &str) -> bool {
        let text = self.text.trim_start();
        if text.contains(['*', '?']) { crate::quickopen::matches(text, name) } else { text.is_empty() || name.to_lowercase().contains(&text.to_lowercase()) }
    }
}

/// Letters typed one after another in a list go to the first name that starts with them.
#[derive(Default)]
pub struct TypeAhead {
    text: String,
    last: Option<std::time::Instant>,
}

impl TypeAhead {
    /// The place in `names` to go to from `now`. A pause begins a new text, and the same
    /// letter again goes to the next name.
    pub fn typed(&mut self, c: char, names: &[String], now: Option<usize>) -> Option<usize> {
        if self.last.replace(std::time::Instant::now()).is_none_or(|t| t.elapsed().as_millis() > 1000) {
            self.text.clear();
        }
        self.text.extend(c.to_lowercase());
        let first = self.text.chars().next()?;
        let same = self.text.chars().all(|c| c == first);
        let look = if same { first.to_string() } else { self.text.clone() };
        // One letter goes on from here, more of them can stay on this name.
        let from = now.map_or(0, |n| n + usize::from(same));
        (0..names.len()).map(|i| (from + i) % names.len()).find(|&i| names[i].to_lowercase().starts_with(&look))
    }
}

/// Whether a listing shows `e`: hidden files when chosen, and only what it is narrowed to.
pub fn visible(e: &FileEntry, show_hidden: bool, narrow: &Narrow) -> bool {
    if e.is_header() {
        return true;
    }
    if e.is_parent_row() {
        return *narrow == Narrow::default();
    }
    narrow.tag.as_ref().is_none_or(|t| e.tags.contains(t)) && (show_hidden || !e.is_hidden()) && narrow.fits(&e.name)
}

/// Folders before files when `folders_first`; otherwise equal (the name decides).
pub fn folder_order(a_dir: bool, b_dir: bool, folders_first: bool) -> std::cmp::Ordering {
    if folders_first { b_dir.cmp(&a_dir) } else { std::cmp::Ordering::Equal }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(p: &str) -> Location {
        Location::Local(p.into())
    }

    #[test]
    fn back_and_forward() {
        let mut h = History::default();
        h.visit(l("/a"), &l("/b"));
        h.visit(l("/b"), &l("/b"));
        h.visit(l("/b"), &l("/c"));
        assert_eq!(h.back(l("/c")), Some(l("/b")));
        assert_eq!(h.back(l("/b")), Some(l("/a")));
        assert_eq!(h.back(l("/a")), None);
        assert_eq!(h.forward(l("/a")), Some(l("/b")));
        // A new visit drops the forward list.
        h.visit(l("/b"), &l("/x"));
        assert_eq!(h.forward(l("/x")), None);
        assert!(h.can_go_back());
    }

    #[test]
    fn narrow() {
        let fits = |text: &str, name: &str| Narrow { text: text.into(), tag: None }.fits(name);
        assert!(fits("", "x") && fits("ELL", "hello") && fits("*.TXT", "a.txt") && fits("a b", "la bas"));
        assert!(!fits("*.txt", "a.txt.gz") && !fits("x", "hello"));
        let row = FileEntry::parent_row();
        assert!(visible(&row, false, &Narrow::default()) && !visible(&row, false, &Narrow { text: "a".into(), tag: None }));
    }

    #[test]
    fn mirror() {
        assert_eq!(mirror_step(&l("/a"), &l("/a/b")), Some(Mirror::Into("b".into())));
        assert_eq!(mirror_step(&l("/a/b"), &l("/a")), Some(Mirror::Up));
        assert_eq!(mirror_step(&l("/a"), &l("/c/d")), None);
    }

    #[test]
    fn typing_goes_to_names() {
        let names: Vec<String> = ["alpha", "Beta", "bin", "boot", "zeta"].iter().map(|s| s.to_string()).collect();
        let mut t = TypeAhead::default();
        assert_eq!(t.typed('b', &names, None), Some(1));
        assert_eq!(t.typed('b', &names, Some(1)), Some(2));
        let mut t = TypeAhead::default();
        assert_eq!(t.typed('b', &names, Some(0)), Some(1));
        assert_eq!(t.typed('o', &names, Some(1)), Some(3));
        assert_eq!(t.typed('x', &names, Some(3)), None);
        assert_eq!(TypeAhead::default().typed('a', &names, Some(4)), Some(0));
        assert_eq!(TypeAhead::default().typed('a', &[], None), None);
    }
}
