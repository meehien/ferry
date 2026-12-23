//! Open With: the programs of the desktop that can open a file, from their
//! desktop entries, and a command of one's own.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::edit::With;
use crate::options::Row;
use crate::platform::App;
use crate::tool::{self, Line, News, Tell, Tool};
use crate::util;
use crate::vfs::Location;

/// Folders with shared data, the user's own first.
fn data_dirs() -> Vec<PathBuf> {
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(util::data_dir()).chain(dirs.split(':').filter(|d| d.starts_with('/')).map(PathBuf::from)).collect()
}

// ---- types of files ------------------------------------------------------------------------

/// The types of files by name, from the database that all desktops share.
#[derive(Default)]
struct Types {
    /// Weight, type and pattern.
    globs: Vec<(u32, String, String)>,
    /// A type and what it is also.
    parents: HashMap<String, Vec<String>>,
}

impl Types {
    fn read(dirs: &[PathBuf]) -> Types {
        let mut t = Types::default();
        for d in dirs {
            for l in std::fs::read_to_string(d.join("mime/globs2")).unwrap_or_default().lines() {
                let mut f = l.split(':');
                if let (Some(Ok(w)), Some(mime), Some(glob)) = (f.next().map(str::parse), f.next(), f.next()) {
                    // Fields after it say that large and small letters differ.
                    t.globs.push((w, mime.into(), if f.next().is_some_and(|x| x.contains("cs")) { glob.into() } else { glob.to_lowercase() }));
                }
            }
            for l in std::fs::read_to_string(d.join("mime/subclasses")).unwrap_or_default().lines() {
                if let Some((a, b)) = l.split_once(' ') {
                    t.parents.entry(a.into()).or_default().push(b.into());
                }
            }
        }
        t
    }

    /// The type of a file with this name, and all that it is also.
    fn of(&self, name: &str) -> Vec<String> {
        let lower = name.to_lowercase();
        // "*.ext" without a match engine: there are more than a thousand.
        let fits = |g: &str| match g.strip_prefix('*') {
            Some(end) if !end.contains(['*', '?', '[']) => name.ends_with(end) || lower.ends_with(end),
            _ => g == name || g == lower || (g.contains(['*', '?', '[']) && shellship_core::native::config::glob(g, &lower)),
        };
        let best = self.globs.iter().filter(|(_, _, g)| fits(g)).max_by_key(|(w, _, g)| (*w, g.len()));
        let mut all = vec![best.map_or("application/octet-stream".into(), |b| b.1.clone())];
        let mut at = 0;
        while at < all.len() {
            let mut more = self.parents.get(&all[at]).cloned().unwrap_or_default();
            if all[at].starts_with("text/") {
                more.push("text/plain".into());
            }
            for m in more {
                if !all.contains(&m) {
                    all.push(m);
                }
            }
            at += 1;
        }
        all
    }
}

// ---- programs ------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Program {
    id: String,
    name: String,
    /// With our placeholders for the files.
    line: String,
    terminal: bool,
    types: Vec<String>,
    /// It is not in the menus of the desktop.
    quiet: bool,
}

/// The words of `Exec=` as a command line of ours, or None if it takes no files.
fn command(exec: &str) -> Option<String> {
    let mut takes = false;
    let mut out: Vec<String> = Vec::new();
    for w in util::shell_split(exec).ok()? {
        match w.as_str() {
            "%F" | "%U" => {
                takes = true;
                out.push("{files}".into());
            }
            "%i" | "%c" | "%k" => {}
            _ => {
                let (mut s, mut chars) = (String::new(), w.chars());
                while let Some(c) = chars.next() {
                    match (c, c == '%') {
                        (_, true) => match chars.next() {
                            Some('%') => s.push('%'),
                            Some('f' | 'u' | 'F' | 'U') => {
                                takes = true;
                                s.push_str("{file}");
                            }
                            _ => {}
                        },
                        _ => s.push(c),
                    }
                }
                // shell_quote() would hide the placeholder from nobody: it stays in one word.
                out.push(if s.is_empty() || s.contains(|c: char| c.is_whitespace() || "\"'\\$`&|;<>()*?#~".contains(c)) { shellship_core::ssh::shell_quote(&s) } else { s });
            }
        }
    }
    (takes && !out.is_empty()).then(|| out.join(" "))
}

/// A desktop entry. Err: it says that there is no such program (any more).
fn entry(id: &str, text: &str, languages: &[String]) -> Result<Option<Program>, ()> {
    let main = text.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    let keys: HashMap<&str, &str> = main.filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
    let on = |k: &str| keys.get(k) == Some(&"true");
    if on("Hidden") {
        return Err(());
    }
    let installed = |p: &str| util::find_program(p).is_some();
    if keys.get("Type") != Some(&"Application") || keys.get("TryExec").is_some_and(|p| !installed(p)) {
        return Ok(None);
    }
    // In values "\\" stands for one backslash and "\s" for a space.
    let exec = keys.get("Exec").map(|e| e.replace("\\s", " ").replace("\\\\", "\\")).unwrap_or_default();
    let Some(line) = command(&exec).filter(|l| util::shell_split(l).is_ok_and(|w| w.first().is_some_and(|p| installed(p)))) else { return Ok(None) };
    let name = languages.iter().find_map(|l| keys.get(format!("Name[{l}]").as_str())).or(keys.get("Name")).map_or(id, |n| n);
    Ok(Some(Program {
        id: id.into(),
        name: name.to_string(),
        line,
        terminal: on("Terminal"),
        types: keys.get("MimeType").unwrap_or(&"").split(';').filter(|t| !t.is_empty()).map(String::from).collect(),
        quiet: on("NoDisplay"),
    }))
}

fn languages() -> Vec<String> {
    let l = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty())).unwrap_or_default();
    let l = l.split(['.', '@']).next().unwrap_or("");
    let mut all = vec![l.to_string()];
    all.extend(l.split_once('_').map(|(a, _)| a.to_string()));
    all.retain(|l| !l.is_empty());
    all
}

fn programs(dirs: &[PathBuf]) -> Vec<Program> {
    fn files(dir: &Path, before: &str, depth: u32, out: &mut Vec<(String, PathBuf)>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (name, path) = (e.file_name().to_string_lossy().into_owned(), e.path());
            if name.ends_with(".desktop") {
                out.push((format!("{before}{name}"), path));
            } else if depth > 0 && path.is_dir() {
                files(&path, &format!("{before}{name}-"), depth - 1, out);
            }
        }
    }
    let (mut seen, mut out, languages) = (HashSet::new(), Vec::new(), languages());
    for d in dirs {
        let mut found = Vec::new();
        files(&d.join("applications"), "", 3, &mut found);
        for (id, path) in found {
            // The user's own entry stands for the one of the system, also when it hides it.
            if seen.insert(id.clone())
                && let Ok(Some(p)) = std::fs::read_to_string(path).map_err(|_| ()).and_then(|t| entry(&id, &t, &languages))
            {
                out.push(p);
            }
        }
    }
    out
}

/// The ids of the default programs for these types, the best first.
fn defaults(types: &[String], dirs: &[PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    let lists = std::iter::once(util::config_dir().join("mimeapps.list")).chain(dirs.iter().map(|d| d.join("applications/mimeapps.list")));
    for text in lists.filter_map(|l| std::fs::read_to_string(l).ok()) {
        let mut group = "";
        for l in text.lines().map(str::trim) {
            if l.starts_with('[') {
                group = l;
            } else if let Some((t, ids)) = l.split_once('=').filter(|_| group == "[Default Applications]")
                && let Some(at) = types.iter().position(|x| x == t.trim())
            {
                out.extend(ids.split(';').filter(|i| !i.is_empty()).map(|i| (at, i.to_string())));
            }
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, id)| id).collect()
}

/// All programs, those for the files `names` first, and how many those are.
fn sorted(names: &[String], types: &Types, all: Vec<Program>, defaults: impl Fn(&[String]) -> Vec<String>) -> (Vec<Program>, usize) {
    let of: Vec<Vec<String>> = names.iter().map(|n| types.of(n)).collect();
    // For the worst fitting file: how far its own type is from one that the program knows.
    let rank = |p: &Program| of.iter().map(|t| t.iter().position(|t| p.types.contains(t))).collect::<Option<Vec<_>>>().and_then(|r| r.into_iter().max());
    let first = of.first().map(|t| defaults(t)).unwrap_or_default();
    let mut all: Vec<_> = all.into_iter().map(|p| (rank(&p), first.iter().position(|d| *d == p.id), p)).filter(|(r, _, p)| r.is_some() || !p.quiet).collect();
    all.sort_by_cached_key(|(r, d, p)| (r.is_none(), d.unwrap_or(usize::MAX), r.unwrap_or(0), p.name.to_lowercase()));
    let n = all.iter().filter(|a| a.0.is_some()).count();
    (all.into_iter().map(|a| a.2).collect(), n)
}

/// What opens plain text on this computer, as a command, or "".
pub(crate) fn text_editor() -> &'static str {
    static LINE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LINE.get_or_init(|| {
        if cfg!(target_os = "macos") {
            return "open -t {files}".into();
        }
        let names = ["text.txt".to_string()];
        let line = match crate::platform::programs(&names) {
            Some(apps) => apps.into_iter().find(|a| a.fits).map(|a| a.line),
            None if cfg!(windows) => None,
            None => {
                let dirs = data_dirs();
                let (all, fitting) = sorted(&names, &Types::read(&dirs), programs(&dirs), |t| defaults(t, &dirs));
                all.into_iter().take(fitting).find(|p| !p.terminal).map(|p| p.line)
            }
        };
        line.or_else(|| crate::util::find_program("notepad").map(|_| "notepad {file}".into())).unwrap_or_default()
    })
}

// ---- the window ----------------------------------------------------------------------------

pub struct OpenWith {
    files: Vec<Location>,
    all: Vec<Program>,
    /// So many of them are for files like these.
    fitting: usize,
    /// Places in `all` that the text fits.
    shown: RefCell<Vec<usize>>,
    find: RefCell<String>,
    line: RefCell<String>,
}

impl OpenWith {
    pub fn open(files: Vec<Location>) -> Rc<dyn Tool> {
        let dirs = data_dirs();
        let names: Vec<String> = files.iter().map(Location::name).collect();
        let (all, fitting) = match crate::platform::get().programs(&names) {
            Some(apps) => {
                let program = |a: &App| Program { id: a.line.clone(), name: a.name.clone(), line: a.line.clone(), terminal: false, types: Vec::new(), quiet: false };
                (apps.iter().map(program).collect(), apps.iter().filter(|a| a.fits).count())
            }
            None => sorted(&names, &Types::read(&dirs), programs(&dirs), |t| defaults(t, &dirs)),
        };
        Rc::new(OpenWith { files, shown: RefCell::new((0..all.len()).collect()), all, fitting, find: RefCell::default(), line: RefCell::default() })
    }

    fn with(&self, line: String, terminal: bool, tell: &Tell) {
        tell(News::Open(self.files.clone(), With::Program { line, terminal }));
    }
}

impl Tool for OpenWith {
    fn title(&self) -> String {
        match self.files.as_slice() {
            [one] => format!("Open “{}” With", one.name()),
            many => format!("Open {} Files With", many.len()),
        }
    }

    fn rows(&self) -> Vec<Row> {
        vec![
            tool::text("find", "Program", "", "A part of its name", &self.find.borrow()),
            tool::text("line", "Or a command", "", "gimp {files}", &self.line.borrow()),
        ]
    }

    fn set(&self, id: &str, value: &str) {
        if id == "line" {
            *self.line.borrow_mut() = value.into();
            return;
        }
        *self.find.borrow_mut() = value.into();
        let v = value.trim().to_lowercase();
        *self.shown.borrow_mut() = (0..self.all.len()).filter(|i| self.all[*i].name.to_lowercase().contains(&v)).collect();
    }

    fn columns(&self) -> Vec<&'static str> {
        vec!["Program", "Command"]
    }

    fn count(&self) -> usize {
        self.shown.borrow().len()
    }

    fn line(&self, n: usize) -> Line {
        let Some(i) = self.shown.borrow().get(n).copied() else { return Line::default() };
        let p = &self.all[i];
        let other = i >= self.fitting;
        Line { cells: vec![p.name.clone(), p.line.clone()], hint: if other { "It does not say that it can open this type of file".into() } else { String::new() }, ..Line::default() }
    }

    fn open(&self, n: usize, tell: &Tell) {
        if let Some(p) = self.shown.borrow().get(n).map(|i| &self.all[*i]) {
            self.with(p.line.clone(), p.terminal, tell);
        }
    }

    fn status(&self) -> String {
        if !self.line.borrow().trim().is_empty() {
            return util::shell_split(&self.line.borrow()).err().unwrap_or_default();
        }
        if self.shown.borrow().is_empty() { "No program has this in its name.".into() } else { String::new() }
    }

    /// The command, or the only program that is left in the list.
    fn button(&self) -> (String, bool) {
        let own = !self.line.borrow().trim().is_empty();
        ("Open".into(), if own { self.status().is_empty() } else { self.shown.borrow().len() == 1 })
    }

    fn press(self: Rc<Self>, tell: Tell) {
        let line = self.line.borrow().trim().to_string();
        if line.is_empty() { self.open(0, &tell) } else { self.with(crate::edit::with_file(&line), false, &tell) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(command("gimp-3.0 %U").as_deref(), Some("gimp-3.0 {files}"));
        assert_eq!(command("env A=1 app --icon %i -t %c --file=%f").as_deref(), Some("env A=1 app --icon -t --file={file}"));
        assert_eq!(command("\"/opt/My App/run\" 100%% %u").as_deref(), Some("'/opt/My App/run' 100% {file}"));
        assert_eq!(command("flatpak run --file-forwarding org.x @@u %U @@").as_deref(), Some("flatpak run --file-forwarding org.x @@u {files} @@"));
        assert_eq!(command("settings"), None);
    }

    #[test]
    fn entries() {
        let text = "#x\n[Desktop Entry]\nType=Application\nName=Editor\nName[de]=Texte\nExec=sh %F\nMimeType=text/plain;text/x-c;\nTerminal=true\n[Desktop Action new]\nName=Other\nExec=no\n";
        let p = entry("e.desktop", text, &["de_AT".into(), "de".into()]).unwrap().unwrap();
        assert_eq!((p.name.as_str(), p.line.as_str(), p.terminal, p.types.len(), p.quiet), ("Texte", "sh {files}", true, 2, false));
        assert_eq!(entry("e", &text.replace("sh %F", "no-such-program %F"), &[]), Ok(None));
        assert_eq!(entry("e", "[Desktop Entry]\nHidden=true\n", &[]), Err(()));
    }

    #[test]
    fn the_best_first() {
        let base = shellship_core::private::new_temp_dir("shellship-programs").unwrap();
        std::fs::create_dir(base.join("mime")).unwrap();
        std::fs::write(base.join("mime/globs2"), "# c\n50:text/x-csrc:*.c\n50:text/x-c++src:*.C:cs\n50:application/gzip:*.gz\n50:application/x-compressed-tar:*.tar.gz\n50:text/x-makefile:makefile\n").unwrap();
        std::fs::write(base.join("mime/subclasses"), "application/x-compressed-tar application/gzip\n").unwrap();
        let t = Types::read(std::slice::from_ref(&base));
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(t.of("a.c"), ["text/x-csrc", "text/plain"]);
        assert_eq!(t.of("A.TAR.GZ"), ["application/x-compressed-tar", "application/gzip"]);
        assert_eq!((&*t.of("Makefile")[0], &*t.of("what")[0]), ("text/x-makefile", "application/octet-stream"));
        let p = |id: &str, types: &[&str], quiet| Program { id: id.into(), name: id.into(), line: String::new(), terminal: false, types: types.iter().map(|t| t.to_string()).collect(), quiet };
        let all = vec![p("a", &["image/png"], false), p("b", &["text/plain"], false), p("c", &["text/x-csrc"], true), p("d", &["text/plain"], false), p("e", &[], true)];
        let order = |names: &[&str]| {
            let (all, n) = sorted(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>(), &t, all.clone(), |_| vec!["d".into()]);
            (all.iter().map(|p| p.id.as_str()).collect::<String>(), n)
        };
        assert_eq!(order(&["x.c"]), ("dcba".into(), 3));
        assert_eq!(order(&["x.c", "makefile"]), ("dba".into(), 2));
    }
}
