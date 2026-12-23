//! The Find window: files in a folder and everything in it, on this computer
//! or on a server.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use shellship_core::find::{self, Found, Query, What};
use shellship_core::transfer::Progress;

use crate::fmt;
use crate::options::Row;
use crate::saved::{self, Values};
use crate::tool::{self, Line, News, Tell, Tool};
use crate::vfs::Location;

/// The table does not get longer than this.
const MOST: usize = 50_000;

const WHAT: [(What, &str, &str); 3] = [(What::All, "all", "Files and folders"), (What::Files, "files", "Files"), (What::Folders, "folders", "Folders")];

#[derive(Default)]
struct Form {
    names: String,
    text: String,
    any_case: bool,
    what: What,
    size: String,
    time: String,
    hidden: bool,
}

#[derive(Clone, Default)]
enum State {
    #[default]
    New,
    Runs,
    /// The files are read over the network.
    Reads,
    Done { unread: u64, stopped: bool },
    Failed(String),
}

pub struct Finder {
    dir: Location,
    form: RefCell<Form>,
    found: RefCell<Vec<Found>>,
    more: Cell<usize>,
    state: RefCell<State>,
    progress: RefCell<Arc<Progress>>,
    /// Counts the searches: what an older one finds is dropped.
    turn: Cell<u64>,
    /// Its name, when it is saved.
    name: RefCell<String>,
    at_once: bool,
}

impl Finder {
    pub fn open(dir: &Location) -> Rc<dyn Tool> {
        let form = Form { any_case: true, hidden: crate::settings::get().view.show_hidden, ..Form::default() };
        Rc::new(Finder::new(dir, form, "", false))
    }

    /// Looks for this name as soon as its window opens.
    pub fn named(dir: &Location, name: &str) -> Rc<dyn Tool> {
        let form = Form { names: name.into(), any_case: true, hidden: crate::settings::get().view.show_hidden, ..Form::default() };
        Rc::new(Finder::new(dir, form, "", true))
    }

    /// It begins when its window opens.
    pub(crate) fn saved(name: &str, v: &Values) -> Option<Rc<dyn Tool>> {
        let f = Finder::new(&Location::decode(v.get("folder")?)?, Form::default(), name, true);
        v.iter().for_each(|(id, value)| f.set(id, value));
        Some(Rc::new(f))
    }

    fn new(dir: &Location, form: Form, name: &str, at_once: bool) -> Finder {
        Finder {
            dir: dir.clone(),
            form: RefCell::new(form),
            found: RefCell::default(),
            more: Cell::new(0),
            state: RefCell::default(),
            progress: RefCell::default(),
            turn: Cell::new(0),
            name: RefCell::new(name.into()),
            at_once,
        }
    }

    fn runs(&self) -> bool {
        matches!(*self.state.borrow(), State::Runs | State::Reads)
    }

    fn query(&self) -> Result<Query, String> {
        let f = self.form.borrow();
        let size = range(&f.size, size_of)?;
        let now = fmt::now_secs();
        // "7 days" is since then; the end of a day is in "<" as well.
        let time = match days(&f.time) {
            Some(n) => (Some(now - n * 86_400), None),
            None => range(&f.time, |t| fmt::day(t).ok_or_else(|| format!("“{t}” is not a date such as 2026-01-31")))?,
        };
        let time = (time.0, time.1.map(|t| t + 86_399));
        Ok(Query { what: f.what, size, time, text: f.text.clone(), any_case: f.any_case, hidden: f.hidden, ..Query::default() }.with_names(&f.names))
    }

    /// The folder of a result, from the one that is searched on.
    fn place(&self, f: &Found) -> String {
        let folder = self.dir.at(&f.path).parent().map(|p| p.path_string()).unwrap_or_default();
        Path::new(&folder).strip_prefix(self.dir.path_string()).map_or(folder.clone(), |p| p.to_string_lossy().into_owned())
    }
}

/// "30 days", "1 day", "2 weeks".
fn days(text: &str) -> Option<i64> {
    let text = text.trim().to_lowercase();
    let digits = text.find(|c: char| !c.is_ascii_digit())?;
    let n: i64 = text[..digits].parse().ok().filter(|n| *n < 100_000)?;
    match text[digits..].trim() {
        "d" | "day" | "days" => Some(n),
        "w" | "week" | "weeks" => Some(n * 7),
        "month" | "months" => Some(n * 30),
        "y" | "year" | "years" => Some(n * 365),
        _ => None,
    }
}

/// "10", "10 KB", "1.5M". The units are those of this computer: 1000 or 1024.
fn size_of(text: &str) -> Result<i64, String> {
    let wrong = || format!("“{text}” is not a size such as 10 MB");
    let at = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let n: f64 = text[..at].parse().map_err(|_| wrong())?;
    let unit = text[at..].trim().to_uppercase();
    let base: f64 = if unit.contains('I') || fmt::binary_sizes() { 1024.0 } else { 1000.0 };
    let power = match unit.chars().next() {
        None | Some('B') => 0,
        Some('K') => 1,
        Some('M') => 2,
        Some('G') => 3,
        Some('T') => 4,
        _ => return Err(wrong()),
    };
    if !matches!(unit.get(1..).unwrap_or_default(), "" | "B" | "IB") {
        return Err(wrong());
    }
    Ok((n * base.powi(power)) as i64)
}

/// "> a", "< b" or "a - b", and "a" alone as "> a".
fn range<T: TryFrom<i64>>(text: &str, read: impl Fn(&str) -> Result<i64, String>) -> Result<(Option<T>, Option<T>), String> {
    let text = text.trim();
    let one = |t: &str| read(t.trim()).map(|v| T::try_from(v).ok());
    if text.is_empty() {
        Ok((None, None))
    } else if let Some(t) = text.strip_prefix('<') {
        Ok((None, one(t.trim_start_matches('='))?))
    } else if let Some((a, b)) = text.split_once(" - ").or_else(|| text.split_once("..")) {
        Ok((one(a)?, one(b)?))
    } else {
        Ok((one(text.trim_start_matches(['>', '=']))?, None))
    }
}

impl Tool for Finder {
    fn title(&self) -> String {
        format!("Find in “{}”", self.dir.name())
    }

    fn rows(&self) -> Vec<Row> {
        let f = self.form.borrow();
        let mut case = tool::switch("any-case", "Ignore case", "", f.any_case);
        case.enabled = !f.text.is_empty();
        vec![
            tool::text("names", "Name", "", "*.log; notes", &f.names),
            tool::text("text", "Text in the files", "", "", &f.text),
            case,
            tool::choice("what", "Find", "", &WHAT, f.what),
            tool::text("size", "Size", "", "> 10 MB, or 1 MB - 5 MB", &f.size),
            tool::text("time", "Changed", "", "7 days, or > 2026-01-31", &f.time),
            tool::switch("hidden", "Include hidden files", "", f.hidden),
        ]
    }

    fn set(&self, id: &str, value: &str) {
        let mut f = self.form.borrow_mut();
        match id {
            "names" => f.names = value.into(),
            "text" => f.text = value.into(),
            "any-case" => f.any_case = value == "true",
            "what" => f.what = tool::chosen(&WHAT, value, f.what),
            "size" => f.size = value.into(),
            "time" => f.time = value.into(),
            "hidden" => f.hidden = value == "true",
            _ => {}
        }
    }

    fn columns(&self) -> Vec<&'static str> {
        vec!["Name", "Folder", "Size", "Modified"]
    }

    fn count(&self) -> usize {
        self.found.borrow().len()
    }

    fn line(&self, n: usize) -> Line {
        let all = self.found.borrow();
        let Some(f) = all.get(n) else { return Line::default() };
        let name = self.dir.at(&f.path).name();
        let size = if f.is_dir { "Folder".into() } else { fmt::human_size(f.size) };
        Line { cells: vec![name, self.place(f), size, fmt::time(f.mtime)], hint: f.path.clone(), ..Line::default() }
    }

    fn open(&self, n: usize, tell: &Tell) {
        let loc = self.found.borrow().get(n).map(|f| self.dir.at(&f.path));
        if let Some((dir, name)) = loc.and_then(|l| Some((l.parent()?, l.name()))) {
            tell(News::Show(dir, name));
        }
    }

    fn status(&self) -> String {
        if let Err(e) = self.query() {
            return e;
        }
        let n = self.count();
        let found = match n + self.more.get() {
            0 => "Nothing found".to_string(),
            1 => "1 found".into(),
            all if self.more.get() > 0 => format!("{all} found, and the first {n} are listed"),
            all => format!("{all} found"),
        };
        let so_far = if n == 0 { "Searching…".to_string() } else { format!("Searching… {found}") };
        match &*self.state.borrow() {
            State::New => String::new(),
            State::Runs => so_far,
            State::Reads => format!("{so_far}. The server can't search in files, so that they are read from it. This takes as long as a download"),
            State::Done { unread, stopped } => {
                let mut out = found;
                if *stopped {
                    out.push_str(". The search was stopped");
                }
                match unread {
                    0 => {}
                    1 => out.push_str(". One folder or file could not be read"),
                    n => out.push_str(&format!(". {n} folders or files could not be read")),
                }
                if n > 0 {
                    out.push_str(". A double click goes to the file");
                }
                out
            }
            State::Failed(why) => why.clone(),
        }
    }

    fn button(&self) -> (String, bool) {
        if self.runs() { ("Stop".into(), true) } else { ("Find".into(), self.query().is_ok()) }
    }

    fn buttons(&self) -> Vec<(&'static str, &'static str, bool)> {
        vec![("save", "Save…", self.query().is_ok())]
    }

    fn act(self: Rc<Self>, id: &str, _lines: &[usize], tell: &Tell) {
        if id == "save" {
            let name = self.name.borrow().clone();
            let names = self.form.borrow().names.clone();
            let what = if names.is_empty() { "Files" } else { &names };
            let value = if name.is_empty() { saved::free_name(&format!("{what} in {}", self.dir.name())) } else { name };
            tell(News::Ask { title: "Save Search".into(), value });
        }
    }

    fn answered(self: Rc<Self>, text: &str, _tell: &Tell) {
        let mut v: Values = self.rows().into_iter().map(|r| (r.id, r.value)).collect();
        v.insert("folder".into(), self.dir.encode());
        saved::put(text, "search", v);
        *self.name.borrow_mut() = text.into();
    }

    fn begin(self: Rc<Self>, tell: Tell) {
        if self.at_once {
            self.press(tell);
        }
    }

    fn press(self: Rc<Self>, tell: Tell) {
        if self.runs() {
            self.progress.borrow().cancel();
            return;
        }
        let Ok(q) = self.query() else { return };
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let progress = Arc::new(Progress::default());
        *self.progress.borrow_mut() = progress.clone();
        self.found.borrow_mut().clear();
        self.more.set(0);
        *self.state.borrow_mut() = State::Runs;
        tell(News::Changed);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let dir = self.dir.clone();
        crate::exec::spawn_local(async move {
            let result = search(&dir, q, progress, tx.clone()).await;
            let _ = tx.send(Said::End(result));
        });
        crate::exec::spawn_local(async move {
            while let Some(first) = rx.recv().await {
                if self.turn.get() != turn {
                    return;
                }
                // All that have come meanwhile are shown at once.
                for said in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    match said {
                        Said::Found(f) if self.count() < MOST => self.found.borrow_mut().push(f),
                        Said::Found(_) => self.more.set(self.more.get() + 1),
                        Said::Reading => *self.state.borrow_mut() = State::Reads,
                        Said::End(r) => *self.state.borrow_mut() = r,
                    }
                }
                tell(News::Changed);
                if !self.runs() {
                    return;
                }
            }
        });
    }

    fn close(&self) {
        self.progress.borrow().cancel();
        self.turn.set(self.turn.get() + 1);
    }
}

enum Said {
    Found(Found),
    Reading,
    End(State),
}

async fn search(dir: &Location, q: Query, progress: Arc<Progress>, tx: tokio::sync::mpsc::UnboundedSender<Said>) -> State {
    let stopped = progress.clone();
    let each = {
        let tx = tx.clone();
        move |f| {
            let _ = tx.send(Said::Found(f));
        }
    };
    let result = match dir {
        Location::Local(p) => {
            let p = p.clone();
            crate::rt::blocking(move || find::local(&p, &q, &progress, each)).await
        }
        Location::Remote { server, path } => match crate::conn::get(server).await {
            Err(e) => return State::Failed(e),
            Ok(conn) => {
                let path = path.clone();
                let reading = move || {
                    let _ = tx.send(Said::Reading);
                };
                crate::rt::run(async move { find::remote(&conn.master, &conn.session, &path, &q, &progress, each, reading).await }).await
            }
        },
    };
    match result {
        Ok(unread) => State::Done { unread, stopped: false },
        Err(_) if stopped.is_cancelled() => State::Done { unread: 0, stopped: true },
        Err(e) => State::Failed(format!("{e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_days() {
        let size = |t: &str| range::<u64>(t, size_of);
        assert_eq!(size("> 10 MB"), Ok((Some(10_000_000), None)));
        assert_eq!(size("<1.5KiB"), Ok((None, Some(1536))));
        assert_eq!(size("1M - 2M"), Ok((Some(1_000_000), Some(2_000_000))));
        assert_eq!(size("7"), Ok((Some(7), None)));
        assert_eq!(size(" "), Ok((None, None)));
        assert!(size("ten").is_err() && size("1 XB").is_err() && size("1 Mx").is_err());
        assert_eq!((days("7 days"), days("2w"), days("2026-01-31"), days("5")), (Some(7), Some(14), None, None));
        let day = fmt::day("2026-01-31").unwrap();
        assert_eq!(fmt::date_as("%Y-%m-%d %H:%M", day), "2026-01-31 00:00");
        assert!(fmt::day("2026-13-01").is_none() && fmt::day("2026-02-31").is_none() && fmt::day("x").is_none());
    }

    #[test]
    fn form() {
        crate::options::tests::in_a_file(|_| {
            let f = Finder::new(&Location::Local("/srv/www".into()), Form::default(), "", false);
            assert_eq!((f.title().as_str(), f.button()), ("Find in “www”", ("Find".to_string(), true)));
            f.set("size", "big");
            assert!(f.status().contains("“big”") && !f.button().1);
            f.set("size", "");
            f.found.borrow_mut().push(Found { path: "/srv/www/a/b/c.txt".into(), is_dir: false, size: 5, mtime: None });
            assert_eq!(f.line(0).cells[..2], ["c.txt", "a/b"]);
            *f.state.borrow_mut() = State::Done { unread: 2, stopped: false };
            assert_eq!(f.status(), "1 found. 2 folders or files could not be read. A double click goes to the file");
        });
    }
}
