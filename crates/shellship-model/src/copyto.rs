//! Copy To and Move To: into a folder that is typed or chosen, and one item
//! under a new name.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::jobs::Item;
use crate::names;
use crate::options::Row;
use crate::places;
use crate::settings;
use crate::tool::{self, Line, News, Tell, Tool};
use crate::vfs::{self, Location};

pub struct CopyTo {
    items: Vec<Item>,
    here: Location,
    /// Folders to choose from, and what they are.
    places: Vec<(Location, String)>,
    is_move: bool,
    folder: RefCell<String>,
    name: RefCell<String>,
    busy: Cell<bool>,
    failed: RefCell<String>,
}

/// What stands for `to` in the field: a path on the same computer, else a URL.
fn written(to: &Location, here: &Location) -> String {
    if to.server() == here.server() { to.path_string() } else { to.uri() }
}

/// The folder that the text means, seen from `here`.
fn typed(text: &str, here: &Location) -> Option<Location> {
    let text = text.trim();
    let text = here.without_end(text);
    match text {
        "" => None,
        t if t.contains("://") => Location::from_uri(t),
        t if here.is_full(t) => Some(here.at(t)),
        t if t == "~" || here.is_in_home(t) => match here.server() {
            None => Some(Location::Local(tidy(&places::expand_home(t)))),
            Some(_) => None,
        },
        t => Some(match here.within(t) {
            Location::Local(p) => Location::Local(tidy(&p)),
            l => l,
        }),
    }
}

/// With the separators of this system.
fn tidy(p: &std::path::Path) -> std::path::PathBuf {
    if cfg!(windows) { p.components().collect() } else { p.into() }
}

impl CopyTo {
    /// For `items` of the folder `here`. `tabs`: the folders in the open tabs, those of the other pane first.
    pub fn open(here: &Location, items: Vec<Item>, tabs: Vec<Location>, is_move: bool) -> Rc<dyn Tool> {
        let mut all: Vec<(Location, String)> = Vec::new();
        let mut add = |l: Location, what: &str| {
            let ready = !matches!(&l, Location::Remote { path, .. } if path.is_empty());
            if ready && l != *here && !all.iter().any(|a| a.0 == l) {
                all.push((l, what.into()));
            }
        };
        tabs.into_iter().for_each(|l| add(l, "Open tab"));
        places::places().into_iter().flat_map(|p| [Some(p.loc), p.right]).flatten().for_each(|l| add(l, "Favorite"));
        settings::get().recent.iter().filter_map(|r| Location::decode(r)).for_each(|l| add(l, "Recent"));
        let folder = all.first().map(|a| written(&a.0, here)).unwrap_or_default();
        let name = if let [one] = items.as_slice() { one.target_name.clone() } else { String::new() };
        Rc::new(CopyTo { items, here: here.clone(), places: all, is_move, folder: RefCell::new(folder), name: RefCell::new(name), busy: Cell::new(false), failed: RefCell::default() })
    }

    fn dest(&self) -> Option<Location> {
        typed(&self.folder.borrow(), &self.here)
    }
}

impl Tool for CopyTo {
    fn title(&self) -> String {
        let verb = if self.is_move { "Move" } else { "Copy" };
        match self.items.as_slice() {
            [one] => format!("{verb} “{}”", one.target_name),
            many => format!("{verb} {} Items", many.len()),
        }
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![tool::text("folder", "Into the folder", "Also a URL like sftp://server/path", "", &self.folder.borrow())];
        if self.items.len() == 1 {
            rows.push(tool::text("name", "Name", "", "", &self.name.borrow()));
        }
        rows
    }

    fn set(&self, id: &str, value: &str) {
        self.failed.borrow_mut().clear();
        *if id == "name" { &self.name } else { &self.folder }.borrow_mut() = value.into();
    }

    fn columns(&self) -> Vec<&'static str> {
        vec!["Folder", "From"]
    }

    fn count(&self) -> usize {
        self.places.len()
    }

    fn line(&self, n: usize) -> Line {
        self.places.get(n).map(|(l, what)| Line { cells: vec![l.display(), what.clone()], ..Line::default() }).unwrap_or_default()
    }

    fn open(&self, n: usize, tell: &Tell) {
        if let Some((l, _)) = self.places.get(n) {
            self.set("folder", &written(l, &self.here));
            tell(News::Options);
        }
    }

    fn status(&self) -> String {
        if !self.failed.borrow().is_empty() {
            return self.failed.borrow().clone();
        }
        if self.items.len() == 1
            && let Some(p) = names::problem(self.dest().as_ref().unwrap_or(&self.here), &self.name.borrow())
        {
            return p.into();
        }
        match self.dest() {
            None if self.folder.borrow().trim().is_empty() => "Type a folder, or double-click one in the list.".into(),
            None => "This is no folder that ShellShip can open.".into(),
            Some(d) if self.is_move && d == self.here => "The files are in this folder already.".into(),
            Some(_) => String::new(),
        }
    }

    fn button(&self) -> (String, bool) {
        (if self.is_move { "Move" } else { "Copy" }.into(), !self.busy.get() && self.status().is_empty())
    }

    fn press(self: Rc<Self>, tell: Tell) {
        let Some(dest) = self.dest().filter(|_| !self.busy.replace(true)) else { return };
        tell(News::Changed);
        crate::exec::spawn_local(async move {
            let r = vfs::list(&dest).await;
            self.busy.set(false);
            match r {
                Ok(there) => {
                    let mut items = self.items.clone();
                    if let [one] = items.as_mut_slice() {
                        one.target_name = self.name.borrow().clone();
                    }
                    tell(News::Transfer { items, dest, taken: there.into_iter().map(|e| e.name).collect(), is_move: self.is_move });
                }
                Err(e) => {
                    *self.failed.borrow_mut() = e;
                    tell(News::Changed);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders() {
        let here = Location::Local("/home/me".into());
        let to = |t: &str| typed(t, &here).map(|l| l.encode()).map(|t| if cfg!(windows) { t.replace('\\', "/") } else { t });
        assert_eq!(to("/srv/www/"), Some("local|/srv/www".into()));
        assert_eq!(to("/"), Some("local|/".into()));
        assert_eq!(to("sub/dir"), Some("local|/home/me/sub/dir".into()));
        assert_eq!(to("sftp://me@web:22/a%20b"), Some("sftp|me@web|22|/a b".into()));
        assert_eq!((to(" "), to("http://x/y")), (None, None));
        assert!(to("~/x").unwrap().ends_with("/x"));
        let web = Location::decode("sftp|web||/srv").unwrap();
        assert_eq!(typed("/etc", &web), Location::decode("sftp|web||/etc"));
        let here = Location::Local(if cfg!(windows) { r"C:\me\a b" } else { "/me/a b" }.into());
        assert_eq!(typed(&written(&here, &web), &web), Some(here));
    }
}
