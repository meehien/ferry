//! Renaming several items at once: replace text (also with regular
//! expressions), change letters, number them and put in dates, with a preview
//! that names every problem before anything happens.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use shellship_core::transfer::fold;
use regex::{NoExpand, Regex, RegexBuilder};

use crate::fmt;
use crate::metadata::{self, Facts};
use crate::names;
use crate::options;
use crate::tool::{self, Line, Mark, News, Tell, Tool};
use crate::vfs::{FileEntry, Location};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Letters {
    #[default]
    Keep,
    Lower,
    Upper,
    /// The first of each word large.
    Words,
}

const LETTERS: [(Letters, &str, &str); 4] =
    [(Letters::Keep, "keep", "As they are"), (Letters::Lower, "lower", "lower case"), (Letters::Upper, "upper", "UPPER CASE"), (Letters::Words, "words", "First Letters Large")];

impl Letters {
    fn apply(self, s: &str) -> String {
        match self {
            Letters::Keep => s.into(),
            Letters::Lower => s.to_lowercase(),
            Letters::Upper => s.to_uppercase(),
            Letters::Words => {
                let mut inside = false;
                let mut out = String::with_capacity(s.len());
                for c in s.chars() {
                    let begins = !inside;
                    inside = c.is_alphanumeric() || c == '\'' && inside;
                    if begins { out.extend(c.to_uppercase()) } else { out.extend(c.to_lowercase()) }
                }
                out
            }
        }
    }
}

/// What to do with the names.
#[derive(Clone, Debug)]
pub struct Form {
    pub find: String,
    pub replace: String,
    /// `find` is a regular expression, and `$1` in `replace` its first group.
    pub regex: bool,
    pub any_case: bool,
    /// The endings change as well.
    pub endings: bool,
    pub letters: Letters,
    /// The new name; `{name}` is what the options above make of the old one.
    pub pattern: String,
    /// Of the numbers.
    pub first: u64,
}

impl Default for Form {
    fn default() -> Form {
        Form { find: String::new(), replace: String::new(), regex: false, any_case: false, endings: false, letters: Letters::Keep, pattern: "{name}".into(), first: 1 }
    }
}

/// What a pattern can have in it, for the list that adds one. `{n}`, `{time}`, `{year}`, `{month}` and `{day}` work too.
const FIELDS: [(&str, &str); 15] = [
    ("", "Choose…"), ("name", "Name"), ("nnn", "Number"), ("folder", "Folder"), ("date", "Date changed"), ("taken", "Date taken"), ("taken:%H-%M-%S", "Time taken"), ("camera", "Camera"),
    ("width", "Width"), ("height", "Height"), ("title", "Title"), ("artist", "Artist"), ("album", "Album"), ("track", "Track number"), ("date:%d.%m.%Y", "Date in another format"),
];
/// Those that are in the files themselves.
const INSIDE: [&str; 8] = ["taken", "camera", "width", "height", "title", "artist", "album", "track"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub old: String,
    pub new: String,
    pub problem: Option<&'static str>,
    /// The file has nothing for a field of the pattern: it keeps its name.
    pub lacks: Option<&'static str>,
}

#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub rows: Vec<Row>,
    /// What is wrong with the form itself.
    pub error: Option<String>,
}

impl Preview {
    fn changes(&self) -> usize {
        self.rows.iter().filter(|r| r.new != r.old).count()
    }

    pub fn ready(&self) -> bool {
        self.error.is_none() && self.changes() > 0 && self.rows.iter().all(|r| r.problem.is_none())
    }

    /// One line about it.
    pub fn status(&self) -> String {
        if let Some(e) = &self.error {
            return e.clone();
        }
        match (self.rows.iter().filter(|r| r.problem.is_some()).count(), self.changes()) {
            (0, 0) => "No name changes yet".into(),
            (0, n) => {
                let lacks = self.rows.iter().filter(|r| r.lacks.is_some()).count();
                let rest = if lacks > 0 { format!(". Without this information: {lacks}") } else { String::new() };
                format!("{n} of {} names change{rest}", self.rows.len())
            }
            (1, _) => "One name is not possible".into(),
            (n, _) => format!("{n} names are not possible"),
        }
    }

    fn pairs(&self) -> Vec<(String, String)> {
        self.rows.iter().filter(|r| r.new != r.old).map(|r| (r.old.clone(), r.new.clone())).collect()
    }
}

/// The new names of `files` in the folder `dir`, whose names are `taken`. `facts` are in the files, once they have been read.
pub fn preview(form: &Form, dir: &Location, files: &[FileEntry], facts: &[Facts], taken: &HashSet<String>) -> Preview {
    let keeps = |f: &FileEntry, lacks| Row { old: f.name.clone(), new: f.name.clone(), problem: None, lacks };
    let same = || files.iter().map(|f| keeps(f, None)).collect();
    let find = match RegexBuilder::new(&if form.regex { form.find.clone() } else { regex::escape(&form.find) }).case_insensitive(form.any_case).build() {
        Ok(r) => Some(r).filter(|_| !form.find.is_empty()),
        Err(e) => return Preview { rows: same(), error: Some(format!("The regular expression is not valid: {}", reason(&e))) },
    };
    let folder = dir.name();
    let mut rows = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        let (stem, ending) = if form.endings || f.is_dir { (f.name.as_str(), "") } else { split(&f.name) };
        let stem = form.letters.apply(&replaced(form, find.as_ref(), stem));
        let none = Facts::default();
        let of = Values { name: &stem, number: form.first.saturating_add(i as u64), mtime: f.mtime, folder: &folder, facts: facts.get(i).unwrap_or(&none), dir };
        match expand(&form.pattern, &of) {
            Ok(Ok(new)) => rows.push(Row { old: f.name.clone(), new: new + ending, problem: None, lacks: None }),
            Ok(Err(lacks)) => rows.push(keeps(f, Some(lacks))),
            Err(e) => return Preview { rows: same(), error: Some(e) },
        }
    }
    let folds = names::folds(dir);
    let old: HashSet<String> = files.iter().map(|f| key(&f.name, folds)).collect();
    let taken: HashSet<String> = taken.iter().map(|n| key(n, folds)).filter(|n| !old.contains(n)).collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for r in &rows {
        *count.entry(key(&r.new, folds)).or_default() += 1;
    }
    for r in &mut rows {
        r.problem = match r.new.as_str() {
            "" | "." | ".." => Some("There is no name left"),
            n if n.len() > 255 => Some("The name is too long"),
            n if count[&key(n, folds)] > 1 => Some("Another one gets the same name"),
            n if n != r.old && taken.contains(&key(n, folds)) => Some("This name is already taken"),
            // A name that stays is possible, whatever this computer thinks of it.
            n if n != r.old => names::problem(dir, n),
            _ => None,
        };
    }
    Preview { rows, error: None }
}

/// Two names with the same one can't be in a folder.
fn key(name: &str, folds: bool) -> String {
    if folds { fold(name) } else { name.into() }
}

/// The last line of a message, which has the reason.
fn reason(e: &regex::Error) -> String {
    let text = e.to_string();
    text.lines().last().unwrap_or_default().trim_start_matches("error: ").to_string()
}

fn replaced(form: &Form, find: Option<&Regex>, name: &str) -> String {
    match find {
        None => name.into(),
        Some(r) if form.regex => r.replace_all(name, form.replace.as_str()).into_owned(),
        Some(r) => r.replace_all(name, NoExpand(&form.replace)).into_owned(),
    }
}

/// The name and its ending with the dot. Two of an archive are one ending: `.tar.gz`.
pub fn split(name: &str) -> (&str, &str) {
    let Some(at) = name.rfind('.').filter(|at| *at > 0) else { return (name, "") };
    let at = name[..at].strip_suffix(".tar").filter(|s| !s.is_empty()).map_or(at, str::len);
    name.split_at(at)
}

/// What the fields of a pattern are for one file.
struct Values<'a> {
    name: &'a str,
    number: u64,
    mtime: Option<i64>,
    folder: &'a str,
    facts: &'a Facts,
    dir: &'a Location,
}

/// A field and its format, as in `{taken:%Y}`.
fn field(text: &str) -> (&str, Option<&str>) {
    text.split_once(':').map_or((text, None), |(f, format)| (f, Some(format)))
}

/// Has the pattern something that is in the files themselves?
fn looks_inside(pattern: &str) -> bool {
    pattern.split('{').skip(1).filter_map(|p| p.split_once('}')).any(|(f, _)| INSIDE.contains(&field(f).0))
}

/// Text from a file, which can have anything in it, as a part of a name.
fn part(dir: &Location, text: &str) -> String {
    let bad = |c: char| c == '/' || c.is_control();
    let plain = text.replace(bad, "-");
    if names::problem(dir, &plain).is_some() { plain.replace(['\\', ':', '*', '?', '"', '<', '>', '|'], "-") } else { plain }
}

/// The new name, or what the file lacks for it. An error is in the pattern.
fn expand(pattern: &str, of: &Values) -> Result<Result<String, &'static str>, String> {
    let mut out = String::new();
    let mut rest = pattern;
    let mut lacks = None;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let (text, after) = after.split_once('}').ok_or("A “{” in the new name has no “}”")?;
        let (field, format) = field(text);
        if format.is_some() && !["date", "taken"].contains(&field) {
            return Err(format!("“{{{field}}}” has no format"));
        }
        let format = format.unwrap_or("%Y-%m-%d");
        let date = |f: &str| of.mtime.map(|t| fmt::date_as(f, t)).unwrap_or_default();
        let mut inside = |value: Option<String>, name: &'static str| match value {
            Some(v) => out.push_str(&part(of.dir, &v)),
            None => lacks = lacks.or(Some(name)),
        };
        let f = of.facts;
        match field {
            "taken" => inside(f.taken.map(|t| fmt::date_as(format, t)), "no date of a photo or video"),
            "camera" => inside(f.camera.clone(), "no camera"),
            "width" => inside(f.size.map(|s| s.0.to_string()), "no width"),
            "height" => inside(f.size.map(|s| s.1.to_string()), "no height"),
            "title" => inside(f.title.clone(), "no title"),
            "artist" => inside(f.artist.clone(), "no artist"),
            "album" => inside(f.album.clone(), "no album"),
            "track" => inside(f.track.map(|n| format!("{n:02}")), "no track number"),
            "name" => out.push_str(of.name),
            "date" => out.push_str(&part(of.dir, &date(format))),
            "time" => out.push_str(&date("%H-%M-%S")),
            "year" => out.push_str(&date("%Y")),
            "month" => out.push_str(&date("%m")),
            "day" => out.push_str(&date("%d")),
            "folder" => out.push_str(of.folder),
            n if !n.is_empty() && n.bytes().all(|b| b == b'n') => out.push_str(&format!("{:0width$}", of.number, width = n.len())),
            other => return Err(format!("“{{{other}}}” is not known")),
        }
        rest = after;
    }
    Ok(lacks.map_or_else(|| Ok(out + rest), Err))
}

/// Rename as the preview shows. The result lists what could not be done.
pub async fn run(dir: &Location, preview: &Preview) -> Vec<String> {
    if !preview.ready() {
        return Vec::new();
    }
    // The folder may have changed since: nothing is replaced.
    let folds = names::folds(dir);
    let now: HashSet<String> = match crate::vfs::list(dir).await {
        Ok(l) => l.into_iter().map(|e| key(&e.name, folds)).collect(),
        Err(e) => return vec![e],
    };
    let pairs = preview.pairs();
    let old: HashSet<String> = pairs.iter().map(|p| key(&p.0, folds)).collect();
    if let Some((_, new)) = pairs.iter().find(|(_, new)| now.contains(&key(new, folds)) && !old.contains(&key(new, folds))) {
        return vec![format!("There is a “{new}” now. Nothing was renamed")];
    }
    let groups = groups(&pairs, folds);
    match dir {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || groups.iter().filter_map(|g| local(&p, g).err()).collect()).await
        }
        Location::Remote { server, .. } => {
            let conn = match crate::conn::get(server).await {
                Ok(c) => c,
                Err(e) => return vec![e],
            };
            let groups: Vec<Vec<(String, String, String)>> =
                groups.into_iter().map(|g| g.into_iter().map(|(a, b)| (dir.join(&a).path_string(), dir.join(&b).path_string(), a)).collect()).collect();
            crate::rt::run(async move {
                let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(32));
                let mut tasks = tokio::task::JoinSet::new();
                for g in groups {
                    let (conn, slots) = (conn.clone(), slots.clone());
                    tasks.spawn(async move {
                        let _slot = slots.acquire_owned().await;
                        for (i, (from, to, name)) in g.iter().enumerate() {
                            if let Err(e) = conn.session.rename(from, to).await {
                                // The one that made room gets its name back.
                                if i > 0 && is_temporary(&g[0].1) {
                                    let _ = conn.session.rename(&g[0].1, &g[0].0).await;
                                }
                                return Some(format!("“{name}”: {e:#}"));
                            }
                        }
                        None
                    });
                }
                tasks.join_all().await.into_iter().flatten().collect()
            })
            .await
        }
    }
}

fn local(dir: &std::path::Path, group: &[(String, String)]) -> Result<(), String> {
    for (i, (from, to)) in group.iter().enumerate() {
        if let Err(e) = std::fs::rename(dir.join(from), dir.join(to)) {
            if i > 0 && is_temporary(&group[0].1) {
                let _ = std::fs::rename(dir.join(&group[0].1), dir.join(&group[0].0));
            }
            return Err(format!("“{from}”: {e}"));
        }
    }
    Ok(())
}

/// The window.
pub struct Renames {
    dir: Location,
    files: Vec<FileEntry>,
    taken: HashSet<String>,
    form: RefCell<Form>,
    preview: RefCell<Preview>,
    busy: Cell<bool>,
    /// None: not read yet.
    facts: RefCell<Option<Vec<Facts>>>,
    reading: Cell<bool>,
    me: Weak<Renames>,
    tell: RefCell<Option<Tell>>,
}

impl Renames {
    /// `files` of the folder `dir`, in the order of their numbers.
    pub fn open(dir: &Location, files: Vec<FileEntry>, taken: HashSet<String>) -> Rc<dyn Tool> {
        let form = Form::default();
        let preview = preview(&form, dir, &files, &[], &taken);
        Rc::new_cyclic(|me| Renames {
            dir: dir.clone(), files, taken, form: RefCell::new(form), preview: RefCell::new(preview), busy: Cell::new(false), facts: RefCell::new(None), reading: Cell::new(false),
            me: me.clone(), tell: RefCell::new(None),
        })
    }

    fn look_again(&self) {
        let facts = self.facts.borrow();
        *self.preview.borrow_mut() = preview(&self.form.borrow(), &self.dir, &self.files, facts.as_deref().unwrap_or_default(), &self.taken);
    }

    /// Read the files, for a pattern with something that is in them.
    fn read(&self) {
        let Some(me) = self.me.upgrade().filter(|_| self.facts.borrow().is_none() && !self.reading.replace(true)) else { return };
        crate::exec::spawn_local(async move {
            let facts = metadata::of(&me.dir, &me.files).await;
            *me.facts.borrow_mut() = Some(facts);
            me.reading.set(false);
            me.look_again();
            me.tell(News::Changed);
        });
    }

    fn tell(&self, news: News) {
        let tell = self.tell.borrow().clone();
        if let Some(tell) = tell {
            tell(news);
        }
    }

    /// The names are not known until the files have been read.
    fn waits(&self) -> bool {
        self.reading.get() && looks_inside(&self.form.borrow().pattern)
    }
}

impl Tool for Renames {
    fn begin(self: Rc<Self>, tell: Tell) {
        *self.tell.borrow_mut() = Some(tell);
    }

    fn close(&self) {
        *self.tell.borrow_mut() = None;
    }

    fn title(&self) -> String {
        format!("Rename {} Items", self.files.len())
    }

    fn rows(&self) -> Vec<options::Row> {
        let f = self.form.borrow();
        vec![
            tool::text("find", "Find", "", "", &f.find),
            tool::text("replace", "Replace with", if f.regex { "$1 is the first group" } else { "" }, "", &f.replace),
            tool::switch("regex", "Regular expression", "", f.regex),
            tool::switch("any-case", "Ignore case", "", f.any_case),
            tool::switch("endings", "Include extensions", "", f.endings),
            tool::choice("letters", "Letters", "", &LETTERS, f.letters),
            tool::text("pattern", "New name", "", "{name}", &f.pattern),
            tool::row("add", "Add to the name", "", options::Shape::Choice(FIELDS.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()), ""),
            tool::row("first", "First number", "", options::Shape::Number { min: 0, max: 999_999, step: 1, unit: String::new(), zero: String::new() }, f.first.to_string()),
        ]
    }

    fn set(&self, id: &str, value: &str) {
        let mut f = self.form.borrow_mut();
        let on = value == "true";
        match id {
            "find" => f.find = value.into(),
            "replace" => f.replace = value.into(),
            "regex" => f.regex = on,
            "any-case" => f.any_case = on,
            "endings" => f.endings = on,
            "letters" => f.letters = tool::chosen(&LETTERS, value, f.letters),
            "pattern" => f.pattern = if value.is_empty() { "{name}".into() } else { value.into() },
            "first" => f.first = value.parse().unwrap_or(1),
            "add" if !value.is_empty() => {
                let space = if f.pattern.is_empty() { "" } else { " " };
                f.pattern = format!("{}{space}{{{value}}}", f.pattern);
                // After the list has closed.
                if let Some(me) = self.me.upgrade() {
                    crate::exec::spawn_local(async move { me.tell(News::Options) });
                }
            }
            _ => {}
        }
        let inside = looks_inside(&f.pattern);
        drop(f);
        if inside {
            self.read();
        }
        self.look_again();
    }

    fn columns(&self) -> Vec<&'static str> {
        vec!["Name", "New Name"]
    }

    fn count(&self) -> usize {
        self.files.len()
    }

    fn names(&self) -> usize {
        2
    }

    fn line(&self, n: usize) -> Line {
        let p = self.preview.borrow();
        let Some(r) = p.rows.get(n) else { return Line::default() };
        let mark = if r.problem.is_some() { Mark::Problem } else if r.new == r.old { Mark::Dim } else { Mark::None };
        let why = r.problem.or(r.lacks.filter(|_| !self.waits()));
        let new = why.map_or(r.new.clone(), |why| format!("{} ({why})", r.new));
        Line { cells: vec![r.old.clone(), new.trim_start().into()], mark, check: None, hint: r.problem.unwrap_or_default().into() }
    }

    fn status(&self) -> String {
        match () {
            _ if self.busy.get() => "Renaming…".into(),
            _ if self.waits() => "Reading the files…".into(),
            _ => self.preview.borrow().status(),
        }
    }

    fn button(&self) -> (String, bool) {
        ("Rename".into(), !self.busy.get() && !self.waits() && self.preview.borrow().ready())
    }

    fn press(self: Rc<Self>, tell: Tell) {
        if self.busy.replace(true) {
            return;
        }
        tell(News::Changed);
        crate::exec::spawn_local(async move {
            let preview = self.preview.borrow().clone();
            let errors = run(&self.dir, &preview).await;
            if !errors.is_empty() {
                tell(News::Failed(errors));
            }
            let first = preview.rows.first().map(|r| r.new.clone());
            tell(News::Done(self.dir.clone(), first));
        });
    }
}

const TEMPORARY: &str = ".shellship-rename-";

fn is_temporary(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|n| n.starts_with(TEMPORARY))
}

/// The order in which nothing takes a name that is still in use: what makes
/// room comes first. The members of a group need each other, so that a group
/// ends with its first failure. In a circle (a to b, b to a) one waits under a
/// temporary name, which is the first step of its group then.
fn groups(pairs: &[(String, String)], folds: bool) -> Vec<Vec<(String, String)>> {
    let to: HashMap<String, &str> = pairs.iter().map(|(a, b)| (key(a, folds), b.as_str())).collect();
    let from: HashMap<String, &str> = pairs.iter().map(|(a, b)| (key(b, folds), a.as_str())).collect();
    let mut done = HashSet::new();
    let mut out = Vec::new();
    // First those at the end of a row: nobody has the name that they get.
    let last = pairs.iter().filter(|(_, new)| !to.contains_key(&key(new, folds)));
    for (old, _) in last.chain(pairs) {
        let mut group = Vec::new();
        let mut at = Some(old.as_str());
        while let Some(old) = at.filter(|o| done.insert(*o)) {
            group.push((old.to_string(), to[&key(old, folds)].to_string()));
            at = from.get(&key(old, folds)).copied();
        }
        if at.is_some() && !group.is_empty() {
            // Back at the first one, whose new name is the old one of the last.
            let temporary = format!("{TEMPORARY}{:016x}", shellship_core::random());
            let (first, target) = std::mem::replace(&mut group[0], (old.clone(), temporary.clone()));
            debug_assert_eq!(first, *old);
            group.push((temporary, target));
        }
        if !group.is_empty() {
            out.push(group);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<FileEntry> {
        names.iter().map(|n| FileEntry { name: n.trim_end_matches('/').into(), is_dir: n.ends_with('/'), mtime: Some(1_000_000_000), ..FileEntry::default() }).collect()
    }

    fn new(form: &Form, names: &[&str]) -> Vec<String> {
        let p = preview(form, &Location::Local("/srv/photos".into()), &files(names), &[], &HashSet::new());
        assert_eq!(p.error, None);
        p.rows.into_iter().map(|r| r.new).collect()
    }

    #[test]
    fn names() {
        let f = Form::default;
        assert_eq!(new(&Form { find: "a.b".into(), replace: "$1".into(), ..f() }, &["a.b.txt", "aXb.txt"]), ["$1.txt", "aXb.txt"]);
        assert_eq!(new(&Form { find: "IMG".into(), replace: "x".into(), any_case: true, ..f() }, &["img_1.img"]), ["x_1.img"]);
        assert_eq!(new(&Form { find: r"(\d+)-(\w+)".into(), replace: "${2}_$1".into(), regex: true, ..f() }, &["12-ab.txt"]), ["ab_12.txt"]);
        assert_eq!(new(&Form { find: "jpeg".into(), replace: "jpg".into(), endings: true, ..f() }, &["a.jpeg"]), ["a.jpg"]);
        assert_eq!(new(&Form { letters: Letters::Words, ..f() }, &["it's a öl.TXT", "sub.d/"]), ["It's A Öl.TXT", "Sub.D"]);
        assert_eq!(new(&Form { letters: Letters::Upper, ..f() }, &["a.tar.gz", ".bashrc"]), ["A.tar.gz", ".BASHRC"]);
        assert_eq!(new(&Form { pattern: "{folder} {nnn} {year}-{month} {name}".into(), first: 9, ..f() }, &["{n}.a", "b"]), ["photos 009 2001-09 {n}.a", "photos 010 2001-09 b"]);
    }

    #[test]
    fn what_is_in_the_files() {
        let facts = Facts { taken: Some(1_000_000_000), camera: Some("X 100".into()), size: Some((640, 480)), title: Some("AC/DC: Öl?".into()), track: Some(7), ..Facts::default() };
        let look = |pattern: &str| {
            let form = Form { pattern: pattern.into(), ..Form::default() };
            preview(&form, &Location::Local("/d".into()), &files(&["a.jpg", "b.jpg"]), &[facts.clone(), Facts::default()], &HashSet::new())
        };
        let of = |pattern: &str| look(pattern).rows.remove(0).new;
        assert_eq!(of("{taken:%Y} {camera} {width}x{height}"), "2001 X 100 640x480.jpg");
        assert_eq!(of("{track} {title}"), if cfg!(windows) { "07 AC-DC- Öl-.jpg" } else { "07 AC-DC: Öl?.jpg" });
        assert_eq!(of("{date:%Y}/x"), "2001/x.jpg");
        // One without it keeps its name, and does not stop the others.
        let p = look("{taken}");
        assert_eq!((p.rows[1].new.as_str(), p.rows[1].lacks.is_some(), p.ready()), ("b.jpg", true, true));
        assert_eq!(p.status(), "1 of 2 names change. Without this information: 1");
        assert!(look("{name:x}").error.is_some() && look("{taken").error.is_some());
        assert!(looks_inside("{name} {taken:%Y}") && !looks_inside("{name} taken {date}"));
        assert!(FIELDS.iter().skip(1).all(|(f, _)| look(&format!("{{{f}}}")).error.is_none()));
    }

    #[test]
    fn problems() {
        let dir = Location::Local("/d".into());
        let taken: HashSet<String> = ["a", "b", "c"].map(String::from).into();
        let look = |f: Form| preview(&f, &dir, &files(&["a", "b"]), &[], &taken);
        let of = |f: Form| look(f).rows.into_iter().map(|r| r.problem.is_some()).collect::<Vec<_>>();
        assert_eq!(of(Form { pattern: "x".into(), ..Form::default() }), [true, true]);
        assert_eq!(of(Form { find: "a".into(), replace: "c".into(), ..Form::default() }), [true, false]);
        assert_eq!(of(Form { find: "b".into(), ..Form::default() }), [false, true]);
        assert_eq!(of(Form { pattern: "{name}/{n}".into(), ..Form::default() }), [true, true]);
        assert!(look(Form { find: "(".into(), regex: true, ..Form::default() }).error.unwrap().contains("unclosed group"));
        assert!(look(Form { pattern: "{what}".into(), ..Form::default() }).error.unwrap().contains("{what}"));
        assert!(look(Form { pattern: "{name".into(), ..Form::default() }).error.is_some());
        let p = look(Form::default());
        assert!(!p.ready() && p.status() == "No name changes yet");
        // A name that becomes free is not taken.
        assert!(look(Form { find: "^b$|^a$".into(), regex: true, replace: "{}".into(), ..Form::default() }).rows[0].problem.is_some());
    }

    #[test]
    fn in_a_folder() {
        let dir = std::env::temp_dir().join(format!("shellship-renames-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let read = || {
            let mut all: Vec<(String, String)> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| (e.file_name().into_string().unwrap(), std::fs::read_to_string(e.path()).unwrap())).collect();
            all.sort();
            all.into_iter().map(|(n, t)| format!("{n}={t}")).collect::<Vec<_>>().join(" ")
        };
        for n in ["1", "2", "3", "a", "b", "c", "x"] {
            std::fs::write(dir.join(n), n).unwrap();
        }
        // A row, a circle of three, and one alone.
        let pairs = [("1", "2"), ("2", "3"), ("3", "4"), ("a", "b"), ("b", "c"), ("c", "a"), ("x", "y")].map(|(a, b)| (a.to_string(), b.to_string()));
        let all = groups(&pairs, false);
        assert_eq!(all.iter().map(Vec::len).sum::<usize>(), 8);
        for g in &all {
            local(&dir, g).unwrap();
        }
        assert_eq!(read(), "2=1 3=2 4=3 a=c b=a c=b y=x");
        // A failure in a circle leaves everything as it was, or renamed.
        let circle = groups(&[("a", "b"), ("b", "gone/c"), ("gone/c", "a")].map(|(a, b)| (a.to_string(), b.to_string())), false);
        assert!(local(&dir, &circle[0]).is_err());
        assert_eq!(read().split(' ').count(), 7);
        assert!(!read().contains(TEMPORARY));
        // Where “A” is “a” a name can change its letters, and take one that becomes free.
        for g in groups(&[("a", "A"), ("b", "X"), ("x", "y")].map(|(a, b)| (a.to_string(), b.to_string())), true) {
            assert!(g[0].0 != "b" && (g[0].0 != "x" || g[1].0 == "b"), "{g:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
