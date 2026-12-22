//! The window for a symbolic link: a new one, or where one leads.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use crate::fileops;
use crate::options::Row;
use crate::tool::{self, News, Tell, Tool};
use crate::vfs::Location;

pub struct Link {
    dir: Location,
    /// The name of the link that is changed.
    old: Option<String>,
    taken: HashSet<String>,
    name: RefCell<String>,
    target: RefCell<String>,
    before: String,
    busy: Cell<bool>,
    failed: RefCell<String>,
}

impl Link {
    /// A new link in `dir`. `to`: the item that it leads to, if one is chosen.
    pub fn new(dir: &Location, to: Option<&Location>, taken: HashSet<String>) -> Rc<dyn Tool> {
        let to = to.filter(|t| t.server() == dir.server());
        // In the same folder the name alone is enough, and stays right when the folder moves.
        let target = to.map(|t| if t.parent().as_ref() == Some(dir) { t.name() } else { t.path_string() }).unwrap_or_default();
        let name = to.map(|t| t.name()).unwrap_or_else(|| "New Link".into());
        let name = if taken.contains(&name) { crate::jobs::keep_both_name(&name, &taken) } else { name };
        Self::with(dir, None, taken, name, target)
    }

    /// The link `name` of the folder `dir`, which leads to `target`.
    pub fn change(dir: &Location, name: &str, target: String) -> Rc<dyn Tool> {
        Self::with(dir, Some(name.into()), HashSet::new(), name.into(), target)
    }

    fn with(dir: &Location, old: Option<String>, taken: HashSet<String>, name: String, target: String) -> Rc<dyn Tool> {
        Rc::new(Link { dir: dir.clone(), old, taken, name: RefCell::new(name), target: RefCell::new(target.clone()), before: target, busy: Cell::new(false), failed: RefCell::default() })
    }
}

impl Tool for Link {
    fn title(&self) -> String {
        self.old.as_ref().map_or("New Symbolic Link".into(), |o| format!("Target of “{o}”"))
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![tool::text("target", "Leads to", "A path, or one from the folder of the link on", "", &self.target.borrow())];
        if self.old.is_none() {
            rows.push(tool::text("name", "Name", "", "", &self.name.borrow()));
        }
        rows
    }

    fn set(&self, id: &str, value: &str) {
        self.failed.borrow_mut().clear();
        *if id == "name" { &self.name } else { &self.target }.borrow_mut() = value.into();
    }

    fn status(&self) -> String {
        if !self.failed.borrow().is_empty() {
            return self.failed.borrow().clone();
        }
        let problem = fileops::name_problem(&self.name.borrow(), "", false, &self.taken).filter(|_| self.old.is_none());
        problem.unwrap_or_default().into()
    }

    fn button(&self) -> (String, bool) {
        let possible = !self.busy.get() && self.status().is_empty() && !self.target.borrow().is_empty() && (self.old.is_none() || *self.target.borrow() != self.before);
        (if self.old.is_some() { "Change" } else { "Create" }.into(), possible)
    }

    fn press(self: Rc<Self>, tell: Tell) {
        if self.busy.replace(true) {
            return;
        }
        crate::exec::spawn_local(async move {
            let (name, target) = (self.name.borrow().clone(), self.target.borrow().clone());
            let r = fileops::make_link(&self.dir.join(&name), &target, self.old.is_some()).await;
            self.busy.set(false);
            match r {
                Ok(()) => tell(News::Done(self.dir.clone(), Some(name))),
                Err(e) => {
                    *self.failed.borrow_mut() = e;
                    tell(News::Changed);
                }
            }
        });
    }
}
