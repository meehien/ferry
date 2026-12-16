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
use std::process::Stdio;
use std::rc::Rc;
use std::time::Duration;

use shellship_core::transfer::{self, Options, Pool, Progress};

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

/// The editor command: the setting, or VS Code if installed, or None (the
/// desktop's default application).
pub fn editor_template() -> Option<Vec<String>> {
    let s = settings::get().editor;
    let s = s.trim();
    if s.is_empty() || s == "auto" {
        for code in ["code", "codium", "code-oss"] {
            if crate::util::find_program(code).is_some() {
                return Some(vec![code.into(), "{file}".into()]);
            }
        }
        return None;
    }
    let argv = crate::util::shell_split(s).ok()?;
    if argv.iter().any(|a| a.contains("{file}")) { Some(argv) } else { Some(argv.into_iter().chain(["{file}".to_string()]).collect()) }
}

/// What opens a file: the editor from Settings > Editing, or the desktop's
/// default application for its type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum With {
    Editor,
    DefaultApp,
}

fn launch(ui: &Rc<dyn EditUi>, path: &Path, with: With) {
    let template = if with == With::Editor { editor_template() } else { None };
    match template {
        Some(t) => {
            let argv: Vec<String> = t.iter().map(|a| a.replace("{file}", &path.display().to_string())).collect();
            if crate::util::find_program(&argv[0]).is_none() {
                ui.toast(&format!("Can't start {}: not found", argv[0]));
            } else if let Err(e) = crate::util::app_command(&argv[0]).args(&argv[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                ui.toast(&format!("Can't start {}: {e}", argv[0]));
            }
        }
        None => ui.open_default(path),
    }
}

/// Open a file with the editor or the default application. A server file is
/// downloaded to a working copy first, and saves are uploaded either way.
pub fn open(ui: &Rc<dyn EditUi>, loc: &Location, with: With) {
    match loc {
        Location::Local(p) => launch(ui, p, with),
        Location::Remote { server, path } => edit_remote(ui, server.clone(), path.clone(), with),
    }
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
    let safe_host: String = server.label().chars().map(|c| if c == '/' { '_' } else { c }).collect();
    crate::util::cache_dir().join("shellship").join("edit").join(safe_host).join(remote.trim_start_matches('/'))
}

fn hash_file(p: &Path) -> Option<u64> {
    let data = std::fs::read(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    Some(h.finish())
}

fn edit_remote(ui: &Rc<dyn EditUi>, server: Server, remote: String, with: With) {
    let key = (server.clone(), remote.clone());
    if let Some(s) = SESSIONS.with(|m| m.borrow().get(&key).cloned()) {
        // Already being edited: just bring the editor back.
        launch(ui, &s.local, with);
        return;
    }
    let ui = ui.clone();
    crate::exec::spawn_local(async move {
        let local = working_copy(&server, &remote);
        let name = Location::Remote { server: server.clone(), path: remote.clone() }.name();
        let result: Result<(Option<u32>, Option<u64>), String> = async {
            let conn = crate::conn::get(&server).await?;
            let (r, l) = (remote.clone(), local.clone());
            crate::rt::run(async move {
                if let Some(dir) = l.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let attrs = conn.session.stat(&r).await?;
                let pool = Pool::open(conn.master.clone(), 1).await?;
                transfer::get_file(&pool, &r, &l, &Options::default(), &std::sync::Arc::new(Progress::default())).await?;
                anyhow::Ok((attrs.mtime, attrs.size))
            })
            .await
            .map_err(|e| format!("{e:#}"))
        }
        .await;
        let baseline = match result {
            Ok(b) => b,
            Err(e) => {
                ui.toast(&format!("Can't download “{name}”: {e}"));
                return;
            }
        };
        let session = Rc::new(Session {
            server: server.clone(),
            remote: remote.clone(),
            synced: Cell::new(hash_file(&local).unwrap_or(0)),
            local: local.clone(),
            baseline: Cell::new(baseline),
            busy: Cell::new(false),
            again: Cell::new(false),
            _watch: RefCell::new(None),
        });
        watch(&ui, &session);
        SESSIONS.with(|m| m.borrow_mut().insert((server.clone(), remote), session));
        launch(&ui, &local, with);
        ui.toast(&format!("Editing “{name}”: saves are uploaded to {}", server.label()));
    });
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
                    && settings::get().upload_on_save {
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

async fn sync(ui: &Rc<dyn EditUi>, s: &Rc<Session>) {
    let Some(hash) = hash_file(&s.local) else { return };
    if hash == s.synced.get() {
        return;
    }
    let name = Location::Remote { server: s.server.clone(), path: s.remote.clone() }.name();
    let conn = match crate::conn::get(&s.server).await {
        Ok(c) => c,
        Err(e) => {
            ui.toast(&format!("Not uploaded: {e}"));
            return;
        }
    };
    // Has the server copy changed since we downloaded it?
    let (c, r) = (conn.clone(), s.remote.clone());
    let now = crate::rt::run(async move { c.session.stat(&r).await.ok().map(|a| (a.mtime, a.size)) }).await;
    if let Some(now) = now
        && now != s.baseline.get() {
            match ui.ask_changed(name.clone(), s.server.label()).await {
                Changed::Overwrite => {}
                Changed::UseServer => {
                    let (c, r, l) = (conn.clone(), s.remote.clone(), s.local.clone());
                    let got = crate::rt::run(async move {
                        let pool = Pool::open(c.master.clone(), 1).await?;
                        transfer::get_file(&pool, &r, &l, &Options::default(), &std::sync::Arc::new(Progress::default())).await?;
                        let a = c.session.stat(&r).await?;
                        anyhow::Ok((a.mtime, a.size))
                    })
                    .await;
                    if let Ok(b) = got {
                        s.baseline.set(b);
                        s.synced.set(hash_file(&s.local).unwrap_or(0));
                        ui.toast(&format!("Reloaded “{name}” from the server"));
                    }
                    return;
                }
                Changed::Later => return,
            }
        }
    let (c, r, l) = (conn.clone(), s.remote.clone(), s.local.clone());
    let result = crate::rt::run(async move {
        let pool = Pool::open(c.master.clone(), 1).await?;
        // Keep the server file's permissions: upload without preserving local ones.
        let o = Options { preserve: false, ..Options::default() };
        transfer::put_file(&pool, &l, &r, &o, &std::sync::Arc::new(Progress::default())).await?;
        let a = c.session.stat(&r).await?;
        anyhow::Ok((a.mtime, a.size))
    })
    .await;
    match result {
        Ok(b) => {
            s.baseline.set(b);
            s.synced.set(hash);
            ui.toast(&format!("Saved “{name}” to {}", s.server.label()));
            if let Some(parent) = (Location::Remote { server: s.server.clone(), path: s.remote.clone() }).parent() {
                ui.refresh(&parent);
            }
        }
        Err(e) => ui.toast(&format!("Not uploaded: {e:#}")),
    }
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
    let Some(code) = ["code", "codium", "code-oss"].into_iter().find(|c| crate::util::find_program(c).is_some()) else {
        return Err("VS Code was not found (code, codium or code-oss in PATH)".into());
    };
    let args: Vec<String> = match loc {
        Location::Local(p) => vec![p.display().to_string()],
        Location::Remote { server, path } => vec!["--folder-uri".into(), format!("vscode-remote://{}{}", remote_authority(server), path)],
    };
    crate::util::app_command(code).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ()).map_err(|e| format!("Can't start {code}: {e}"))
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
    fn working_copies() {
        let p = working_copy(&Server::new("prod"), "/var/www/app/index.php");
        assert!(p.ends_with("shellship/edit/prod/var/www/app/index.php"));
    }
}
