//! ShellShip's encrypted key store in the app: the setting, its state, and what
//! the SSH Keys window does with it. Connections reach its keys through
//! ShellShip's own ssh-agent (`shellship_core::agent`), whichever engine they use.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use shellship_core::agent::{self, Keys};
use shellship_core::keystore::Store;
use shellship_core::native::keys as native;
use shellship_core::native::prompt::Prompter;
use shellship_core::ssh::Target;

use crate::keys::{Key, KeyType};
use crate::settings::{self, Change};

/// Shown with the setting.
pub const HINT: &str = "Private keys in one file, encrypted under a master password. Set it up in SSH Keys (Ctrl+Shift+K)";

/// The server name in the store's prompts; the dialogs know it.
pub const PROMPT_HOST: &str = "Key Store";

pub fn keys() -> &'static Arc<Keys> {
    static KEYS: OnceLock<Arc<Keys>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let store = Store::new(crate::util::data_dir().join("shellship/keystore"));
        Arc::new(Keys::new(store, Prompter { env: crate::askpass::env(PROMPT_HOST), silent: false }))
    })
}

fn store() -> &'static Store {
    &keys().store
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    /// On, without a master password yet.
    New,
    Locked,
    Unlocked,
}

impl State {
    pub fn id(self) -> &'static str {
        match self {
            State::Off => "off",
            State::New => "new",
            State::Locked => "locked",
            State::Unlocked => "unlocked",
        }
    }
}

/// Is there a store, whether or not it is on?
pub fn exists() -> bool {
    store().exists()
}

pub fn state() -> State {
    if !settings::get().key_store {
        State::Off
    } else if !store().exists() {
        State::New
    } else if store().is_unlocked() {
        State::Unlocked
    } else {
        State::Locked
    }
}

/// The state in a sentence.
pub fn describe() -> String {
    match state() {
        State::Off => "Keeps private keys in one file, encrypted under a master password.".into(),
        State::New => "Choose a master password to start it.".into(),
        s => match store().list() {
            Err(e) => format!("{e:#}"),
            Ok(l) => {
                let n = match l.len() {
                    0 => "no keys yet".to_string(),
                    1 => "1 key".to_string(),
                    n => format!("{n} keys"),
                };
                match s {
                    State::Locked => format!("Locked · {n}. ShellShip asks for the master password when a server takes one of them."),
                    _ => format!("Unlocked · {n}"),
                }
            }
        },
    }
}

fn text<T>(r: anyhow::Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("{e:#}"))
}

/// Start the store with its master password, and turn it on.
pub async fn create(password: String) -> Result<(), String> {
    text(crate::rt::blocking(move || store().create(&password)).await)?;
    turn(true);
    Ok(())
}

pub fn turn(on: bool) {
    settings::update(Change::Session, |s| s.key_store = on);
    if !on {
        store().lock();
    }
}

pub fn lock() {
    store().lock();
}

/// Ask for the master password if the store is locked. False: cancelled.
pub async fn unlock() -> Result<bool, String> {
    text(crate::rt::run(keys().unlock()).await)
}

/// Unlocked, or why not.
async fn opened() -> Result<(), String> {
    if unlock().await? { Ok(()) } else { Err("The key store stays locked".into()) }
}

pub async fn change_password(old: String, new: String) -> Result<(), String> {
    match text(crate::rt::blocking(move || store().change_password(&old, &new)).await)? {
        true => Ok(()),
        false => Err("The current master password is wrong".into()),
    }
}

/// The store's keys, for the list of keys. Their names are their comments.
pub fn list() -> Vec<Key> {
    if matches!(state(), State::Off | State::New) {
        return Vec::new();
    }
    let keys = store().list().unwrap_or_default();
    keys.iter().filter_map(|k| Key::stored(&k.to_openssh().ok()?)).collect()
}

/// A new key that never leaves the store.
pub async fn generate(kind: KeyType, comment: String) -> Result<(), String> {
    let kind = kind.native().ok_or("Keys on a security key can't be kept in the key store")?;
    opened().await?;
    text(crate::rt::blocking(move || store().add(native::new_key(kind, "")?, &comment)).await)
}

/// Copy a key file into the store.
pub async fn import(path: PathBuf) -> Result<(), String> {
    opened().await?;
    let ask = Prompter { env: crate::askpass::env(PROMPT_HOST), silent: false };
    let r = crate::rt::run(async move {
        let (key, comment) = native::read(&path, &ask).await?;
        let name = || path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let comment = if comment.is_empty() { name() } else { comment };
        store().add(key, &comment)
    });
    text(r.await)
}

/// Write a key of the store to `path` (and `path.pub`).
pub async fn export(fingerprint: String, path: PathBuf, passphrase: String) -> Result<(), String> {
    opened().await?;
    let r = crate::rt::blocking(move || {
        let key = store().by_fingerprint(&fingerprint).ok_or_else(|| anyhow::anyhow!("The key is not in the key store"))?;
        native::save_pair(&key, &path, &passphrase)
    });
    text(r.await)
}

pub async fn remove(fingerprint: String) -> Result<(), String> {
    opened().await?;
    text(crate::rt::blocking(move || store().remove(&fingerprint)).await)
}

// ---- connections --------------------------------------------------------------------------------

/// ShellShip's agent sockets, by the user's agent behind them.
static SOCKETS: Mutex<Option<HashMap<Option<PathBuf>, PathBuf>>> = Mutex::new(None);

fn socket(upstream: Option<PathBuf>) -> std::io::Result<PathBuf> {
    let mut sockets = SOCKETS.lock().unwrap();
    let sockets = sockets.get_or_insert_default();
    if let Some(p) = sockets.get(&upstream) {
        return Ok(p.clone());
    }
    let path = crate::askpass::socket_dir().join(format!("agent-{}-{}.sock", std::process::id(), sockets.len()));
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    tokio::spawn(agent::serve(listener, keys().clone(), upstream.clone()));
    sockets.insert(upstream, path.clone());
    Ok(path)
}

pub(crate) fn remove_sockets() {
    for p in SOCKETS.lock().unwrap().take().into_iter().flat_map(HashMap::into_values) {
        let _ = std::fs::remove_file(p);
    }
}

/// Is there a store for new connections to use?
pub(crate) fn in_use() -> bool {
    matches!(state(), State::Locked | State::Unlocked)
}

/// Put ShellShip's agent before the user's for this connection. On the runtime.
pub(crate) async fn attach(target: &mut Target) -> std::io::Result<()> {
    let usual = std::env::var_os("SSH_AUTH_SOCK").filter(|s| !s.is_empty()).map(PathBuf::from);
    // The configuration may name another agent for this server.
    let t = target.clone();
    let theirs = tokio::task::spawn_blocking(move || shellship_core::native::config::resolve(&t).map(|c| c.agent)).await?;
    // The option is for this server, the variable for its jump hosts.
    let own = socket(theirs.unwrap_or_else(|_| usual.clone()))?;
    target.options.push(identity_agent(&own));
    target.env.push(("SSH_AUTH_SOCK".into(), socket(usual)?.display().to_string()));
    Ok(())
}

fn identity_agent(path: &Path) -> String {
    format!("IdentityAgent=\"{}\"", path.display().to_string().replace('%', "%%"))
}
