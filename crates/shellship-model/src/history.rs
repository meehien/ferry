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

/// Whether a listing shows `e`: hidden files when chosen, and only items with
/// `tag` while filtering by one (sidebar Tags).
pub fn visible(e: &FileEntry, show_hidden: bool, tag: Option<&str>) -> bool {
    if e.is_header() {
        return true;
    }
    if e.is_parent_row() {
        return tag.is_none();
    }
    tag.is_none_or(|t| e.tags.iter().any(|x| x == t)) && (show_hidden || !e.is_hidden())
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
    fn mirror() {
        assert_eq!(mirror_step(&l("/a"), &l("/a/b")), Some(Mirror::Into("b".into())));
        assert_eq!(mirror_step(&l("/a/b"), &l("/a")), Some(Mirror::Up));
        assert_eq!(mirror_step(&l("/a"), &l("/c/d")), None);
    }
}
