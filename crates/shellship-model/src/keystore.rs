//! ShellShip's encrypted key store in the app: the setting, its state, and what
//! the SSH Keys window does with it. Connections reach its keys through
//! ShellShip's own ssh-agent (`shellship_core::agent`), whichever engine they use.
//!
//! So does every other `ssh` of the user (a terminal, VS Code): `~/.ssh/config`
//! includes the file `ssh-config` in ShellShip's own folder, wherever the keys are. It names the agent while
//! ShellShip runs, and otherwise the key files, for which `ssh` asks for the passphrase itself.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use shellship_core::agent::{self, Keys};
use shellship_core::keystore::{Store, fingerprint};
use shellship_core::native::keys as native;
use shellship_core::native::prompt::Prompter;
use shellship_core::os;
use shellship_core::private::{goes_away, portable_dir};
use shellship_core::ssh::Target;

use crate::keys::{Key, KeyType};
use crate::places;
use crate::settings::{self, Change};

/// Shown with the setting.
pub const HINT: &str = "Private keys encrypted under one master password";

/// Shown before the master password is chosen.
pub fn set_up() -> String {
    let mut place = format!("The keys are kept in {}.", places::tilde(&store().dir()));
    if !goes_away(&store().dir()) {
        place.push_str(" ShellShip adds an Include line at the end of ~/.ssh/config, so that VS Code and ssh in a terminal can use them.");
    }
    format!("Choose the master password. Nobody can recover it: without it the keys in the store are lost, so export a copy of any key you can't replace.\n\n{place}")
}

/// The server name in the store's prompts; the dialogs know it.
pub const PROMPT_HOST: &str = "Key Store";

pub fn keys() -> &'static Arc<Keys> {
    static KEYS: OnceLock<Arc<Keys>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let own = settings::peek(|s| s.key_store_folder.clone());
        let store = Store::new(if own.is_empty() { usual_folder() } else { places::expand(&own) });
        Arc::new(Keys::new(store, Prompter { env: crate::askpass::env(PROMPT_HOST), silent: false }))
    })
}

/// ShellShip's own folder. It has the part of ssh's configuration, and the store when the user has not chosen a folder.
fn own_folder() -> PathBuf {
    portable_dir().map_or_else(|| os::data_dir().join("shellship"), PathBuf::from)
}

/// Where the store is when the user has not chosen a folder.
fn usual_folder() -> PathBuf {
    own_folder().join("keys")
}

/// Shown while no folder is chosen.
pub(crate) fn folder_hint() -> String {
    places::tilde(&usual_folder())
}

/// Take the store to another folder ("": the usual one).
pub(crate) fn move_to(folder: &str) -> Result<(), String> {
    let to = if folder.is_empty() { usual_folder() } else { places::expand(folder) };
    let from: Vec<PathBuf> = store().list().unwrap_or_default().into_iter().map(|e| e.path).collect();
    let now = text(store().move_to(&to))?;
    settings::update(Change::Session, |s| s.key_store_folder = if folder.is_empty() && now == to { String::new() } else { places::shorten(&now) });
    // Where another store was there already the keys have stayed.
    let moved: Vec<_> = from.into_iter().filter(|p| !p.exists()).filter_map(|p| Some((p.clone(), now.join(p.file_name()?)))).collect();
    crate::sites::keys_moved(&moved);
    crate::secrets::moved(moved);
    share()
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
        State::Off => "Off".into(),
        State::New => "No master password yet".into(),
        s => match store().list() {
            Err(e) => format!("{e:#}"),
            Ok(l) => {
                let n = match l.len() {
                    0 => "no keys yet".to_string(),
                    1 => "1 key".to_string(),
                    n => format!("{n} keys"),
                };
                format!("{} · {n}", if s == State::Locked { "Locked" } else { "Unlocked" })
            }
        },
    }
}

/// The buttons beside it: id and label.
#[must_use]
pub fn controls() -> Vec<(&'static str, &'static str)> {
    let on = |first| vec![first, ("password", "Change Password…"), ("off", "Turn Off")];
    match state() {
        State::Off if exists() => vec![("on", "Turn On")],
        State::Off | State::New => vec![("set-up", "Set Up…")],
        State::Locked => on(("unlock", "Unlock…")),
        State::Unlocked => on(("lock", "Lock")),
    }
}

fn text<T>(r: anyhow::Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("{e:#}"))
}

/// Start the store with its master password, and turn it on.
pub async fn create(password: String) -> Result<(), String> {
    text(crate::rt::blocking(move || store().create(&password)).await)?;
    turn(true)
}

/// Err: it is on or off, but `~/.ssh/config` could not be changed.
pub fn turn(on: bool) -> Result<(), String> {
    settings::update(Change::Session, |s| s.key_store = on);
    if !on {
        store().lock();
    }
    share()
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

/// ShellShip's own keys, also those that were imported without a master password.
pub fn list() -> Vec<Key> {
    let on = in_use();
    let keys = store().list().unwrap_or_default();
    keys.into_iter().filter_map(|k| Key::own(k.path, &k.public.to_openssh().ok()?, on)).collect()
}

/// A new key that never leaves the store.
pub async fn generate(kind: KeyType, comment: String) -> Result<(), String> {
    let (kind, name) = (kind.native().ok_or("Keys on a security key can't be kept in the key store")?, kind.file());
    opened().await?;
    text(crate::rt::blocking(move || store().add(native::new_key(kind, "")?, &comment, name)).await)?;
    share()
}

/// A key file that is to be imported: whether it needs a passphrase, or why it can't be read.
pub fn look_at(path: &Path) -> Result<bool, String> {
    text(native::is_locked(path))
}

/// Copy a key file to ShellShip's keys, of OpenSSH, PuTTY or another program. It gets the master password when the key store is on,
/// and otherwise keeps its passphrase, which can be saved. The result is the new file.
pub async fn import(path: PathBuf, passphrase: String, save: bool) -> Result<PathBuf, String> {
    let sealed = in_use();
    if sealed {
        opened().await?;
    }
    let pass = passphrase.clone();
    let (new, locked) = text(
        crate::rt::blocking(move || {
            let locked = native::is_locked(&path)?;
            let (key, comment) = native::open(&path, &pass)?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let comment = if comment.is_empty() { name.clone() } else { comment };
            let new = if sealed { store().add(key, &comment, &name)? } else { store().keep(key, &comment, &name, if locked { &pass } else { "" })? };
            anyhow::Ok((new, locked))
        })
        .await,
    )?;
    share()?;
    if locked && save && !sealed {
        crate::secrets::keep_for_key(&new, passphrase).await.map_err(|e| format!("The key was imported, but its passphrase can't be saved: {e}"))?;
    }
    Ok(new)
}

/// Write a key of the store to `path` (and `path.pub`).
pub async fn export(id: String, path: PathBuf, passphrase: String) -> Result<(), String> {
    opened().await?;
    let r = crate::rt::run(async move {
        let entry = store().list()?.into_iter().find(|e| fingerprint(&e.public) == id).ok_or_else(|| anyhow::anyhow!("The key is not in the key store"))?;
        let key = keys().private(&entry).await?.ok_or_else(|| anyhow::anyhow!("The key stays locked"))?;
        native::save_pair(&key, &path, &passphrase)
    });
    text(r.await)
}

/// Delete one of ShellShip's keys; connections that used it have none then.
pub async fn remove(id: String) -> Result<(), String> {
    if let Some(k) = list().into_iter().find(|k| k.id() == id) {
        crate::offer::forget(&k.private);
    }
    text(crate::rt::blocking(move || store().remove(&id)).await)?;
    share()
}

// ---- every other ssh ----------------------------------------------------------------------------

/// Where the other programs' `ssh` finds the agent: the same in every run.
fn shared_socket() -> PathBuf {
    os::socket(&crate::askpass::socket_dir(), "agent.sock")
}

/// At the end of `~/.ssh/config`: ssh takes the first value it finds, so the
/// user's own settings come first. The name of our file is in the last line.
const INCLUDE: &str = "\n# ShellShip's key store, for ssh in a terminal and in VS Code. Keep it at the end.\nMatch all\nInclude ";

/// The file as ssh reads it in an Include, also on Windows.
fn included(file: &Path) -> String {
    let text = file.display().to_string();
    format!("\"{}\"", if cfg!(windows) { text.replace('\\', "/") } else { text })
}

/// `~/.ssh/config` with the lines above for `file`, or without any. None: nothing to change.
fn with_include(before: &str, file: Option<&Path>) -> Option<String> {
    let mut text = before.to_string();
    while let Some(at) = text.find(INCLUDE) {
        let end = text[at + INCLUDE.len()..].find('\n').map_or(text.len(), |n| at + INCLUDE.len() + n + 1);
        text.replace_range(at..end, "");
    }
    if let Some(name) = file.map(included)
        && !text.lines().any(|l| l.trim() == format!("Include {name}"))
    {
        let end = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        text = format!("{text}{end}{INCLUDE}{name}\n");
    }
    (text != before).then_some(text)
}

/// A path between the quotes of `ssh`'s configuration.
fn quoted(p: &Path) -> String {
    let text = p.display().to_string().replace('%', "%%");
    if cfg!(windows) { text.replace('\\', "\\\\") } else { text }
}

/// The file `ssh-config`. `files`: the store's keys, then those ssh would try
/// without this list, as it replaces ssh's own.
fn ssh_config(socket: &Path, files: &[PathBuf]) -> String {
    let sock = quoted(socket);
    let runs = if cfg!(windows) {
        // `cmd` finds a pipe only with another \ before its name.
        format!("exec \"if exist {} (exit 0) else (exit 1)\"", sock.replacen("pipe\\\\", "pipe\\\\\\\\", 1))
    } else {
        // ssh-add ends with 2 if nobody answers there.
        // The user's shell runs this, whichever it is.
        format!("exec \"env 'SSH_AUTH_SOCK={sock}' sh -c 'ssh-add -l >/dev/null 2>&1; test $? -lt 2'\"")
    };
    let mut s = format!("# Written by ShellShip, which replaces it when the key store changes.\n# While ShellShip runs its agent has the keys.\nMatch {runs}\n    IdentityAgent \"{sock}\"\n");
    s.push_str(&format!("# Otherwise ssh asks for the master password as the keys' passphrase.\nMatch !{runs}\n"));
    for f in files {
        s.push_str(&format!("    IdentityFile \"{}\"\n", quoted(f)));
    }
    s
}

/// Write `text` whole, through a link too.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = path.canonicalize().unwrap_or_else(|_| path.into());
    #[cfg(unix)]
    let mode = std::fs::metadata(&path).map_or(0o600, |m| os::MetadataExt::mode(&m) & 0o777);
    #[cfg(windows)]
    let mode = 0o600;
    let mut tmp = path.clone().into_os_string();
    tmp.push(".shellship-new");
    let _ = std::fs::remove_file(&tmp);
    let written = (|| {
        let mut f = os::create(Path::new(&tmp), os::How::New, mode)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &path)
    })();
    written.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Other keys are for every connection now.
pub(crate) fn share_again() -> Result<(), String> {
    if in_use() { share() } else { Ok(()) }
}

/// Make the store's keys work in every other ssh, or no longer.
fn share() -> Result<(), String> {
    // The computer's own ssh is left alone: the store goes away with the disk.
    if goes_away(&store().dir()) {
        return Ok(());
    }
    let ssh = crate::keys::ssh_dir();
    let (config, own) = (ssh.join("config"), own_folder().join("ssh-config"));
    let on = in_use();
    let write = || -> std::io::Result<()> {
        if on {
            let mut files: Vec<PathBuf> = store().list().unwrap_or_default().into_iter().map(|e| e.path).filter(|p| crate::offer::for_all(p)).collect();
            if !files.is_empty() {
                files.extend(native::DEFAULT_NAMES.iter().map(|n| ssh.join(n)).filter(|p| p.exists() && crate::offer::for_all(p)));
            }
            let text = ssh_config(&shared_socket(), &files);
            os::make_private_dirs(&own_folder())?;
            if std::fs::read_to_string(&own).ok().as_deref() != Some(&text) {
                write_whole(&own, &text)?;
            }
        }
        let text = match std::fs::read_to_string(&config) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            r => r?,
        };
        if let Some(t) = with_include(&text, on.then_some(own.as_path())) {
            write_whole(&config, &t)?;
        }
        if !on {
            let _ = std::fs::remove_file(&own);
        }
        Ok(())
    };
    if on {
        crate::rt::spawn(async { listen() });
    }
    write().map_err(|e| match on {
        true => format!("VS Code and ssh in a terminal can't use the key store, because {} can't be changed ({e}). Add “Include {}” at its end", config.display(), included(&own)),
        false => format!("{} can't be changed ({e}). Remove “Include {}” from it", config.display(), included(&own)),
    })
}

/// At the start of the app.
pub(crate) fn start() {
    crate::offer::refresh();
    if in_use()
        && let Err(e) = share()
    {
        eprintln!("shellship: {e}");
    }
}

// ---- connections --------------------------------------------------------------------------------

/// What an agent of ShellShip's has: the user's agent behind it, whether the store is on, and which of the keys that are
/// kept for some connections it shows.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Has {
    upstream: Option<PathBuf>,
    store: bool,
    shown: Vec<PathBuf>,
}

/// ShellShip's agent sockets.
static SOCKETS: Mutex<Option<HashMap<Has, PathBuf>>> = Mutex::new(None);

fn usual_agent() -> Option<PathBuf> {
    os::usual_agent().filter(|p| *p != shared_socket())
}

fn serve(path: &Path, has: Has) -> std::io::Result<()> {
    shellship_core::private::make_dir(&crate::askpass::socket_dir())?;
    tokio::spawn(agent::serve(os::listen(path)?, has.store.then(|| keys().clone()), has.upstream, Arc::new(move |b| crate::offer::is_hidden(b, &has.shown))));
    Ok(())
}

/// Answer the other programs, unless another ShellShip does.
fn listen() {
    static OURS: Mutex<bool> = Mutex::new(false);
    let mut ours = OURS.lock().unwrap();
    let path = shared_socket();
    if *ours || os::is_open(&path) {
        return;
    }
    match serve(&path, Has { upstream: usual_agent(), store: true, shown: Vec::new() }) {
        Ok(()) => {
            *ours = true;
            SHARED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Err(e) => eprintln!("shellship: {}: {e}", path.display()),
    }
}

/// This process made the shared socket.
static SHARED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn socket(has: Has) -> std::io::Result<PathBuf> {
    let mut sockets = SOCKETS.lock().unwrap();
    let sockets = sockets.get_or_insert_default();
    if let Some(p) = sockets.get(&has) {
        return Ok(p.clone());
    }
    let path = os::socket(&crate::askpass::socket_dir(), &format!("agent-{}-{}.sock", std::process::id(), sockets.len()));
    serve(&path, has.clone())?;
    sockets.insert(has, path.clone());
    Ok(path)
}

pub(crate) fn remove_sockets() {
    if SHARED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        os::remove_socket(&shared_socket());
    }
    for p in SOCKETS.lock().unwrap().take().into_iter().flat_map(HashMap::into_values) {
        os::remove_socket(&p);
    }
}

/// Is there a store for new connections to use?
pub(crate) fn in_use() -> bool {
    matches!(state(), State::Locked | State::Unlocked)
}

/// Put ShellShip's agent before the user's for this connection, where it has something to add or to keep back. On the
/// runtime. `theirs`: the agent in the configuration for this server, if that could be read.
pub(crate) async fn attach(target: &mut Target, theirs: Option<Option<PathBuf>>, store: bool, shown: Vec<PathBuf>) -> std::io::Result<()> {
    if !store && !crate::offer::any_kept() {
        return Ok(());
    }
    let usual = usual_agent();
    // The option is for this server, the variable for its jump hosts.
    // The file `ssh-config` names ShellShip's own.
    let upstream = theirs.filter(|a| *a != Some(shared_socket())).unwrap_or_else(|| usual.clone());
    if store || upstream.is_some() {
        target.options.push(identity_agent(&socket(Has { upstream, store, shown })?));
    }
    if store || usual.is_some() {
        target.env.push(("SSH_AUTH_SOCK".into(), socket(Has { upstream: usual, store, shown: Vec::new() })?.display().to_string()));
    }
    Ok(())
}

fn identity_agent(path: &Path) -> String {
    format!("IdentityAgent=\"{}\"", quoted(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ssh and ShellShip's own reader get the path that was meant.
    #[test]
    fn paths_in_the_configuration() {
        let p = Path::new(if cfg!(windows) { r"\\.\pipe\shellship-1-agent 100%.sock" } else { "/run/a 100%/agent.sock" });
        let option = identity_agent(p);
        assert_eq!(shellship_core::native::config::words(option.split_once('=').unwrap().1), [p.display().to_string().replace('%', "%%")]);
        let text = ssh_config(p, &[p.into()]);
        assert_eq!(text.lines().filter(|l| l.ends_with(&format!("\"{}\"", quoted(p)))).count(), 2, "{text}");
        assert!(!cfg!(windows) || text.contains(r"if exist \\\\.\\pipe\\\\shellship-1"), "{text}");
    }

    #[test]
    fn include() {
        let (file, other) = (Path::new("/d/ShellShip data/ssh-config"), Path::new("/e/ssh-config"));
        for before in ["", "Host a\n  User b\n", "Host a"] {
            let on = with_include(before, Some(file)).unwrap();
            assert!(on.starts_with(before) && on.ends_with("Match all\nInclude \"/d/ShellShip data/ssh-config\"\n"), "{on}");
            assert_eq!(with_include(&on, Some(file)), None);
            let moved = with_include(&on, Some(other)).unwrap();
            assert!(moved.matches("Include").count() == 1 && moved.ends_with("Include \"/e/ssh-config\"\n"), "{moved}");
            let off = with_include(&on, None).unwrap();
            assert_eq!(off.trim_end(), before.trim_end());
            assert_eq!(with_include(&off, None), None);
        }
        assert_eq!(with_include("  Include \"/e/ssh-config\"\n", Some(other)), None, "put there by hand");
    }

    /// The ssh of this computer follows the Include, wherever the file is.
    #[test]
    fn ssh_reads_it() {
        let dir = shellship_core::private::new_temp_dir("shellship include").unwrap();
        let (config, own) = (dir.join("config"), dir.join("ssh-config"));
        write_whole(&own, &ssh_config(Path::new("nobody.sock"), &[dir.join("a key")])).unwrap();
        write_whole(&config, &with_include("Host box\n  User me\n", Some(&own)).unwrap()).unwrap();
        let Ok(out) = crate::util::tool("ssh").arg("-F").arg(&config).args(["-G", "box"]).stdin(std::process::Stdio::null()).output() else { return };
        let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
        assert!(text.contains("user me") && text.contains("a key"), "{text}{}", String::from_utf8_lossy(&out.stderr));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
