//! Commands of the user's own, and editors for some types of files. Both are
//! lists in the settings, edited in a small form each.
//!
//! A command is text for `sh`, with the placeholders of cmdline.rs. It runs on
//! this computer or on the server. PowerShell runs it on a computer with Windows. Each has an id that stays the same when the
//! command changes: the toolbar knows its button as "command:ID".

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use shellship_core::transfer::Progress;
use tokio::io::AsyncWriteExt;

use crate::cmdline::{self, Values};
use crate::edit::EditUi;
use crate::options::{Row, Shape};
use crate::settings::{self, Change, Settings};
use crate::shortcut::Shortcut;
use crate::vfs::{Location, Server};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum List {
    Commands,
    /// An editor for the files whose names match.
    Editors,
}

impl List {
    pub fn parse(s: &str) -> List {
        if s == "editors" { List::Editors } else { List::Commands }
    }

    fn of(self, s: &Settings) -> &Vec<Fields> {
        match self {
            List::Commands => &s.commands,
            List::Editors => &s.editors,
        }
    }

    fn of_mut(self, s: &mut Settings) -> &mut Vec<Fields> {
        match self {
            List::Commands => &mut s.commands,
            List::Editors => &mut s.editors,
        }
    }

    fn ids(self) -> &'static [&'static str] {
        match self {
            List::Commands => &["name", "command", "place", "output", "shortcut"],
            List::Editors => &["files", "command"],
        }
    }
}

/// The values of the settings file that can be used.
pub(crate) fn read(list: List, values: Fields) -> Option<Fields> {
    let mut f: Fields = values.into_iter().filter(|(k, _)| k == "id" || list.ids().contains(&k.as_str())).collect();
    f.entry("id".into()).or_insert_with(|| format!("{:016x}", crate::util::unique()));
    let id = &f["id"];
    let good = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !text(&f, "command").is_empty();
    good.then_some(f)
}

fn text<'a>(f: &'a Fields, id: &str) -> &'a str {
    f.get(id).map_or("", String::as_str)
}

/// One of a list, as menus and the settings show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub line: String,
    pub shortcut: String,
}

pub fn all(list: List) -> Vec<Entry> {
    settings::peek(|s| {
        list.of(s).iter().map(|f| Entry {
            id: text(f, "id").into(),
            title: text(f, if list == List::Editors { "files" } else { "name" }).into(),
            line: text(f, "command").into(),
            shortcut: text(f, "shortcut").into(),
        }).collect()
    })
}

/// The command's name on the toolbar.
pub fn toolbar_id(id: &str) -> String {
    format!("command:{id}")
}

/// The command that a button of the toolbar runs.
pub fn from_toolbar(item: &str) -> Option<Entry> {
    let id = item.strip_prefix("command:")?;
    all(List::Commands).into_iter().find(|e| e.id == id)
}

pub fn remove(list: List, id: &str) {
    settings::update(Change::Commands, |s| {
        list.of_mut(s).retain(|f| text(f, "id") != id);
        if list == List::Commands {
            on_toolbar(&mut s.toolbar, id, false);
        }
    });
}

/// No command has these keys any more.
pub(crate) fn drop_shortcut(keys: &str) {
    let has = |f: &Fields| !keys.is_empty() && text(f, "shortcut") == keys;
    if settings::peek(|s| s.commands.iter().any(has)) {
        settings::update(Change::Commands, |s| s.commands.iter_mut().filter(|f| has(f)).for_each(|f| drop(f.remove("shortcut"))));
    }
}

/// Move an entry up (-1) or down (1).
pub fn shift(list: List, id: &str, step: isize) {
    settings::update(Change::Commands, |s| {
        let v = list.of_mut(s);
        if let Some(i) = v.iter().position(|f| text(f, "id") == id)
            && let Some(to) = i.checked_add_signed(step).filter(|t| *t < v.len())
        {
            let f = v.remove(i);
            v.insert(to, f);
        }
    });
}

fn on_toolbar(t: &mut settings::ToolbarLayout, id: &str, on: bool) {
    let item = toolbar_id(id);
    let there = settings::Zone::ALL.iter().any(|z| t.zone(*z).contains(&item));
    if on && !there {
        t.zone_mut(settings::Zone::End).push(item);
    } else if !on && there {
        for z in settings::Zone::ALL {
            t.zone_mut(z).retain(|i| *i != item);
        }
    }
}

// ---- the form -----------------------------------------------------------------------------------

/// An entry while it is edited.
pub struct Draft {
    list: List,
    /// None: a new one.
    old: Option<String>,
    values: Fields,
}

/// Which field is wrong, and why.
#[derive(Debug, PartialEq)]
pub struct Problem {
    pub id: &'static str,
    pub text: String,
}

impl Draft {
    pub fn load(list: List, id: Option<&str>) -> Draft {
        let old = id.and_then(|id| settings::peek(|s| list.of(s).iter().find(|f| text(f, "id") == id).cloned()));
        let mut values = old.clone().unwrap_or_default();
        if let Some(id) = values.remove("id").filter(|_| list == List::Commands)
            && settings::peek(|s| settings::Zone::ALL.iter().any(|z| s.toolbar.zone(*z).contains(&toolbar_id(&id))))
        {
            values.insert("toolbar".into(), "true".into());
        }
        Draft { list, old: old.map(|f| f["id"].clone()), values }
    }

    pub fn title(&self) -> &'static str {
        match (self.list, &self.old) {
            (List::Commands, None) => "New Command",
            (List::Commands, _) => "Edit Command",
            (List::Editors, None) => "New Editor for File Types",
            (List::Editors, _) => "Edit Editor for File Types",
        }
    }

    pub fn set(&mut self, id: &str, value: &str) {
        self.values.insert(id.into(), value.into());
    }

    pub fn rows(&self) -> Vec<Row> {
        let field = |id: &str, title: &str, help: &str, kind: Shape| Row {
            id: id.into(),
            page: "command".into(),
            section: String::new(),
            title: title.into(),
            help: help.into(),
            value: match (id, text(&self.values, id)) {
                ("place", "") => "here".into(),
                ("example", _) => self.example(),
                (_, v) => v.into(),
            },
            kind,
            changed: false,
            enabled: true,
        };
        let hint = |h: &str| Shape::Text { hint: h.into(), empty: String::new() };
        let example = field("example", "Example", "", Shape::Example);
        match self.list {
            List::Editors => vec![
                field("files", "File types", "", hint("*.md *.txt")),
                field("command", "Editor command", crate::edit::EDITOR_HELP, hint(if cfg!(windows) { "notepad {file}" } else if cfg!(target_os = "macos") { "open -t {file}" } else { "kate {file}" })),
                example,
            ],
            List::Commands => vec![
                field("name", "Name", "", hint("Checksum")),
                field("command", "Command", "{file} runs it once for each selected file, {files} once for all. {dir} is the folder, {path} the path on the server. {server}, {user} and {port} are for ssh", hint(if cfg!(windows) { "certutil -hashfile {file} SHA256" } else if cfg!(target_os = "macos") { "shasum -a 256 {files}" } else { "sha256sum {files}" })),
                field("place", "Run it", "", Shape::Choice(vec![("here".into(), "On this computer".into()), ("server".into(), "On the server".into())])),
                example,
                field("output", "Show the output in a window", "", Shape::Switch),
                field("shortcut", "Shortcut", "", Shape::Keys),
                field("toolbar", "Button in the toolbar", "", Shape::Switch),
            ],
        }
    }

    pub fn row_of(&self, id: &str) -> Option<Row> {
        self.rows().into_iter().find(|r| r.id == id)
    }

    fn example(&self) -> String {
        let line = text(&self.values, "command").trim();
        if line.is_empty() {
            return String::new();
        }
        let shown = match self.list {
            List::Editors => cmdline::arguments(&crate::edit::with_file(line), &cmdline::example(false)).map(|a| cmdline::shown(&a)),
            List::Commands => usable(line).and_then(|()| {
                let server = text(&self.values, "place") == "server";
                cmdline::script(line, &cmdline::example(server), !server)
            }),
        };
        shown.unwrap_or_else(|e| e)
    }

    /// Check it and keep it.
    pub fn save(&self) -> Result<(), Problem> {
        let problem = |id, text: &str| Problem { id, text: text.into() };
        let get = |id| text(&self.values, id).trim().to_string();
        let mut new = Fields::new();
        let id = self.old.clone().unwrap_or_else(|| format!("{:016x}", crate::util::unique()));
        new.insert("id".into(), id.clone());
        for f in self.list.ids() {
            let v = get(f);
            if v.contains(char::is_control) {
                return Err(problem(f, "It has characters that can't be shown."));
            }
            if !v.is_empty() {
                new.insert(f.to_string(), v);
            }
        }
        let line = get("command");
        match self.list {
            List::Editors => {
                if get("files").is_empty() {
                    return Err(problem("files", "Enter at least one file type, like *.txt."));
                }
                cmdline::arguments(&line, &cmdline::example(false)).map_err(|_| problem("command", "Enter a program, with each quote closed."))?;
            }
            List::Commands => {
                if get("name").is_empty() {
                    return Err(problem("name", "Enter a name for the command."));
                }
                if line.is_empty() {
                    return Err(problem("command", "Enter a command."));
                }
                usable(&line).and_then(|()| cmdline::script(&line, &cmdline::example(false), get("place") != "server")).map_err(|e| problem("command", &e))?;
                if !get("shortcut").is_empty() {
                    let keys = Shortcut::parse(&get("shortcut")).map_err(|e| problem("shortcut", &e))?;
                    let other = all(List::Commands).into_iter().filter(|e| e.id != id).find(|e| Shortcut::parse(&e.shortcut).is_ok_and(|s| s == keys)).map(|e| e.title);
                    if let Some(what) = other.or_else(|| crate::actions::with_keys(&keys).map(|a| a.label.trim_end_matches('…').to_string())) {
                        return Err(problem("shortcut", &format!("{keys} is in use for “{what}”.")));
                    }
                    new.insert("shortcut".into(), keys.to_string());
                }
            }
        }
        settings::update(Change::Commands, |s| {
            let v = self.list.of_mut(s);
            match v.iter_mut().find(|f| text(f, "id") == id) {
                Some(f) => *f = new,
                None => v.push(new),
            }
            if self.list == List::Commands {
                on_toolbar(&mut s.toolbar, &id, get("toolbar") == "true");
            }
        });
        Ok(())
    }
}

fn usable(line: &str) -> Result<(), String> {
    if cmdline::has(line, "{files}") && (cmdline::has(line, "{file}") || cmdline::has(line, "{path}")) {
        return Err("Use {files} alone: {file} and {path} run the command once for each file.".into());
    }
    if cmdline::has(line, "{cmd}") || cmdline::has(line, "{cmdline}") || cmdline::has(line, "{script}") {
        return Err("{cmd} is only for the terminal.".into());
    }
    Ok(())
}

// ---- running ------------------------------------------------------------------------------------

/// The window with the output of a command. Dropping it changes nothing: the
/// window belongs to the user.
pub trait Output {
    fn add(&self, text: &str);
    /// The command has ended.
    fn finished(&self, how: &str);
}

/// What commands need from the front end besides editing.
pub trait CommandUi: EditUi {
    /// Open a window for the output; `stop` ends the command.
    fn output(&self, title: &str, stop: Box<dyn Fn()>) -> Box<dyn Output>;
}

/// A file or folder that is selected.
pub struct Item {
    pub place: Location,
    pub is_dir: bool,
}

/// Output on its way to the window. A command that prints faster than the
/// window can show loses the middle, never the end.
#[derive(Default)]
struct Pipe {
    text: Mutex<String>,
    more: tokio::sync::Notify,
}

const WAITING: usize = 1 << 20;

impl Pipe {
    fn line(&self, l: &str) {
        let mut t = self.text.lock().unwrap();
        t.push_str(l);
        t.push('\n');
        if t.len() > WAITING {
            let from = t.char_indices().map(|(i, _)| i).find(|i| *i >= WAITING / 2).unwrap_or(0);
            *t = format!("…\n{}", &t[from..]);
        }
        drop(t);
        self.more.notify_one();
    }
}

/// Run a command on what is selected in `dir`.
pub fn run(ui: &Rc<dyn CommandUi>, id: &str, dir: &Location, items: Vec<Item>) {
    let Some(f) = settings::peek(|s| s.commands.iter().find(|f| text(f, "id") == id).cloned()) else { return };
    let (ui, dir) = (ui.clone(), dir.clone());
    crate::exec::spawn_local(async move {
        let name = text(&f, "name").to_string();
        if let Err(e) = start(&ui, &f, &dir, items).await {
            ui.toast(&format!("“{name}”: {e}"));
        }
    });
}

async fn start(ui: &Rc<dyn CommandUi>, f: &Fields, dir: &Location, items: Vec<Item>) -> Result<(), String> {
    let (name, line) = (text(f, "name"), text(f, "command"));
    let on_server = text(f, "place") == "server";
    usable(line)?;
    if on_server && dir.server().is_none() {
        return Err("it runs on a server. Open a server first".into());
    }
    let each = cmdline::has(line, "{file}") || cmdline::has(line, "{path}");
    let some = each || cmdline::has(line, "{files}");
    if some && items.is_empty() && !(cmdline::has(line, "{path}") && !cmdline::has(line, "{file}")) {
        return Err("select a file first".into());
    }
    if dir.server().is_none() && ["{server}", "{path}", "{user}", "{port}"].iter().any(|n| cmdline::has(line, n)) {
        return Err("it needs a server. Open a server first".into());
    }
    let mut base = for_place(dir)?;
    if let Some(server) = dir.server().filter(|_| cmdline::needs_login(line)) {
        add_login(&mut base, server, crate::rt::run(crate::sshconfig::resolve(crate::conn::target_for(server))).await)?;
    }
    let edit_ui: Rc<dyn EditUi> = ui.clone();
    // Files of the server that a program on this computer reads.
    let copies = !on_server && dir.server().is_some() && (cmdline::has(line, "{file}") || cmdline::has(line, "{files}"));
    let mut files = Vec::new();
    for i in &items {
        files.push(if copies { crate::edit::copy_here(&edit_ui, &i.place, i.is_dir).await? } else { path_of(&i.place)? });
    }
    let texts: Vec<String> = if each && !items.is_empty() {
        items.iter().zip(&files).map(|(i, file)| cmdline::script(line, &Values { files: vec![file.clone()], path: path_of(&i.place)?, ..base.clone() }, !on_server)).collect::<Result<_, _>>()?
    } else {
        vec![cmdline::script(line, &Values { files, ..base.clone() }, !on_server)?]
    };
    let at = match dir {
        Location::Remote { server, path } if on_server => At::Server(server.clone(), path.clone()),
        Location::Local(p) => At::Here(p.clone()),
        Location::Remote { .. } => At::Here(crate::places::home()),
    };
    execute(ui, name, at, texts, text(f, "output") == "true").await;
    ui.refresh(dir);
    Ok(())
}

fn path_of(l: &Location) -> Result<String, String> {
    match l {
        Location::Local(p) => p.to_str().map(String::from).ok_or_else(|| format!("the name of “{}” is not valid UTF-8", p.display())),
        Location::Remote { path, .. } => Ok(path.clone()),
    }
}

/// The values for a folder.
pub(crate) fn for_place(dir: &Location) -> Result<Values, String> {
    let mut v = Values::default();
    match dir {
        Location::Local(_) => v.dir = path_of(dir)?,
        Location::Remote { server, path } => {
            v.dir = path.clone();
            v.path = path.clone();
            v.server = server.host.clone();
        }
    }
    Ok(v)
}

/// The user and port that ssh uses for the server.
pub(crate) fn add_login(v: &mut Values, server: &Server, found: Option<crate::sshconfig::Resolved>) -> Result<(), String> {
    let r = found.ok_or("ssh does not know this server")?;
    (v.user, v.port) = (r.user, r.port.to_string());
    // "user@host" has its own placeholder for the user.
    if let Some((_, host)) = server.host.rsplit_once('@') {
        v.server = host.into();
    }
    Ok(())
}

enum At {
    Here(PathBuf),
    Server(Server, String),
}

/// Run the texts one after the other.
async fn execute(ui: &Rc<dyn CommandUi>, name: &str, at: At, texts: Vec<String>, show: bool) {
    let progress = Arc::new(Progress::default());
    let pipe = Arc::new(Pipe::default());
    let conn = match &at {
        At::Server(s, _) => match crate::conn::get(s).await {
            Ok(c) => Some(c),
            Err(e) => return ui.toast(&format!("“{name}”: {e}")),
        },
        At::Here(_) => None,
    };
    let stop = progress.clone();
    let window = show.then(|| ui.output(name, Box::new(move || stop.cancel())));
    let total = texts.len();
    let work = {
        let (pipe, progress) = (pipe.clone(), progress.clone());
        crate::rt::spawn(async move {
            let (mut failed, mut why) = (0, String::new());
            for text in &texts {
                pipe.line(&format!("$ {text}"));
                let mut last = String::new();
                let mut line = |l: &str| {
                    if !l.trim().is_empty() {
                        last = l.trim().to_string();
                    }
                    pipe.line(l);
                };
                let result = match (&at, &conn) {
                    (At::Server(_, dir), Some(c)) => shellship_core::shell::run_command(&c.master, dir, text, &progress, &mut line).await.map_err(|e| format!("{e:#}")),
                    (At::Here(dir), _) if show => here(dir, text, &progress, &mut line).await,
                    (At::Here(dir), _) => detached(dir, text, &mut line).await,
                    _ => Err(String::new()),
                };
                if progress.is_cancelled() {
                    return Err("Stopped".to_string());
                }
                match result {
                    Ok(0) => continue,
                    Ok(code) => why = if last.is_empty() || show { format!("exit status {code}") } else { last },
                    Err(e) => {
                        pipe.line(&e);
                        why = e;
                    }
                }
                failed += 1;
            }
            match failed {
                0 => Ok(()),
                _ if total == 1 => Err(why),
                n => Err(format!("{n} of {total} failed: {why}")),
            }
        })
    };
    let mut work = std::pin::pin!(work);
    let result = loop {
        tokio::select! {
            biased;
            _ = pipe.more.notified(), if window.is_some() => {
                let new = std::mem::take(&mut *pipe.text.lock().unwrap());
                if let Some(w) = window.as_ref().filter(|_| !new.is_empty()) {
                    w.add(&new);
                }
            }
            r = &mut work => break r.unwrap_or_else(|e| Err(e.to_string())),
        }
    };
    match (window, result) {
        (Some(w), r) => {
            let rest = std::mem::take(&mut *pipe.text.lock().unwrap());
            if !rest.is_empty() {
                w.add(&rest);
            }
            w.finished(&match r {
                Ok(()) => "Finished".to_string(),
                Err(e) if e == "Stopped" => e,
                Err(e) => format!("Failed: {e}"),
            });
        }
        (None, Ok(())) => ui.toast(&format!("“{name}” finished")),
        (None, Err(e)) => ui.toast(&format!("“{name}” failed: {e}")),
    }
}

/// A command of this computer, ready to start, and what its shell reads from
/// its input: an argument could be too long for many files.
struct Local {
    command: std::process::Command,
    input: Option<String>,
    /// For the files of the run. It goes when the command has ended.
    folder: Folder,
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `app`: it can start programs that go on after ShellShip.
fn local(dir: &Path, text: &str, app: bool) -> std::io::Result<Local> {
    let folder = Folder(shellship_core::private::new_temp_dir("shellship-command")?);
    #[cfg(unix)]
    let (mut command, input) = (if app { crate::util::app_command("sh") } else { std::process::Command::new("sh") }, Some(format!("(eval {}) </dev/null\nexit $?\n", shellship_core::ssh::shell_quote(text))));
    #[cfg(windows)]
    let (mut command, input) = {
        let file = folder.0.join("command.ps1");
        std::fs::write(&file, powershell(text))?;
        let mut c = std::process::Command::new(shellship_core::os::system_program(r"WindowsPowerShell\v1.0\powershell.exe"));
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(file);
        (c, None)
    };
    command.current_dir(if dir.is_dir() { dir.into() } else { crate::places::home() });
    // A group of its own, so that Stop also ends what the command started.
    if cfg!(windows) || !app {
        shellship_core::os::own_group(&mut command);
    }
    command.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    Ok(Local { command, input, folder })
}

/// The file for PowerShell. The mark at its start says that it is UTF-8, and
/// the end gives the result of the last command.
#[cfg(windows)]
fn powershell(text: &str) -> String {
    format!("\u{feff}$ProgressPreference = 'SilentlyContinue'; [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false\n{text}\nif ($?) {{ exit 0 }} elseif ($LASTEXITCODE) {{ exit $LASTEXITCODE }} else {{ exit 1 }}\n")
}

async fn feed(child: &mut tokio::process::Child, text: Option<String>) {
    if let (Some(mut stdin), Some(text)) = (child.stdin.take(), text) {
        let _ = stdin.write_all(text.as_bytes()).await;
    }
}

/// Pass on the lines of `chunks`, up to `mark`.
async fn lines_until(mark: &[u8], mut chunks: tokio::sync::mpsc::Receiver<Vec<u8>>, line: &mut (dyn FnMut(&str) + Send)) {
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = chunks.recv().await {
        let from = buf.len().saturating_sub(mark.len());
        buf.extend(chunk);
        let end = buf[from..].windows(mark.len()).position(|w| w == mark).map(|i| from + i);
        if let Some(i) = end {
            buf.truncate(i);
        }
        let ready = if end.is_some() { buf.len() } else { buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1) };
        for l in buf[..ready].split_inclusive(|b| *b == b'\n') {
            line(String::from_utf8_lossy(l).trim_end_matches(['\n', '\r']));
        }
        buf.drain(..ready);
        if end.is_some() {
            return;
        }
    }
}

async fn here(dir: &Path, text: &str, progress: &Progress, line: &mut (dyn FnMut(&str) + Send)) -> Result<i32, String> {
    let e = |e: std::io::Error| e.to_string();
    let Local { command: mut c, input, folder: _folder } = local(dir, text, false).map_err(e)?;
    // One pipe for both, so that the order stays.
    let (mut read, mut write) = std::io::pipe().map_err(e)?;
    c.stdout(write.try_clone().map_err(e)?).stderr(write.try_clone().map_err(e)?);
    let mut child = tokio::process::Command::from(c).spawn().map_err(e)?;
    let leader = child.id();
    let (chunks, taken) = tokio::sync::mpsc::channel(16);
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = vec![0; 1 << 16];
        while let Ok(n @ 1..) = read.read(&mut buf) {
            if chunks.blocking_send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    feed(&mut child, input).await;
    // A program that goes on in the background can keep the pipe open. So the
    // output ends with a mark, which is behind all that the command printed.
    let mark = format!("{:016x}{:016x}", shellship_core::random(), shellship_core::random()).into_bytes();
    let end = mark.clone();
    let work = async {
        let ended = async {
            let status = child.wait().await;
            let _ = tokio::task::spawn_blocking(move || std::io::Write::write_all(&mut write, &end)).await;
            status
        };
        let (status, ()) = tokio::join!(ended, lines_until(&mark, taken, line));
        status.map(|s| s.code().unwrap_or(-1)).map_err(e)
    };
    tokio::select! {
        r = work => r,
        _ = progress.stopped() => {
            if let Some(l) = leader {
                shellship_core::os::end_group(l);
            }
            Err("Stopped".into())
        }
    }
}

/// Without a window: perhaps a program with its own, which goes on after ShellShip.
/// What it prints goes to a file, where the reason for a failure is read.
async fn detached(dir: &Path, text: &str, line: &mut (dyn FnMut(&str) + Send)) -> Result<i32, String> {
    use std::io::{Read, Seek, SeekFrom};
    let e = |e: std::io::Error| e.to_string();
    let Local { command: mut c, input, folder } = local(dir, text, true).map_err(e)?;
    let log = folder.0.join("output");
    let out = std::fs::File::create(&log).map_err(e)?;
    let mut read = std::fs::File::open(&log).map_err(e)?;
    // The file stays for the programs that have it open.
    let _ = std::fs::remove_file(&log);
    c.stdout(out.try_clone().map_err(e)?).stderr(out);
    let mut child = tokio::process::Command::from(c).spawn().map_err(e)?;
    feed(&mut child, input).await;
    let code = child.wait().await.map_err(e)?.code().unwrap_or(-1);
    if code != 0 {
        let len = read.metadata().map_err(e)?.len();
        read.seek(SeekFrom::Start(len.saturating_sub(4096))).map_err(e)?;
        let mut tail = Vec::new();
        read.take(4096).read_to_end(&mut tail).map_err(e)?;
        String::from_utf8_lossy(&tail).lines().for_each(line);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(list: List, values: &[(&str, &str)]) -> Draft {
        let mut d = Draft::load(list, None);
        for (id, v) in values {
            d.set(id, v);
        }
        d
    }

    fn wrong(list: List, values: &[(&str, &str)]) -> &'static str {
        draft(list, values).save().unwrap_err().id
    }

    #[test]
    fn lists_in_the_settings() {
        let _env = settings::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = shellship_core::private::new_temp_dir("shellship-commands").unwrap();
        // SAFETY: tests that set this variable hold TEST_ENV.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", dir.join("settings.ini")) };
        settings::forget();

        let sum = [("name", "Sum; of \\ all"), ("command", "sha256sum {files}"), ("shortcut", "alt+ctrl+m"), ("toolbar", "true")];
        draft(List::Commands, &sum).save().unwrap();
        draft(List::Commands, &[("name", "Make"), ("command", "make"), ("place", "server"), ("output", "true")]).save().unwrap();
        draft(List::Editors, &[("files", "*.md"), ("command", "kate {files}")]).save().unwrap();
        settings::forget();
        let found = all(List::Commands);
        assert_eq!(found.iter().map(|e| (e.title.as_str(), e.line.as_str(), e.shortcut.as_str())).collect::<Vec<_>>(), [("Sum; of \\ all", "sha256sum {files}", "Ctrl+Alt+M"), ("Make", "make", "")]);
        assert_eq!(all(List::Editors)[0].line, "kate {files}");
        // The button is there once, and stays with its command.
        let button = toolbar_id(&found[0].id);
        assert_eq!(from_toolbar(&button).unwrap().title, "Sum; of \\ all");
        let mut d = Draft::load(List::Commands, Some(&found[0].id));
        assert_eq!(d.row_of("toolbar").unwrap().value, "true");
        assert_eq!(d.row_of("place").unwrap().value, "here");
        d.set("name", "Sum");
        d.save().unwrap();
        assert_eq!(settings::get().toolbar.end.iter().filter(|i| **i == button).count(), 1);
        shift(List::Commands, &found[0].id, 1);
        shift(List::Commands, &found[0].id, 1);
        assert_eq!(all(List::Commands).iter().map(|e| e.title.clone()).collect::<Vec<_>>(), ["Make", "Sum"]);

        let name = ("name", "x");
        assert_eq!(wrong(List::Commands, &[("command", "ls")]), "name");
        assert_eq!(wrong(List::Commands, &[name]), "command");
        assert_eq!(wrong(List::Commands, &[name, ("command", "cat '{file}' `{file}`")]), "command");
        assert_eq!(wrong(List::Commands, &[name, ("command", "cat {file} {files}")]), "command");
        assert_eq!(wrong(List::Commands, &[name, ("command", "ls"), ("shortcut", "Ctrl+F")]), "shortcut");
        assert_eq!(wrong(List::Commands, &[name, ("command", "ls"), ("shortcut", "Alt+Ctrl+M")]), "shortcut");
        assert_eq!(wrong(List::Editors, &[("command", "kate")]), "files");
        assert_eq!(wrong(List::Editors, &[("files", "*.c"), ("command", "kate 'x")]), "command");

        // An exported file has them, without the open tabs.
        let file = dir.join("out.ini");
        settings::export(&file).unwrap();
        remove(List::Commands, &found[0].id);
        assert!(from_toolbar(&button).is_none() && !settings::get().toolbar.contains(&button));
        remove(List::Editors, &all(List::Editors)[0].id);
        settings::import(&file).unwrap();
        settings::forget();
        assert_eq!((all(List::Commands).len(), all(List::Editors).len()), (2, 1));
        assert!(settings::get().toolbar.contains(&button));
        settings::forget();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn wait<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }

    fn ran(show: bool, text: &str, progress: &Progress) -> (Result<i32, String>, Vec<String>) {
        let dir = std::env::temp_dir();
        let mut lines = Vec::new();
        let mut line = |l: &str| lines.push(l.to_string());
        let r = wait(async {
            if show { here(&dir, text, progress, &mut line).await } else { detached(&dir, text, &mut line).await }
        });
        (r, lines)
    }

    #[cfg(unix)]
    #[test]
    fn on_this_computer() {
        let p = Progress::default();
        let (r, lines) = ran(true, "pwd; echo wrong >&2; echo last; printf end; exit 3", &p);
        assert_eq!((r, lines), (Ok(3), [&std::env::temp_dir().canonicalize().unwrap().display().to_string(), "wrong", "last", "end"].map(String::from).into()));
        // A mistake in the text, and a program that goes on.
        assert!(matches!(ran(true, "if", &p).0, Ok(c) if c != 0));
        let started = std::time::Instant::now();
        let (r, lines) = ran(true, "sleep 20 & seq 20000; printf end", &p);
        assert_eq!((r, lines.len(), lines.last().unwrap().as_str()), (Ok(0), 20001, "end"));
        assert!(started.elapsed().as_secs() < 10);
        // Without a window only a failure has lines.
        assert_eq!(ran(false, "echo fine", &p), (Ok(0), vec![]));
        assert_eq!(ran(false, "echo why; false", &p), (Ok(1), vec!["why".into()]));
    }

    #[cfg(unix)]
    #[test]
    fn stop_ends_the_group() {
        let p = Arc::new(Progress::default());
        let mut pid = 0;
        let stop = p.clone();
        let r = wait(here(Path::new("/"), "sleep 300 & echo $!; wait", &p, &mut |l| {
            pid = l.parse().unwrap();
            stop.cancel();
        }));
        assert!(r.is_err());
        let gone = || !std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "));
        let started = std::time::Instant::now();
        while !gone() {
            assert!(started.elapsed().as_secs() < 10, "{pid} still runs");
            std::thread::yield_now();
        }
    }

    #[test]
    fn the_mark_ends_the_output() {
        let split = |parts: &[&str]| {
            let (tx, rx) = tokio::sync::mpsc::channel(16);
            parts.iter().for_each(|p| tx.try_send(p.as_bytes().to_vec()).unwrap());
            let mut lines = Vec::new();
            wait(lines_until(b"MARK", rx, &mut |l| lines.push(l.to_string())));
            lines
        };
        assert_eq!(split(&["a\r\nb", "c\n\nenMA", "RKx\n"]), ["a", "bc", "", "en"]);
        assert_eq!(split(&["a\nMARK"]), ["a"]);
    }

    #[cfg(windows)]
    #[test]
    fn on_windows() {
        let p = Progress::default();
        let (r, lines) = ran(true, "(Get-Location).Path; cmd /c 'echo wrong >&2'; 'é €'; cmd /c 'echo end& exit 3'", &p);
        assert_eq!((r, lines[1..].iter().map(|l| l.trim()).collect::<Vec<_>>()), (Ok(3), vec!["wrong", "é €", "end"]));
        assert!(matches!(ran(true, "if (", &p).0, Ok(c) if c != 0));
        assert_eq!(ran(true, "Get-Item C:\\no\\such 2>$null", &p).0, Ok(1));
        let started = std::time::Instant::now();
        let (r, lines) = ran(true, "Start-Process -NoNewWindow ping '-n 20 127.0.0.1'; 1..20000; 'end'", &p);
        assert!(r == Ok(0) && lines.len() >= 20001 && lines.contains(&"end".to_string()), "{r:?} {}", lines.len());
        assert!(started.elapsed().as_secs() < 15);
        assert_eq!(ran(false, "'fine'", &p), (Ok(0), vec![]));
        assert_eq!(ran(false, "'why'; exit 4", &p), (Ok(4), vec!["why".into()]));
        let stop = Arc::new(Progress::default());
        let s = stop.clone();
        let started = std::time::Instant::now();
        assert!(wait(here(&std::env::temp_dir(), "'x'; ping -n 60 127.0.0.1", &stop, &mut |_| s.cancel())).is_err());
        assert!(started.elapsed().as_secs() < 15);
    }
}
