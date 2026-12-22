//! Mark Differences: how the files of a list differ from those with the same
//! names in the other pane.

use std::collections::HashMap;

use crate::vfs::FileEntry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// There is none in the other pane.
    Only,
    Newer,
    Older,
    /// The time is the same, or not known.
    Size,
}

impl Mark {
    /// A sign after the name, because colours alone are not for everybody.
    pub fn sign(self) -> &'static str {
        match self {
            Mark::Only => "+",
            Mark::Newer => "↑",
            Mark::Older => "↓",
            Mark::Size => "≠",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Mark::Only => "Not in the other pane",
            Mark::Newer => "Newer than in the other pane",
            Mark::Older => "Older than in the other pane",
            Mark::Size => "Another size in the other pane",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Mark::Only => "only",
            Mark::Newer => "newer",
            Mark::Older => "older",
            Mark::Size => "size",
        }
    }
}

/// The marks of `here`, by name. Folders are compared by name alone.
pub fn compare(here: &[FileEntry], there: &[FileEntry]) -> HashMap<String, Mark> {
    let there: HashMap<&str, &FileEntry> = there.iter().filter(|e| e.is_item()).map(|e| (e.name.as_str(), e)).collect();
    let mark = |e: &FileEntry| {
        let Some(o) = there.get(e.name.as_str()).filter(|o| o.is_dir == e.is_dir) else { return Some(Mark::Only) };
        if e.is_dir {
            return None;
        }
        match (e.mtime, o.mtime) {
            // FAT and some servers keep the time in steps of 2 seconds.
            (Some(a), Some(b)) if a > b + 2 => Some(Mark::Newer),
            (Some(a), Some(b)) if b > a + 2 => Some(Mark::Older),
            _ => (e.size != o.size).then_some(Mark::Size),
        }
    };
    here.iter().filter(|e| e.is_item()).filter_map(|e| Some((e.name.clone(), mark(e)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ways() {
        let f = |name: &str, is_dir, size, mtime| FileEntry { name: name.into(), is_dir, size, mtime, ..FileEntry::default() };
        let here = [f("new", false, 1, Some(100)), f("same", false, 1, Some(100)), f("size", false, 1, None), f("dir", true, 0, Some(5)), f("kind", true, 0, None), f("alone", false, 1, None)];
        let there = [f("new", false, 1, Some(90)), f("same", false, 1, Some(102)), f("size", false, 2, Some(9)), f("dir", true, 0, Some(900)), f("kind", false, 0, None)];
        let m = compare(&here, &there);
        let of = |n: &str| m.get(n).copied();
        assert_eq!((of("new"), of("same"), of("size")), (Some(Mark::Newer), None, Some(Mark::Size)));
        assert_eq!((of("dir"), of("kind"), of("alone")), (None, Some(Mark::Only), Some(Mark::Only)));
        assert_eq!(compare(&there, &here).get("new"), Some(&Mark::Older));
    }
}
