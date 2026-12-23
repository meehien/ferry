//! Syncs and searches that have a name, to run them again later.

use std::collections::BTreeMap;
use std::rc::Rc;

use shellship_core::sync::Mode;

use crate::finder::Finder;
use crate::settings::{self, Change};
use crate::sync::{Plan, Sync};
use crate::tool::{Line, Mark, News, Tell, Tool};
use crate::vfs::Location;

/// Its values, with "kind" and "name" among them.
pub type Values = BTreeMap<String, String>;

pub fn all() -> Vec<Values> {
    settings::peek(|s| s.saved.clone())
}

pub fn get(name: &str) -> Option<Values> {
    settings::peek(|s| s.saved.iter().find(|v| v.get("name").is_some_and(|n| n == name)).cloned())
}

/// Instead of the one with the same name, if there is one.
pub fn put(name: &str, kind: &str, mut v: Values) {
    crate::keeping::forget(name);
    v.insert("name".into(), name.into());
    v.insert("kind".into(), kind.into());
    settings::update(Change::Session, |s| match s.saved.iter_mut().find(|o| o.get("name").is_some_and(|n| n == name)) {
        Some(old) => {
            // It is kept in sync as before.
            if let Some(keep) = old.get("keep").filter(|_| kind == "sync") {
                v.insert("keep".into(), keep.clone());
            }
            *old = v;
        }
        None => s.saved.push(v),
    });
    crate::keeping::start_all();
}

pub(crate) fn change(name: &str, f: impl FnOnce(&mut Values)) {
    settings::update(Change::Session, |s| {
        if let Some(v) = s.saved.iter_mut().find(|v| v.get("name").is_some_and(|n| n == name)) {
            f(v);
        }
    });
}

/// `name`, or with a number when there is one with that name.
pub(crate) fn free_name(name: &str) -> String {
    let used = |n: &str| get(n).is_some();
    std::iter::once(name.to_string()).chain((2..).map(|n| format!("{name} {n}"))).find(|n| !used(n)).expect("numbers have no end")
}

/// The window with all of them.
pub struct Saved(std::cell::RefCell<String>);

impl Saved {
    pub fn open() -> Rc<dyn Tool> {
        Rc::new(Saved(Default::default()))
    }

    fn tool(v: &Values) -> Option<Rc<dyn Tool>> {
        let name = v.get("name")?;
        if v.get("kind")? == "sync" { Some(Sync::saved(name, Plan::read(v)?)) } else { Finder::saved(name, v) }
    }
}

fn is_sync(v: &Values) -> bool {
    v.get("kind").is_some_and(|k| k == "sync")
}

fn name(v: &Values) -> String {
    v.get("name").cloned().unwrap_or_default()
}

impl Tool for Saved {
    fn title(&self) -> String {
        "Saved Syncs and Searches".into()
    }

    fn window(&self) -> &'static str {
        "saved"
    }

    fn rows(&self) -> Vec<crate::options::Row> {
        Vec::new()
    }

    fn set(&self, _id: &str, _value: &str) {}

    fn columns(&self) -> Vec<&'static str> {
        vec!["Name", "From", "To", "State"]
    }

    fn count(&self) -> usize {
        settings::peek(|s| s.saved.len())
    }

    fn line(&self, n: usize) -> Line {
        let Some(v) = all().into_iter().nth(n) else { return Line::default() };
        let place = |id: &str| v.get(id).and_then(|l| Location::decode(l)).map(|l| l.display()).unwrap_or_default();
        let (from, to, state, wrong) = if is_sync(&v) {
            let mode = Plan::read(&v).map(|p| p.opts.mode);
            let kind = if mode == Some(Mode::Both) { "Sync both ways" } else { "Sync" };
            let (state, wrong) = crate::keeping::state(&name(&v)).unwrap_or((kind.into(), false));
            let (from, to) = if mode == Some(Mode::ToLeft) { ("right", "left") } else { ("left", "right") };
            (place(from), place(to), state, wrong)
        } else {
            (place("folder"), String::new(), "Search".into(), false)
        };
        Line { hint: [from.as_str(), &to, &state].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("\n"), cells: vec![name(&v), from, to, state], mark: if wrong { Mark::Problem } else { Mark::None }, check: None }
    }

    fn open(&self, n: usize, tell: &Tell) {
        if let Some(t) = all().get(n).and_then(Saved::tool) {
            tell(News::Replace(t));
        }
    }

    fn status(&self) -> String {
        if self.count() == 0 { "Nothing saved yet".into() } else { String::new() }
    }

    fn button(&self) -> (String, bool) {
        (String::new(), false)
    }

    fn buttons(&self) -> Vec<(&'static str, &'static str, bool)> {
        [("open", "Open"), ("rename", "Rename…"), ("delete", "Delete")].map(|(id, text)| (id, text, self.count() > 0)).into()
    }

    fn menu(&self, lines: &[usize]) -> Vec<(&'static str, &'static str)> {
        let all = all();
        let [one] = lines else { return Vec::new() };
        let Some(v) = all.get(*one) else { return Vec::new() };
        let mut out = vec![("open", "Open")];
        if crate::keeping::state(&name(v)).is_some() {
            out.push(("again", "Compare Now"));
            out.push(("stop", "Stop Keeping in Sync"));
        } else if Plan::read(v).is_some_and(|p| is_sync(v) && crate::keeping::problem(&p).is_none()) {
            out.push(("keep", "Keep in Sync"));
        }
        out.extend([("rename", "Rename…"), ("delete", "Delete")]);
        out
    }

    fn act(self: Rc<Self>, id: &str, lines: &[usize], tell: &Tell) {
        let Some(n) = lines.first().copied() else { return };
        let Some(of) = all().get(n).map(name) else { return };
        match id {
            "open" => return self.open(n, tell),
            "keep" | "stop" => crate::keeping::keep(&of, id == "keep"),
            "again" => crate::keeping::again(&of),
            "rename" => {
                *self.0.borrow_mut() = of.clone();
                return tell(News::Ask { title: "Rename".into(), value: of });
            }
            "delete" => {
                crate::keeping::forget(&of);
                settings::update(Change::Session, |s| s.saved.retain(|v| name(v) != of));
            }
            _ => {}
        }
        tell(News::Changed);
    }

    fn answered(self: Rc<Self>, text: &str, tell: &Tell) {
        let old = self.0.take();
        if old != text {
            let new = free_name(text);
            crate::keeping::forget(&old);
            change(&old, |v| {
                v.insert("name".into(), new);
            });
            crate::keeping::start_all();
        }
        tell(News::Changed);
    }

    fn begin(self: Rc<Self>, tell: Tell) {
        let me = Rc::downgrade(&self);
        crate::jobs::listen(move || {
            tell(News::Changed);
            me.upgrade().is_some()
        });
    }

    fn press(self: Rc<Self>, _tell: Tell) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list() {
        crate::options::tests::in_a_file(|_| {
            let plan = Plan::new(&Location::Local("/a".into()), &Location::decode("sftp|h||/srv").unwrap());
            put("site", "sync", plan.write());
            put("logs", "search", [("folder".to_string(), "local|/var/log".to_string()), ("names".into(), "*.log".into())].into());
            assert_eq!((free_name("site").as_str(), free_name("x").as_str()), ("site 2", "x"));
            let w = Rc::new(Saved(Default::default()));
            assert_eq!((w.count(), w.line(0).cells, w.line(1).cells), (2, ["site", "/a", "h:/srv", "Sync"].map(String::from).to_vec(), ["logs", "/var/log", "", "Search"].map(String::from).to_vec()));
            assert_eq!(w.menu(&[0]).iter().map(|m| m.0).collect::<Vec<_>>(), ["open", "keep", "rename", "delete"]);
            assert_eq!(w.menu(&[1]).iter().map(|m| m.0).collect::<Vec<_>>(), ["open", "rename", "delete"]);
            let opened: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
            let o = opened.clone();
            let tell: Tell = Rc::new(move |n| match n {
                News::Replace(t) => o.borrow_mut().push(t.title()),
                News::Ask { value, .. } => o.borrow_mut().push(value),
                _ => {}
            });
            w.open(0, &tell);
            w.open(1, &tell);
            w.clone().act("rename", &[1], &tell);
            assert_eq!(*opened.borrow(), ["Compare and Sync", "Find in “log”", "logs"]);
            w.clone().answered("site", &tell);
            assert_eq!(w.line(1).cells[0], "site 2");
            w.clone().act("delete", &[0], &tell);
            assert_eq!((w.count(), get("site").is_none()), (1, true));
        });
    }
}
