//! Which files a copy takes, and what they get at the target: from the
//! settings, from a connection's own values, or for one copy ("Copy With
//! Options"). A move takes everything, because it deletes what it came from.

use std::collections::BTreeMap;

use shellship_core::rules::{Masks, Replace, Rules};

use crate::fileops::Resolve;
use crate::jobs::Item;
use crate::options::{self, Row, Shape};
use crate::vfs::{Location, Server};

/// The options, in the order shown.
pub(crate) const IDS: [&str; 8] = ["leave-out", "copy-hidden", "copy-empty", "folder-times", "upload-file-mode", "upload-folder-mode", "safe-names", "verify-copies"];

/// Their values in the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copying {
    pub leave_out: String,
    pub hidden: bool,
    pub empty: bool,
    pub folder_times: bool,
    /// "same", or an octal number.
    pub file_mode: String,
    pub folder_mode: String,
    pub safe_names: bool,
    pub verify: bool,
}

impl Default for Copying {
    fn default() -> Copying {
        Copying { leave_out: String::new(), hidden: true, empty: true, folder_times: false, file_mode: "same".into(), folder_mode: "same".into(), safe_names: cfg!(windows), verify: false }
    }
}

/// From where to where.
struct Way {
    /// The server whose values count.
    server: Option<Server>,
    upload: bool,
    download: bool,
}

impl Way {
    fn new(src: Option<&Server>, dest: &Location) -> Way {
        let to = dest.server();
        Way { server: to.or(src).cloned(), upload: to.is_some() && to != src, download: to.is_none() && src.is_some() }
    }

    fn has(&self, id: &str) -> bool {
        match id {
            "upload-file-mode" | "upload-folder-mode" => self.upload,
            "safe-names" => self.download,
            _ => true,
        }
    }

    fn value(&self, id: &str) -> String {
        match &self.server {
            Some(s) => options::for_server(&s.label(), id),
            None => options::get(id).unwrap_or_default(),
        }
    }

    fn rules(&self, value: impl Fn(&str) -> String) -> Rules {
        let on = |id| self.has(id) && value(id) == "true";
        let mode = |id| Some(value(id)).filter(|_| self.has(id)).and_then(|v| u32::from_str_radix(&v, 8).ok());
        Rules {
            masks: Masks::parse(&value("leave-out")),
            hidden: on("copy-hidden"),
            empty_folders: on("copy-empty"),
            replace: Replace::All,
            file_mode: mode("upload-file-mode"),
            folder_mode: mode("upload-folder-mode"),
            folder_times: on("folder-times"),
            safe_names: on("safe-names"),
            verify: on("verify-copies"),
        }
    }
}

/// The rules of the settings for a copy into `dest`.
pub fn normal(src: Option<&Server>, dest: &Location) -> Rules {
    let way = Way::new(src, dest);
    way.rules(|id| way.value(id))
}

/// The same, with nothing left out.
pub(crate) fn everything(r: Rules) -> Rules {
    Rules { masks: Masks::default(), hidden: true, empty_folders: true, ..r }
}

const EXISTING: [(&str, &str); 6] = [
    ("ask", "Ask"), ("replace", "Replace them"), ("older", "Replace older ones"), ("different", "Replace different ones"), ("skip", "Skip them"), ("keep", "Keep both"),
];

/// The options of one copy.
pub struct Form {
    way: Way,
    title: String,
    /// What the user changed.
    values: BTreeMap<String, String>,
}

impl Form {
    pub fn new(items: &[Item], dest: &Location) -> Form {
        let what = match items {
            [one] => format!("“{}”", one.target_name),
            many => format!("{} Items", many.len()),
        };
        Form { way: Way::new(items.first().and_then(|i| i.src.server()), dest), title: format!("Copy {what} to “{}”", dest.name()), values: BTreeMap::new() }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    fn value(&self, id: &str) -> String {
        self.values.get(id).cloned().unwrap_or_else(|| if id == "existing" { "ask".into() } else { self.way.value(id) })
    }

    pub fn rows(&self) -> Vec<Row> {
        std::iter::once("existing").chain(IDS).filter_map(|id| self.row_of(id)).collect()
    }

    pub fn row_of(&self, id: &str) -> Option<Row> {
        let row = if id == "existing" {
            Row {
                id: id.into(),
                page: String::new(),
                section: String::new(),
                title: "Files that exist there".into(),
                help: "Older and different ones are found by their time and size".into(),
                kind: Shape::Choice(EXISTING.map(|(v, l)| (v.to_string(), l.to_string())).into()),
                value: String::new(),
                changed: false,
                enabled: true,
            }
        } else {
            options::row_of(id).filter(|_| IDS.contains(&id) && self.way.has(id))?
        };
        Some(Row { value: self.value(id), changed: self.values.contains_key(id), section: String::new(), ..row })
    }

    /// An empty value goes back to the one from the settings.
    pub fn set(&mut self, id: &str, value: &str) {
        self.values.remove(id);
        let possible = if id == "existing" { EXISTING.iter().any(|(v, _)| *v == value) } else { options::possible(id, value) };
        // A text can be empty for this copy alone.
        let given = !value.is_empty() || id == "leave-out";
        if given && possible && value != self.value(id) {
            self.values.insert(id.into(), value.into());
        }
    }

    pub fn rules(&self) -> Rules {
        self.way.rules(|id| self.value(id))
    }

    /// None: ask when there are any.
    pub(crate) fn existing(&self) -> Option<Resolve> {
        match self.value("existing").as_str() {
            "replace" => Some(Resolve::Replace),
            "older" => Some(Resolve::Older),
            "different" => Some(Resolve::Different),
            "skip" => Some(Resolve::Skip),
            "keep" => Some(Resolve::KeepBoth),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_copy() {
        crate::options::tests::in_a_file(|_| {
            let server = Server::new("box");
            let there = Location::Remote { server: server.clone(), path: "/srv".into() };
            let here = Location::Local("/tmp".into());
            assert!(normal(None, &there).plain() && normal(Some(&server), &here).plain());
            options::set("leave-out", "*.log; .git/").unwrap();
            options::set("upload-file-mode", "644").unwrap();
            let r = normal(None, &there);
            assert!(r.leaves_out(std::path::Path::new("x.log"), false) && r.file_mode == Some(0o644));
            assert_eq!(normal(Some(&server), &here).file_mode, None);
            // On one server the copies stay as they are.
            assert_eq!(normal(Some(&server), &there).file_mode, None);
            assert!(everything(r).masks.is_empty());

            let item = Item { src: Location::Local("/tmp/a".into()), is_dir: true, size: 0, target_name: "a".into() };
            let mut f = Form::new(&[item], &there);
            assert_eq!(f.title(), "Copy “a” to “srv”");
            let ids: Vec<String> = f.rows().into_iter().map(|r| r.id).collect();
            assert_eq!(ids, ["existing", "leave-out", "copy-hidden", "copy-empty", "folder-times", "upload-file-mode", "upload-folder-mode", "verify-copies"]);
            assert_eq!(f.existing(), None);
            for (id, v) in [("existing", "older"), ("leave-out", ""), ("copy-hidden", "false"), ("upload-file-mode", "nonsense")] {
                f.set(id, v);
            }
            let r = f.rules();
            assert!(r.masks.is_empty() && !r.hidden && r.file_mode == Some(0o644) && f.existing() == Some(Resolve::Older));
            assert!(f.row_of("copy-hidden").unwrap().changed && !f.row_of("copy-empty").unwrap().changed);
            f.set("copy-hidden", "");
            assert!(f.rules().hidden);
            // Nothing of it goes to the settings.
            assert_eq!(options::get("leave-out").unwrap(), "*.log; .git/");
        });
    }
}
