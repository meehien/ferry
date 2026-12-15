//! Edit in your editor. A server file is downloaded to a working copy
//! (`~/.cache/shellship/edit/<server>/<path>`), opened in the editor, and every
//! save is uploaded back. Before each upload ShellShip checks that the server
//! copy is still the one it downloaded; if someone else changed it, it asks.
//! Local files simply open in the editor. "Open in VS Code" opens a folder,
//! on servers through VS Code's Remote-SSH.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use shellship_core::transfer::{self, Options, Pool, Progress};
use gtk::{gio, glib};

use crate::pane::Ctx;
use crate::settings;
use crate::vfs::{Location, Server};

/// The editor command: the setting, or VS Code if installed, or None (the
/// desktop's default application).
fn editor_template() -> Option<Vec<String>> {
    let s = settings::get().editor;
    let s = s.trim();
    if s.is_empty() || s == "auto" {
        for code in ["code", "codium", "code-oss"] {
            if glib::find_program_in_path(code).is_some() {
                return Some(vec![code.into(), "{file}".into()]);
            }
        }
        return None;
    }
    let argv: Vec<String> = glib::shell_parse_argv(s).ok()?.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if argv.iter().any(|a| a.contains("{file}")) { Some(argv) } else { Some(argv.into_iter().chain(["{file}".to_string()]).collect()) }
}

/// What opens a file: the editor from Settings > Editing, or the desktop's
/// default application for its type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum With {
    Editor,
    DefaultApp,
}

fn launch(ctx: &Rc<Ctx>, path: &Path, with: With) {
    let template = if with == With::Editor { editor_template() } else { None };
    match template {
        Some(t) => {
            let argv: Vec<String> = t.iter().map(|a| a.replace("{file}", &path.display().to_string())).collect();
            if let Err(e) = Command::new(&argv[0]).args(&argv[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                ctx.toast(&format!("Can't start {}: {e}", argv[0]));
            }
        }
        None => {
            let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
            let window = ctx.toasts.root().and_downcast::<gtk::Window>();
            let ctx = ctx.clone();
            glib::spawn_future_local(async move {
                if let Err(e) = launcher.launch_future(window.as_ref()).await
                    && !e.matches(gtk::DialogError::Dismissed) {
                        ctx.toast(&format!("Can't open the file: {}", e.message()));
                    }
            });
        }
    }
}

/// The Edit button: the editor, for local and server files.
pub fn edit(ctx: &Rc<Ctx>, loc: &Location) {
    open(ctx, loc, With::Editor);
}

/// Open a file with the editor or the default application. A server file is
/// downloaded to a working copy first, and saves are uploaded either way.
pub fn open(ctx: &Rc<Ctx>, loc: &Location, with: With) {
    match loc {
        Location::Local(p) => launch(ctx, p, with),
        Location::Remote { server, path } => edit_remote(ctx, server.clone(), path.clone(), with),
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
    _monitor: RefCell<Option<gio::FileMonitor>>,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<(Server, String), Rc<Session>>> = RefCell::new(HashMap::new());
}

fn working_copy(server: &Server, remote: &str) -> PathBuf {
    let safe_host: String = server.label().chars().map(|c| if c == '/' { '_' } else { c }).collect();
    glib::user_cache_dir().join("shellship").join("edit").join(safe_host).join(remote.trim_start_matches('/'))
}

fn hash_file(p: &Path) -> Option<u64> {
    let data = std::fs::read(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    Some(h.finish())
}

fn edit_remote(ctx: &Rc<Ctx>, server: Server, remote: String, with: With) {
    let key = (server.clone(), remote.clone());
    if let Some(s) = SESSIONS.with(|m| m.borrow().get(&key).cloned()) {
        // Already being edited: just bring the editor back.
        launch(ctx, &s.local, with);
        return;
    }
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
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
                ctx.toast(&format!("Can't download “{name}”: {e}"));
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
            _monitor: RefCell::new(None),
        });
        watch(&ctx, &session);
        SESSIONS.with(|m| m.borrow_mut().insert((server.clone(), remote), session));
        launch(&ctx, &local, with);
        ctx.toast(&format!("Editing “{name}”: saves are uploaded to {}", server.label()));
    });
}

/// Watch the working copy's folder (editors often save by replacing the file).
fn watch(ctx: &Rc<Ctx>, s: &Rc<Session>) {
    let Some(dir) = s.local.parent() else { return };
    let Ok(monitor) = gio::File::for_path(dir).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, None::<&gio::Cancellable>) else { return };
    let name = s.local.file_name().map(|n| n.to_os_string());
    let (weak, ctx) = (Rc::downgrade(s), Rc::downgrade(ctx));
    let pending = Rc::new(Cell::new(false));
    monitor.connect_changed(move |_, file, other, event| {
        let ours = |f: Option<&gio::File>| f.and_then(|f| f.basename()).map(|b| b.into_os_string()) == name;
        let relevant = matches!(event, gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Created | gio::FileMonitorEvent::MovedIn | gio::FileMonitorEvent::Renamed | gio::FileMonitorEvent::Changed)
            && (ours(Some(file)) || ours(other));
        if !relevant || pending.replace(true) {
            return;
        }
        let (weak, ctx, pending) = (weak.clone(), ctx.clone(), pending.clone());
        // Wait for the editor to finish writing.
        glib::timeout_add_local_once(Duration::from_millis(600), move || {
            pending.set(false);
            if let (Some(s), Some(c)) = (weak.upgrade(), ctx.upgrade())
                && settings::get().upload_on_save {
                    upload(&c, &s);
                }
        });
    });
    s._monitor.replace(Some(monitor));
}

fn upload(ctx: &Rc<Ctx>, s: &Rc<Session>) {
    if s.busy.replace(true) {
        s.again.set(true);
        return;
    }
    let (ctx, s) = (ctx.clone(), s.clone());
    glib::spawn_future_local(async move {
        sync(&ctx, &s).await;
        s.busy.set(false);
        if s.again.replace(false) {
            upload(&ctx, &s);
        }
    });
}

async fn sync(ctx: &Rc<Ctx>, s: &Rc<Session>) {
    let Some(hash) = hash_file(&s.local) else { return };
    if hash == s.synced.get() {
        return;
    }
    let name = Location::Remote { server: s.server.clone(), path: s.remote.clone() }.name();
    let conn = match crate::conn::get(&s.server).await {
        Ok(c) => c,
        Err(e) => {
            ctx.toast(&format!("Not uploaded: {e}"));
            return;
        }
    };
    // Has the server copy changed since we downloaded it?
    let (c, r) = (conn.clone(), s.remote.clone());
    let now = crate::rt::run(async move { c.session.stat(&r).await.ok().map(|a| (a.mtime, a.size)) }).await;
    if let Some(now) = now
        && now != s.baseline.get() {
            let d = adw::AlertDialog::builder()
                .heading(format!("“{name}” Changed on {}", s.server.label()))
                .body("Someone changed the server copy after you opened it. Overwrite it with your version, or replace your version with the server's?")
                .build();
            d.add_responses(&[("later", "Decide Later"), ("server", "Use Server Version"), ("mine", "Overwrite Server")]);
            d.set_response_appearance("mine", adw::ResponseAppearance::Destructive);
            d.set_close_response("later");
            match d.choose_future(ctx.toasts.root().as_ref()).await.as_str() {
                "mine" => {}
                "server" => {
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
                        ctx.toast(&format!("Reloaded “{name}” from the server"));
                    }
                    return;
                }
                _ => return,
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
            ctx.toast(&format!("Saved “{name}” to {}", s.server.label()));
            if let Some(parent) = (Location::Remote { server: s.server.clone(), path: s.remote.clone() }).parent() {
                ctx.refresh(&parent);
            }
        }
        Err(e) => ctx.toast(&format!("Not uploaded: {e:#}")),
    }
}

// ---- open a folder in VS Code ---------------------------------------------------------

/// Hex form of `{"hostName":…,"user":…,"port":…}`, for hosts that need a
/// port or user VS Code can't take from ~/.ssh/config.
fn remote_authority(server: &Server) -> String {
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
pub fn open_folder_in_vscode(ctx: &Rc<Ctx>, loc: &Location) {
    let Some(code) = ["code", "codium", "code-oss"].into_iter().find(|c| glib::find_program_in_path(c).is_some()) else {
        ctx.toast("VS Code was not found (code, codium or code-oss in PATH)");
        return;
    };
    let args: Vec<String> = match loc {
        Location::Local(p) => vec![p.display().to_string()],
        Location::Remote { server, path } => vec!["--folder-uri".into(), format!("vscode-remote://{}{}", remote_authority(server), path)],
    };
    if let Err(e) = Command::new(code).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        ctx.toast(&format!("Can't start {code}: {e}"));
    }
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
