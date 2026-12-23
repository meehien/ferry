//! ssh's prompts, answered by the app.
//!
//! Every ssh that ShellShip starts gets `SSH_ASKPASS` = ShellShip's own binary and
//! `SSH_ASKPASS_REQUIRE=force`, so OpenSSH never reads from a terminal. When
//! ssh needs a password, a key passphrase, a one-time code or a host-key
//! decision, it runs `shellship "<prompt>"`; that process ([`client_main`])
//! passes the prompt over a private socket to the running app, which
//! answers from the keyring or asks the user through the front end's
//! [`Prompts`], and sends the reply back.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use shellship_core::os;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use crate::secrets::{LocalFuture, Owner, SecretStore};

/// The front end's dialogs for ssh's prompts.
pub trait Prompts {
    /// Information ssh shows while it waits (e.g. "Confirm user presence for
    /// key …"); it ends the prompt itself.
    fn notice(&self, host: &str, text: &str);
    /// Allow or deny (ssh-agent confirmation).
    fn confirm(&self, host: String, text: String) -> LocalFuture<bool>;
    /// Trust an unknown host key ("Are you sure you want to continue connecting?").
    fn host_key(&self, host: String, text: String) -> LocalFuture<bool>;
    /// A password, passphrase or one-time code: the secret, and whether to save
    /// it (offered only when `can_remember`; `for_key`: saved for the key file).
    fn secret(&self, host: String, prompt: String, can_remember: bool, for_key: bool) -> LocalFuture<Option<(String, bool)>>;
}

const SOCKET_VAR: &str = "SHELLSHIP_ASKPASS_SOCKET";
const HOST_VAR: &str = "SHELLSHIP_ASKPASS_HOST";

/// Private to the user, made at start.
pub(crate) fn socket_dir() -> PathBuf {
    shellship_core::private::runtime_dir()
}

fn socket_path() -> PathBuf {
    os::socket(&socket_dir(), &format!("askpass-{}.sock", std::process::id()))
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

async fn put(to: &mut os::Stream, s: &str) -> std::io::Result<()> {
    to.write_u32(s.len() as u32).await?;
    to.write_all(s.as_bytes()).await
}

/// If this process was started by ssh as its askpass program, or to show a
/// server's terminal, or as its way through a proxy, do that and return the exit code; otherwise None (a
/// normal start).
pub fn client_main() -> Option<i32> {
    if let Some(code) = crate::terminal_relay::client_main().or_else(crate::proxy::client_main) {
        return Some(code);
    }
    let socket = std::env::var(SOCKET_VAR).ok()?;
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let host = std::env::var(HOST_VAR).unwrap_or_default();
    let kind = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    let ask = async {
        let mut s = os::connect(socket.as_ref()).await?;
        for text in [&host, &prompt, &kind] {
            put(&mut s, text).await?;
        }
        let ok = s.read_u8().await? == 1;
        let mut answer = vec![0; s.read_u32().await? as usize];
        s.read_exact(&mut answer).await?;
        Ok(ok.then(|| String::from_utf8_lossy(&answer).into_owned()))
    };
    Some(match crate::rt::alone(ask) {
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

async fn get(s: &mut os::Stream) -> std::io::Result<String> {
    let len = s.read_u32().await? as usize;
    if len > 64 * 1024 {
        return Err(std::io::Error::other("prompt too long"));
    }
    let mut buf = vec![0; len];
    s.read_exact(&mut buf).await?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Listen for askpass requests and answer them, one at a time.
pub fn start(prompts: impl Prompts + 'static, store: impl SecretStore + 'static) {
    let (prompts, store): (Rc<dyn Prompts>, Rc<dyn SecretStore>) = (Rc::new(prompts), Rc::new(store));
    crate::secrets::install(store.clone());
    let (tx, mut rx) = mpsc::unbounded_channel::<Request>();
    let path = socket_path();
    crate::rt::spawn(async move {
        // Passwords go through this socket: no socket in a folder of others.
        if let Err(e) = shellship_core::private::make_dir(&socket_dir()) {
            eprintln!("shellship: {e}");
            return;
        }
        let mut listener = match os::listen(&path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("shellship: askpass socket {}: {e}", path.display());
                return;
            }
        };
        while let Ok(mut stream) = os::accept(&mut listener).await {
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
    crate::keystore::start();
    crate::exec::spawn_local(async move {
        while let Some(req) = rx.recv().await {
            let answer = answer(&*prompts, &*store, &req.host, &req.prompt, &req.kind).await;
            let _ = req.reply.send(answer);
        }
    });
}

pub fn remove_socket() {
    os::remove_socket(&socket_path());
    crate::terminal_relay::remove_socket();
    crate::keystore::remove_sockets();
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

async fn answer(prompts: &dyn Prompts, store: &dyn SecretStore, host: &str, prompt: &str, kind: &str) -> Option<String> {
    let text = prompt.trim();
    match classify(text, kind) {
        Kind::Notice => {
            prompts.notice(host, text);
            Some(String::new())
        }
        Kind::Confirm => prompts.confirm(host.into(), text.into()).await.then(String::new),
        Kind::HostKey => prompts.host_key(host.into(), text.into()).await.then(|| "yes".to_string()),
        Kind::Secret { remember } => {
            // A key's passphrase is saved for the key, whatever the server.
            // The key store's question is one, also when asked again.
            let question = if text.ends_with(shellship_core::agent::QUESTION) { shellship_core::agent::QUESTION } else { text };
            let legacy = Owner::Host { host: host.to_string(), prompt: question.to_string() };
            let owner = key_file(text).map(Owner::Key).unwrap_or_else(|| legacy.clone());
            // A saved secret the same server asks for again within a minute was
            // wrong: ask the user. (Another server using the same key is fine.)
            let auto_key = (owner.clone(), host.to_string());
            let recently = AUTO.with(|a| a.borrow().get(&auto_key).is_some_and(|t| t.elapsed() < Duration::from_secs(60)));
            if remember && !recently {
                let mut saved = store.lookup(owner.clone()).await;
                if saved.is_none() && owner != legacy {
                    // Saved per server by an earlier version: move it to the key.
                    saved = store.lookup(legacy.clone()).await;
                    if let Some(s) = &saved {
                        let _ = store.store(owner.clone(), s.clone()).await;
                    }
                }
                if let Some(saved) = saved {
                    AUTO.with(|a| a.borrow_mut().insert(auto_key, Instant::now()));
                    return Some(saved);
                }
            }
            AUTO.with(|a| a.borrow_mut().remove(&auto_key));
            let (secret, keep) = prompts.secret(host.into(), text.into(), remember, matches!(owner, Owner::Key(_))).await?;
            if keep
                && let Err(e) = store.store(owner, secret.clone()).await {
                    eprintln!("shellship: keyring: {e}");
                }
            Some(secret)
        }
    }
}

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
    let start = ["enter passphrase for ", "enter pin for "].into_iter().find(|s| lower.starts_with(s))?;
    // The path is all that follows, or the last word.
    let path = |w: &&str| w.starts_with('~') || w.starts_with('/') || std::path::Path::new(w).is_absolute();
    Some(&p[start.len()..]).filter(path).or_else(|| p.split_whitespace().last().filter(path)).map(String::from)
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
        assert_eq!(key_file("Enter passphrase for /home/u/my keys/id_rsa: ").as_deref(), Some("/home/u/my keys/id_rsa"));
        if cfg!(windows) {
            for p in [r"Enter passphrase for key 'C:\Users\M O\.ssh\id_rsa': ", r"Enter passphrase for C:\Users\M O\.ssh\id_rsa: "] {
                assert_eq!(key_file(p).as_deref(), Some(r"C:\Users\M O\.ssh\id_rsa"));
            }
        }
        assert_eq!(key_file("deploy@prod's password: "), None);
        assert_eq!(key_file("Verification code: "), None);
    }
}
