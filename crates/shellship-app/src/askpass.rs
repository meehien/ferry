//! ssh's prompts as ShellShip dialogs.
//!
//! Every ssh that ShellShip starts gets `SSH_ASKPASS` = ShellShip's own binary and
//! `SSH_ASKPASS_REQUIRE=force`, so OpenSSH never reads from a terminal. When
//! ssh needs a password, a key passphrase, a one-time code or a host-key
//! decision, it runs `shellship "<prompt>"`; that process ([`client_main`])
//! passes the prompt over a private Unix socket to the running app, which
//! shows a dialog (or answers from the keyring) and sends the reply back.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use crate::keyring::Owner;

const SOCKET_VAR: &str = "SHELLSHIP_ASKPASS_SOCKET";
const HOST_VAR: &str = "SHELLSHIP_ASKPASS_HOST";

fn socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("shellship").join(format!("askpass-{}.sock", std::process::id()))
}

/// Environment for ssh processes connecting to `host`.
pub fn env(host: &str) -> Vec<(String, String)> {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "shellship".into());
    vec![
        ("SSH_ASKPASS".into(), exe),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        (SOCKET_VAR.into(), socket_path().display().to_string()),
        (HOST_VAR.into(), host.into()),
    ]
}

// ---- the askpass process ------------------------------------------------------

fn put(w: &mut impl Write, s: &str) -> std::io::Result<()> {
    w.write_all(&(s.len() as u32).to_be_bytes())?;
    w.write_all(s.as_bytes())
}

/// If this process was started by ssh as its askpass program, ask the app and
/// return the exit code; otherwise None (a normal start).
pub fn client_main() -> Option<i32> {
    let socket = std::env::var(SOCKET_VAR).ok()?;
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let host = std::env::var(HOST_VAR).unwrap_or_default();
    let kind = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    let run = || -> std::io::Result<Option<String>> {
        let mut s = std::os::unix::net::UnixStream::connect(&socket)?;
        put(&mut s, &host)?;
        put(&mut s, &prompt)?;
        put(&mut s, &kind)?;
        let mut ok = [0u8; 1];
        s.read_exact(&mut ok)?;
        let mut len = [0u8; 4];
        s.read_exact(&mut len)?;
        let mut answer = vec![0; u32::from_be_bytes(len) as usize];
        s.read_exact(&mut answer)?;
        Ok((ok[0] == 1).then(|| String::from_utf8_lossy(&answer).into_owned()))
    };
    Some(match run() {
        Ok(Some(answer)) => {
            println!("{answer}");
            0
        }
        Ok(None) => 1,
        Err(e) => {
            eprintln!("shellship askpass: {e}");
            1
        }
    })
}

// ---- the app side ----------------------------------------------------------------

struct Request {
    host: String,
    prompt: String,
    kind: String,
    reply: oneshot::Sender<Option<String>>,
}

async fn get(s: &mut tokio::net::UnixStream) -> std::io::Result<String> {
    let len = s.read_u32().await? as usize;
    if len > 64 * 1024 {
        return Err(std::io::Error::other("prompt too long"));
    }
    let mut buf = vec![0; len];
    s.read_exact(&mut buf).await?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Listen for askpass requests and answer them with dialogs, one at a time.
pub fn start() {
    let (tx, mut rx) = mpsc::unbounded_channel::<Request>();
    let path = socket_path();
    crate::rt::spawn(async move {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let _ = std::fs::remove_file(&path);
        let listener = match tokio::net::UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("shellship: askpass socket {}: {e}", path.display());
                return;
            }
        };
        while let Ok((mut stream, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let (Ok(host), Ok(prompt), Ok(kind)) = (get(&mut stream).await, get(&mut stream).await, get(&mut stream).await) else { return };
                let (reply, answer) = oneshot::channel();
                if tx.send(Request { host, prompt, kind, reply }).is_err() {
                    return;
                }
                let answer = answer.await.ok().flatten();
                let mut out = vec![u8::from(answer.is_some())];
                let text = answer.unwrap_or_default();
                out.extend((text.len() as u32).to_be_bytes());
                out.extend(text.as_bytes());
                let _ = stream.write_all(&out).await;
            });
        }
    });
    glib::spawn_future_local(async move {
        while let Some(req) = rx.recv().await {
            let answer = answer(&req.host, &req.prompt, &req.kind).await;
            let _ = req.reply.send(answer);
        }
    });
}

pub fn remove_socket() {
    let _ = std::fs::remove_file(socket_path());
}

fn parent() -> Option<gtk::Window> {
    gio::Application::default().and_downcast::<gtk::Application>().and_then(|a| a.active_window())
}

thread_local! {
    /// When the keyring last answered a prompt: asked again soon after means
    /// the saved secret was wrong, so ask the user instead.
    /// Secrets answered from the keyring: (owner, server) → when.
    static AUTO: RefCell<HashMap<(Owner, String), Instant>> = RefCell::new(HashMap::new());
}

#[derive(Debug, PartialEq)]
enum Kind {
    HostKey,
    Confirm,
    Notice,
    Secret { remember: bool },
}

fn classify(prompt: &str, kind: &str) -> Kind {
    let lower = prompt.to_ascii_lowercase();
    if kind == "none" {
        Kind::Notice
    } else if kind == "confirm" {
        Kind::Confirm
    } else if lower.contains("continue connecting") {
        Kind::HostKey
    } else {
        // One-time codes are not worth remembering.
        let one_time = ["code", "otp", "token", "verification", "duo", "pin"].iter().any(|w| lower.contains(w));
        Kind::Secret { remember: !one_time }
    }
}

async fn answer(host: &str, prompt: &str, kind: &str) -> Option<String> {
    let text = prompt.trim();
    match classify(text, kind) {
        Kind::Notice => {
            // e.g. "Confirm user presence for key …": ssh shows it while it waits.
            if let Some(w) = parent() {
                notice(&w, host, text);
            }
            Some(String::new())
        }
        Kind::Confirm => confirm(host, text).await.then(String::new),
        Kind::HostKey => host_key(host, text).await.then(|| "yes".to_string()),
        Kind::Secret { remember } => {
            // A key's passphrase is saved for the key, whatever the server.
            let legacy = Owner::Host { host: host.to_string(), prompt: text.to_string() };
            let owner = key_file(text).map(Owner::Key).unwrap_or_else(|| legacy.clone());
            // A saved secret the same server asks for again within a minute was
            // wrong: ask the user. (Another server using the same key is fine.)
            let auto_key = (owner.clone(), host.to_string());
            let recently = AUTO.with(|a| a.borrow().get(&auto_key).is_some_and(|t| t.elapsed() < Duration::from_secs(60)));
            if remember && !recently {
                let mut saved = crate::keyring::lookup(&owner).await;
                if saved.is_none() && owner != legacy {
                    // Saved per server by an earlier version: move it to the key.
                    saved = crate::keyring::lookup(&legacy).await;
                    if let Some(s) = &saved {
                        let _ = crate::keyring::store(&owner, s).await;
                    }
                }
                if let Some(saved) = saved {
                    AUTO.with(|a| a.borrow_mut().insert(auto_key, Instant::now()));
                    return Some(saved);
                }
            }
            AUTO.with(|a| a.borrow_mut().remove(&auto_key));
            let (secret, keep) = secret(host, text, remember, matches!(owner, Owner::Key(_))).await?;
            if keep
                && let Err(e) = crate::keyring::store(&owner, &secret).await {
                    eprintln!("shellship: keyring: {e}");
                }
            Some(secret)
        }
    }
}

fn notice(w: &gtk::Window, host: &str, text: &str) {
    let d = adw::AlertDialog::builder().heading(host).body(text).build();
    d.add_response("ok", "OK");
    d.present(Some(w));
    // ssh ends the prompt itself; close ours after a while.
    let d2 = d.clone();
    glib::timeout_add_local_once(Duration::from_secs(20), move || {
        d2.close();
    });
}

async fn confirm(host: &str, text: &str) -> bool {
    let d = adw::AlertDialog::builder().heading(host.to_string()).body(text).build();
    d.add_responses(&[("deny", "Deny"), ("allow", "Allow")]);
    d.set_response_appearance("allow", adw::ResponseAppearance::Suggested);
    d.set_close_response("deny");
    d.choose_future(parent().as_ref()).await == "allow"
}

/// "Are you sure you want to continue connecting?" as a trust dialog with the fingerprint.
async fn host_key(host: &str, text: &str) -> bool {
    let fingerprint = text.lines().find(|l| l.contains("fingerprint is")).map(|l| l.trim().trim_end_matches('.').to_string());
    let details: String = text.lines().filter(|l| !l.contains("continue connecting")).collect::<Vec<_>>().join("\n");
    let d = adw::AlertDialog::builder()
        .heading(format!("Trust {host}?"))
        .body("ShellShip has not connected to this server before. Compare the key fingerprint with the one your server administrator gave you. Once trusted, it is saved in your known_hosts file.")
        .build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    if let Some(f) = fingerprint {
        b.append(&gtk::Label::builder().label(f).selectable(true).wrap(true).wrap_mode(gtk::pango::WrapMode::Char).css_classes(["monospace"]).build());
    }
    let more = gtk::Expander::builder().label("Details").build();
    more.set_child(Some(&gtk::Label::builder().label(details).selectable(true).wrap(true).xalign(0.0).css_classes(["monospace", "caption"]).build()));
    b.append(&more);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("trust", "Trust and Connect")]);
    d.set_response_appearance("trust", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.choose_future(parent().as_ref()).await == "trust"
}

/// Password, passphrase or one-time code. Returns the secret and whether to save it.
/// The private key file an ssh prompt asks about: "Enter passphrase for key
/// '/home/u/.ssh/id_ed25519': ", "Enter passphrase for /home/u/.ssh/id_rsa: "
/// or "Enter PIN for ED25519-SK key /home/u/.ssh/id_ed25519_sk: ".
pub fn key_file(prompt: &str) -> Option<String> {
    let p = prompt.trim().trim_end_matches(':').trim();
    if let Some(i) = p.find(" key '") {
        let rest = &p[i + 6..];
        return rest.rfind('\'').map(|j| rest[..j].to_string()).filter(|s| !s.is_empty());
    }
    let lower = p.to_ascii_lowercase();
    if !(lower.starts_with("enter passphrase for ") || lower.starts_with("enter pin for ")) {
        return None;
    }
    // The path is the last word that looks like one.
    p.split_whitespace().last().filter(|w| w.starts_with('/') || w.starts_with('~')).map(String::from)
}

async fn secret(host: &str, prompt: &str, can_remember: bool, for_key: bool) -> Option<(String, bool)> {
    let lower = prompt.to_ascii_lowercase();
    let heading = if lower.contains("passphrase") {
        "Unlock SSH Key".to_string()
    } else if lower.contains("password") {
        format!("Password for {host}")
    } else {
        host.to_string()
    };
    let d = adw::AlertDialog::builder().heading(heading).body(prompt.trim_end_matches(':').trim()).build();
    let entry = gtk::PasswordEntry::builder().show_peek_icon(true).activates_default(true).build();
    let remember = gtk::CheckButton::builder()
        .label(if for_key { "Remember for this key in the keyring (all servers)" } else { "Remember in the keyring" })
        .active(false)
        .build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).build();
    b.append(&entry);
    if can_remember && crate::keyring::available().await {
        b.append(&remember);
    }
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("ok", "Connect")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let e = entry.clone();
    glib::idle_add_local_once(move || {
        e.grab_focus();
    });
    if d.choose_future(parent().as_ref()).await != "ok" {
        return None;
    }
    Some((entry.text().to_string(), remember.is_active()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts() {
        let hk = "The authenticity of host '[127.0.0.1]:2222' can't be established.\nED25519 key fingerprint is SHA256:x.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(classify(hk, ""), Kind::HostKey);
        assert_eq!(classify("deploy@prod's password: ", ""), Kind::Secret { remember: true });
        assert_eq!(classify("Enter passphrase for key '/home/u/.ssh/id_ed25519': ", ""), Kind::Secret { remember: true });
        assert_eq!(classify("Verification code: ", ""), Kind::Secret { remember: false });
        assert_eq!(classify("Allow use of key?", "confirm"), Kind::Confirm);
        assert_eq!(classify("Confirm user presence for key ED25519-SK", "none"), Kind::Notice);
    }

    #[test]
    fn key_files() {
        assert_eq!(key_file("Enter passphrase for key '/home/u/.ssh/id_ed25519': ").as_deref(), Some("/home/u/.ssh/id_ed25519"));
        assert_eq!(key_file("Enter passphrase for key '/home/u/my keys/work key': ").as_deref(), Some("/home/u/my keys/work key"));
        assert_eq!(key_file("Enter passphrase for /home/u/.ssh/id_rsa: ").as_deref(), Some("/home/u/.ssh/id_rsa"));
        assert_eq!(key_file("Enter PIN for ED25519-SK key /home/u/.ssh/id_ed25519_sk: ").as_deref(), Some("/home/u/.ssh/id_ed25519_sk"));
        assert_eq!(key_file("deploy@prod's password: "), None);
        assert_eq!(key_file("Verification code: "), None);
    }
}
