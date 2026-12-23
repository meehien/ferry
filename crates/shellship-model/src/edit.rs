//! Edit in your editor. A server file is downloaded to a working copy
//! (`~/.cache/shellship/edit/<server>/<path>`), opened in the editor, and every
//! save is uploaded back. Before each upload ShellShip checks that the server
//! copy is still the one it downloaded; if someone else changed it, it asks.
//! Local files simply open in the editor. "Open in VS Code" opens a folder,
//! on servers through VS Code's Remote-SSH.
//!
//! The front end provides an [`EditUi`]: messages, the "changed on the
//! server" question, folder watching and the desktop's default application.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use shellship_core::transfer::{self, Options, Pool, Progress};

use crate::cmdline;
use crate::secrets::LocalFuture;
use crate::settings;
use crate::vfs::{Location, Server};

/// The answer when the server copy changed after it was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    /// Upload ours anyway.
    Overwrite,
    /// Replace the working copy with the server's.
    UseServer,
    /// Neither, for now.
    Later,
}

/// What editing needs from the front end (all on the UI thread).
pub trait EditUi {
    /// A short message (a toast).
    fn toast(&self, text: &str);
    /// A server folder changed: reload tabs showing it.
    fn refresh(&self, folder: &Location);
    /// `name` changed on `server` since it was opened: what now?
    fn ask_changed(&self, name: String, server: String) -> LocalFuture<Changed>;
    /// Call `changed(file name)` when a file in `dir` is written, created,
    /// moved in or renamed. Watching lasts while the returned handle lives.
    fn watch_dir(&self, dir: &Path, changed: Box<dyn Fn(&OsStr)>) -> Option<Box<dyn std::any::Any>>;
    /// Open a local file with the desktop's default application for its type.
    fn open_default(&self, path: &Path);
}

pub(crate) const EDITOR_HELP: &str = if cfg!(windows) {
    "{file} is one file, {files} all that are selected. An editor in a terminal needs one: wt nvim {file}"
} else if cfg!(target_os = "macos") {
    "{file} is one file, {files} all that are selected. An editor in a terminal needs one: wezterm start nvim {file}"
} else {
    "{file} is one file, {files} all that are selected. An editor in a terminal needs one: konsole -e nvim {file}"
};

/// The line with a place for the files.
pub(crate) fn with_file(line: &str) -> String {
    if line.contains("{file}") || line.contains("{files}") || line.contains("{path}") { line.into() } else { format!("{line} {{files}}") }
}

/// The editor for a file: the first of the user's list whose types match, the
/// one from the settings, VS Code if installed, the computer's editor for text,
/// or None (the desktop's default application).
fn editor_for(name: &str) -> Option<String> {
    let own = crate::commands::all(crate::commands::List::Editors).into_iter().find(|e| crate::quickopen::matches(&e.title, name)).map(|e| e.line);
    own.or_else(|| Some(settings::peek(|s| if is_own(&s.editor) { s.editor.clone() } else { ready_editor() })).filter(|l| !l.is_empty())).map(|l| with_file(&l))
}

/// A command line from the settings is the user's own.
pub(crate) fn is_own(line: &str) -> bool {
    !line.trim().is_empty() && line.trim() != "auto"
}

/// VS Code or what is built from it, as a command.
fn vscode() -> Option<&'static str> {
    ["code", "codium", "code-oss"].into_iter().find(|c| crate::util::find_program(c).is_some())
}

/// What opens something in VS Code. On macOS it starts as from the Finder: its own command would hand on the
/// environment of ShellShip, and VS Code then leaves out that of the user's shell.
fn in_vscode(what: &str) -> String {
    const APP: &str = "Visual Studio Code";
    if cfg!(target_os = "macos") && Path::new(&format!("/Applications/{APP}.app")).is_dir() {
        return format!("open -a \"{APP}\" {what}");
    }
    vscode().map(|c| format!("{c} {what}")).unwrap_or_default()
}

// The lines that ShellShip has for this computer, or "".

pub(crate) fn ready_editor() -> String {
    Some(in_vscode("{files}")).filter(|l| !l.is_empty()).unwrap_or_else(|| crate::programs::text_editor().into())
}
pub(crate) fn ready_folder() -> String {
    in_vscode("{dir}")
}
pub(crate) fn ready_server_folder() -> String {
    vscode().map(|c| format!("{c} --folder-uri {{uri}}")).unwrap_or_default()
}

/// What starts for an example, or why nothing can.
pub(crate) fn example() -> String {
    match editor_for("") {
        Some(l) => cmdline::arguments(&l, &cmdline::example(false)).map_or_else(|e| e, |a| cmdline::shown(&a)),
        None => "The default application for the type of the file".into(),
    }
}

/// What opens a file: the editor from Settings > Editor and Terminal, or the desktop's
/// default application for its type.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum With {
    Editor,
    DefaultApp,
    /// The program from the settings that compares two files.
    Compare,
    /// One that the user has chosen (programs.rs), in a terminal if it needs one.
    Program { line: String, terminal: bool },
}

/// What compares two files: from the settings, or the first that is installed.
fn comparer() -> Option<String> {
    Some(settings::peek(|s| if is_own(&s.compare) { with_file(&s.compare) } else { ready_comparer() })).filter(|l| !l.is_empty())
}

pub(crate) fn ready_comparer() -> String {
    let known = ["meld", "WinMergeU", "kdiff3", "kompare", "bcompare", "code --diff", "codium --diff", "code-oss --diff"];
    known.into_iter().find(|l| crate::util::find_program(l.split(' ').next().unwrap_or(l)).is_some()).map(with_file).unwrap_or_default()
}

/// The two files to compare: both of `here`, or one of `here` with the one
/// selected in the other pane or, if none is, the one that has the same name
/// there. All of them are files.
pub fn pair(here: &[Location], there: &[Location], same_name: impl Fn(&str) -> Option<Location>) -> Result<Vec<Location>, &'static str> {
    match (here, there) {
        ([a, b], _) => Ok(vec![a.clone(), b.clone()]),
        ([a], [b]) => Ok(vec![a.clone(), b.clone()]),
        ([a], []) if let Some(b) = same_name(&a.name()) => Ok(vec![a.clone(), b]),
        _ => Err("Select two files to compare, or one in each pane"),
    }
}

/// A file to open, and what it is a copy of.
struct Opened {
    local: PathBuf,
    place: Location,
}

fn launch(ui: &Rc<dyn EditUi>, files: Vec<Opened>, with: With) {
    let mut starts: Vec<(Option<String>, Vec<Opened>)> = Vec::new();
    for f in files {
        let line = match &with {
            With::Editor => editor_for(&f.place.name()),
            With::Compare => comparer(),
            With::DefaultApp => None,
            With::Program { line, .. } => Some(line.clone()),
        };
        // One start for all files, where the line has room for them.
        match starts.iter_mut().find(|(l, _)| *l == line && line.as_ref().is_some_and(|l| l.contains("{files}"))) {
            Some((_, all)) => all.push(f),
            None => starts.push((line, vec![f])),
        }
    }
    for (line, files) in starts {
        let Some(line) = line else {
            if with == With::Compare {
                return ui.toast("No program to compare files was found. Choose one in Settings, Editor and Terminal");
            }
            files.iter().for_each(|f| ui.open_default(&f.local));
            continue;
        };
        let (ui, terminal) = (ui.clone(), matches!(with, With::Program { terminal: true, .. }));
        crate::exec::spawn_local(async move {
            if let Err(e) = start(&line, &files, terminal).await {
                ui.toast(&e);
            }
        });
    }
}

async fn start(line: &str, files: &[Opened], terminal: bool) -> Result<(), String> {
    let Some(first) = files.first() else { return Ok(()) };
    let mut v = crate::commands::for_place(&first.place)?;
    if let Some(server) = first.place.server().filter(|_| cmdline::needs_login(line)) {
        crate::commands::add_login(&mut v, server, crate::rt::run(crate::sshconfig::resolve(crate::conn::target_for(server))).await)?;
    }
    v.files = files.iter().map(|f| f.local.display().to_string()).collect();
    v.dir = first.local.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let argv = cmdline::arguments(line, &v).map_err(|e| format!("The command for the file: {e}"))?;
    if terminal && crate::util::find_program(&argv[0]).is_some() {
        return crate::terminal::run(&v.dir, argv);
    }
    crate::util::start(&argv, None)
}

/// Open files with the editor or the default application. A server file is
/// downloaded to a working copy first, and saves are uploaded either way.
pub fn open(ui: &Rc<dyn EditUi>, files: Vec<Location>, with: With) {
    let ui = ui.clone();
    crate::exec::spawn_local(async move {
        let mut ready = Vec::new();
        for place in files {
            match &place {
                Location::Local(p) => ready.push(Opened { local: p.clone(), place }),
                Location::Remote { server, path } => match session(&ui, server, path).await {
                    Ok(s) => ready.push(Opened { local: s.local.clone(), place }),
                    Err(e) => ui.toast(&format!("Can't download “{}”: {e}", place.name())),
                },
            }
        }
        launch(&ui, ready, with);
    });
}

/// The working copy of a server's file, for a command on this computer.
pub(crate) async fn copy_here(ui: &Rc<dyn EditUi>, place: &Location, is_dir: bool) -> Result<String, String> {
    let Location::Remote { server, path } = place else { return Err("not on a server".into()) };
    if is_dir {
        return Err(format!("“{}” is a folder on the server. {{path}} is its path there", place.name()));
    }
    let s = session(ui, server, path).await.map_err(|e| format!("can't download “{}”: {e}", place.name()))?;
    Ok(s.local.display().to_string())
}

// ---- remote editing ---------------------------------------------------------------------

struct Session {
    server: Server,
    remote: String,
    local: PathBuf,
    /// The server copy we last downloaded or uploaded: (mtime, size).
    baseline: Cell<(Option<u32>, Option<u64>)>,
    /// Hash of the content last synced, so saves without changes are skipped.
    synced: Cell<u64>,
    busy: Cell<bool>,
    again: Cell<bool>,
    _watch: RefCell<Option<Box<dyn std::any::Any>>>,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<(Server, String), Rc<Session>>> = RefCell::new(HashMap::new());
}

pub fn working_copy(server: &Server, remote: &str) -> PathBuf {
    crate::util::server_copy("edit", &server.label(), remote)
}

fn hash_file(p: &Path) -> Option<u64> {
    let data = std::fs::read(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    Some(h.finish())
}

/// Get the server's version again when only that one has changed.
async fn refresh(s: &Session) {
    if s.busy.get() || hash_file(&s.local) != Some(s.synced.get()) {
        return;
    }
    let Ok(conn) = crate::conn::get(&s.server).await else { return };
    let (r, l, old) = (s.remote.clone(), s.local.clone(), s.baseline.get());
    let new = crate::rt::run(async move {
        let a = conn.session.stat(&r).await?;
        if (a.mtime, a.size) != old {
            let pool = Pool::open(conn.master.clone(), 1).await?;
            transfer::get_file(&pool, &r, &l, &Options::default(), &std::sync::Arc::new(Progress::default())).await?;
        }
        anyhow::Ok((a.mtime, a.size))
    });
    if let Ok(new) = new.await
        && new != old
    {
        s.baseline.set(new);
        s.synced.set(hash_file(&s.local).unwrap_or(0));
    }
}

/// Get the server's version, and what it was.
async fn fetch(conn: &std::sync::Arc<crate::conn::Conn>, remote: &str, to: &Path) -> anyhow::Result<(Option<u32>, Option<u64>)> {
    let (c, r, l) = (conn.clone(), remote.to_string(), to.to_path_buf());
    crate::rt::run(async move {
        let a = c.session.stat(&r).await?;
        let pool = Pool::open(c.master.clone(), 1).await?;
        transfer::get_file(&pool, &r, &l, &Options::default(), &std::sync::Arc::new(Progress::default())).await?;
        Ok((a.mtime, a.size))
    })
    .await
}

/// The file's working copy, which is watched from now on.
async fn session(ui: &Rc<dyn EditUi>, server: &Server, remote: &str) -> Result<Rc<Session>, String> {
    let key = (server.clone(), remote.to_string());
    if let Some(s) = SESSIONS.with(|m| m.borrow().get(&key).cloned()) {
        refresh(&s).await;
        return Ok(s);
    }
    let local = working_copy(server, remote);
    let name = Location::Remote { server: server.clone(), path: remote.into() }.name();
    let conn = crate::conn::get(server).await?;
    let (r, l) = (remote.to_string(), local.clone());
    let baseline = crate::rt::run(async move {
        crate::util::make_copy_dir(&l)?;
        let attrs = conn.session.stat(&r).await?;
        let pool = Pool::open(conn.master.clone(), 1).await?;
        transfer::get_file(&pool, &r, &l, &Options::default(), &std::sync::Arc::new(Progress::default())).await?;
        anyhow::Ok((attrs.mtime, attrs.size))
    })
    .await
    .map_err(|e| format!("{e:#}"))?;
    let session = Rc::new(Session {
        server: server.clone(),
        remote: remote.into(),
        synced: Cell::new(hash_file(&local).unwrap_or(0)),
        local,
        baseline: Cell::new(baseline),
        busy: Cell::new(false),
        again: Cell::new(false),
        _watch: RefCell::new(None),
    });
    watch(ui, &session);
    SESSIONS.with(|m| m.borrow_mut().insert(key, session.clone()));
    ui.toast(&format!("Editing “{name}”: saves are uploaded to {}", server.label()));
    Ok(session)
}

/// Watch the working copy's folder (editors often save by replacing the file).
fn watch(ui: &Rc<dyn EditUi>, s: &Rc<Session>) {
    let Some(dir) = s.local.parent() else { return };
    let name = s.local.file_name().map(|n| n.to_os_string());
    let (weak, weak_ui) = (Rc::downgrade(s), Rc::downgrade(ui));
    let pending = Rc::new(Cell::new(false));
    let handle = ui.watch_dir(
        dir,
        Box::new(move |changed| {
            if Some(changed) != name.as_deref() || pending.replace(true) {
                return;
            }
            let (weak, weak_ui, pending) = (weak.clone(), weak_ui.clone(), pending.clone());
            // Wait for the editor to finish writing.
            crate::exec::after(Duration::from_millis(600), move || {
                pending.set(false);
                if let (Some(s), Some(ui)) = (weak.upgrade(), weak_ui.upgrade())
                    && crate::options::on_server(Some(&s.server), "upload-on-save") {
                        upload(&ui, &s);
                    }
            });
        }),
    );
    s._watch.replace(handle);
}

fn upload(ui: &Rc<dyn EditUi>, s: &Rc<Session>) {
    if s.busy.replace(true) {
        s.again.set(true);
        return;
    }
    let (ui, s) = (ui.clone(), s.clone());
    crate::exec::spawn_local(async move {
        sync(&ui, &s).await;
        s.busy.set(false);
        if s.again.replace(false) {
            upload(&ui, &s);
        }
    });
}

/// Bring a save to the server, also over a connection that breaks.
async fn sync(ui: &Rc<dyn EditUi>, s: &Rc<Session>) {
    let name = Location::Remote { server: s.server.clone(), path: s.remote.clone() }.name();
    let (mut attempt, mut sent) = (0, None);
    loop {
        let Err(e) = sync_once(ui, s, &name, &mut sent).await else { return };
        // The connection died, or there was none.
        let lost = crate::conn::check(&s.server) || transfer::has_lost(&e) || shellship_core::sftp::says_lost(&format!("{e:#}"));
        if !lost || attempt >= crate::settings::get().transfer_retries {
            ui.toast(&format!("Not uploaded: {e:#}"));
            return;
        }
        if attempt == 0 {
            ui.toast(&format!("“{name}” is saved here, and uploaded when {} answers", s.server.label()));
        }
        attempt += 1;
        crate::exec::sleep(crate::jobs::before_next(attempt)).await;
    }
}

/// `sent`: what the last try may have uploaded without hearing so.
async fn sync_once(ui: &Rc<dyn EditUi>, s: &Rc<Session>, name: &str, sent: &mut Option<u64>) -> anyhow::Result<()> {
    let Some(hash) = hash_file(&s.local) else { return Ok(()) };
    if hash == s.synced.get() {
        return Ok(());
    }
    let conn = crate::conn::get(&s.server).await.map_err(anyhow::Error::msg)?;
    // Has the server copy changed since we downloaded it?
    let (c, r) = (conn.clone(), s.remote.clone());
    let now = crate::rt::run(async move {
        match c.session.stat(&r).await {
            Ok(a) => Ok(Some((a.mtime, a.size))),
            Err(e) if transfer::has_lost(&e) => Err(e),
            Err(_) => Ok(None),
        }
    });
    let now = now.await?;
    if let Some(now) = now
        && now != s.baseline.get()
        && !(sent.is_some() && is_version(&conn, s, *sent).await?)
    {
        match ui.ask_changed(name.to_string(), s.server.label()).await {
            Changed::Overwrite => {}
            Changed::UseServer => {
                s.baseline.set(fetch(&conn, &s.remote, &s.local).await?);
                s.synced.set(hash_file(&s.local).unwrap_or(0));
                ui.toast(&format!("Reloaded “{name}” from the server"));
                return Ok(());
            }
            Changed::Later => return Ok(()),
        }
    }
    let (c, r, l) = (conn.clone(), s.remote.clone(), s.local.clone());
    // Keep the server file's permissions: upload without preserving local ones.
    let o = Options { preserve: false, temporary: crate::options::on_server(Some(&s.server), "temporary-names"), ..Options::default() };
    *sent = Some(hash);
    let new = crate::rt::run(async move {
        let pool = Pool::open(c.master.clone(), 1).await?;
        transfer::put_file(&pool, &l, &r, &o, &std::sync::Arc::new(Progress::default())).await?;
        let a = c.session.stat(&r).await?;
        anyhow::Ok((a.mtime, a.size))
    });
    s.baseline.set(new.await?);
    s.synced.set(hash);
    ui.toast(&format!("Saved “{name}” to {}", s.server.label()));
    if let Some(parent) = (Location::Remote { server: s.server.clone(), path: s.remote.clone() }).parent() {
        ui.refresh(&parent);
    }
    Ok(())
}

/// Is the server's version the one with this hash?
async fn is_version(conn: &std::sync::Arc<crate::conn::Conn>, s: &Session, hash: Option<u64>) -> anyhow::Result<bool> {
    let folder = shellship_core::private::new_temp_dir("shellship-compare")?;
    let copy = folder.join("copy");
    let got = fetch(conn, &s.remote, &copy).await;
    let same = hash_file(&copy) == hash;
    let _ = std::fs::remove_dir_all(&folder);
    got.map(|_| same)
}

// ---- open a folder in VS Code ---------------------------------------------------------

/// Hex form of `{"hostName":…,"user":…,"port":…}`, for hosts that need a
/// port or user VS Code can't take from ~/.ssh/config.
pub fn remote_authority(server: &Server) -> String {
    match server.port {
        None => format!("ssh-remote+{}", server.host),
        Some(port) => {
            let (user, host) = match server.host.split_once('@') {
                Some((u, h)) => (Some(u), h),
                None => (None, server.host.as_str()),
            };
            let mut json = format!("{{\"hostName\":\"{host}\",\"port\":{port}");
            if let Some(u) = user {
                json.push_str(&format!(",\"user\":\"{u}\""));
            }
            json.push('}');
            format!("ssh-remote+{}", json.bytes().map(|b| format!("{b:02x}")).collect::<String>())
        }
    }
}

/// "Open in VS Code": the current folder; on servers with Remote-SSH.
pub fn open_folder_in_vscode(loc: &Location) -> Result<(), String> {
    let argv = folder_command(loc)?;
    crate::util::start(&argv, None)
}

fn folder_command(loc: &Location) -> Result<Vec<String>, String> {
    let (own, ready): (_, fn() -> String) = match loc {
        Location::Local(_) => (settings::peek(|s| s.vscode.clone()), ready_folder),
        Location::Remote { .. } => (settings::peek(|s| s.vscode_server.clone()), ready_server_folder),
    };
    let line = if is_own(&own) { own } else { ready() };
    if line.is_empty() {
        return Err("VS Code was not found. Enter its command in Settings, Editor and Terminal".into());
    }
    let mut v = crate::commands::for_place(loc)?;
    v.uri = match loc {
        Location::Local(_) => loc.uri(),
        Location::Remote { server, path } => format!("vscode-remote://{}{path}", remote_authority(server)),
    };
    let needed = if loc.server().is_some() { ["{uri}", "{path}"] } else { ["{dir}", "{uri}"] };
    let line = if needed.iter().any(|n| cmdline::has(&line, n)) { line } else { format!("{line} {}", needed[0]) };
    cmdline::arguments(&line, &v).map_err(|e| format!("The command for VS Code: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorities() {
        assert_eq!(remote_authority(&Server::new("prod-web")), "ssh-remote+prod-web");
        let s = Server { host: "deploy@10.0.0.5".into(), port: Some(2222) };
        let hex = remote_authority(&s);
        let json: Vec<u8> = (0..hex.len() - 11).step_by(2).map(|i| u8::from_str_radix(&hex[11 + i..13 + i], 16).unwrap()).collect();
        assert_eq!(String::from_utf8(json).unwrap(), r#"{"hostName":"10.0.0.5","port":2222,"user":"deploy"}"#);
    }

    #[test]
    fn folders_in_vscode() {
        crate::options::tests::in_a_file(|_| {
            use crate::options::{get, set};
            let there = Location::Remote { server: Server::new("web"), path: "/srv/a b".into() };
            let here = Location::Local(if cfg!(windows) { r"C:\a b" } else { "/a b" }.into());
            // An option of the user's own, and the folder where the line does not name it.
            set("vscode-command", "code --profile Work {dir}").unwrap();
            assert_eq!(folder_command(&here).unwrap(), ["code", "--profile", "Work", if cfg!(windows) { r"C:\a b" } else { "/a b" }]);
            set("vscode-server-command", "code -n --folder-uri {uri}").unwrap();
            assert_eq!(folder_command(&there).unwrap(), ["code", "-n", "--folder-uri", "vscode-remote://ssh-remote+web/srv/a b"]);
            set("vscode-server-command", "code --folder-uri").unwrap();
            assert_eq!(folder_command(&there).unwrap()[2], "vscode-remote://ssh-remote+web/srv/a b");
            settings::forget();
            assert_eq!(get("vscode-command").unwrap(), "code --profile Work {dir}");
            // An empty line is the ready one again.
            for id in ["editor", "compare-command", "vscode-command", "vscode-server-command"] {
                set(id, "x {files}").unwrap();
                set(id, "").unwrap();
                assert!(!crate::options::row_of(id).unwrap().changed, "{id}");
            }
            assert_eq!(settings::peek(|s| s.vscode.clone()), "auto");
        });
    }

    #[test]
    fn working_copies() {
        let p = working_copy(&Server::new("prod"), "/var/www/app/index.php");
        assert!(p.ends_with("shellship/edit/prod/var/www/app/index.php"));
    }
}
