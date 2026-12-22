//! The C interface for the SSH Keys window and Compare and Sync.

use std::cell::RefCell;
use std::ffi::{CString, c_char};
use std::path::PathBuf;

use shellship_model::keys::{self, KeyType};
use shellship_model::keystore;
use shellship_model::sync::{self, Action, Diff, Meta, Mode, Opts};
use shellship_model::vfs::{Location, Server};

use crate::ffi::{EVENT_KEYS, EVENT_SYNC, arg, browser, host, out};

fn toast(text: &str) {
    let t = CString::new(text.replace('\0', "")).unwrap_or_default();
    (host().toast)(t.as_ptr());
}

/// Tell the Keys window to refresh; `text` "passphrase:<path>" after a
/// passphrase change (the saved one is then wrong).
fn keys_changed(text: Option<String>) {
    let t = text.map(|t| CString::new(t.replace('\0', "")).unwrap_or_default());
    (host().event)(0, EVENT_KEYS, t.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()));
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

// ---- keys -----------------------------------------------------------------------------------

/// The key store's keys and the key pairs in ~/.ssh, one per line:
/// "name\tid (the private path, or the fingerprint in the store)\ttype\t
/// comment\tfingerprint\tencrypted (1, 0, - for a public key only, or s for
/// the key store)\tin agent (1/0)".
#[unsafe(no_mangle)]
pub extern "C" fn shellship_keys() -> *mut c_char {
    let agent = keys::agent_fingerprints().unwrap_or_default();
    let lines: Vec<String> = keys::all_keys()
        .iter()
        .map(|k| {
            let enc = match k.encrypted {
                Some(true) => "1",
                Some(false) => "0",
                None if k.in_store => "s",
                None => "-",
            };
            format!(
                "{}\t{}\t{}\t{}\t{}\t{enc}\t{}",
                clean(&k.name()),
                clean(&k.id()),
                keys::type_label(&k.kind),
                clean(&k.comment),
                k.fingerprint,
                u8::from(agent.contains(&k.fingerprint))
            )
        })
        .collect();
    out(lines.join("\n"))
}

/// Keys the agent holds; -1 when no agent runs.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_agent_count() -> i32 {
    keys::agent_fingerprints().map_or(-1, |a| a.len() as i32)
}

fn key_at(path: &str) -> Option<keys::Key> {
    keys::all_keys().into_iter().find(|k| k.id() == path)
}

/// The public key line of the key at `path`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_key_public(path: *const c_char) -> *mut c_char {
    out(key_at(&unsafe { arg(path) }).map(|k| k.public_line).unwrap_or_default())
}

/// Add to the agent (or remove); it may ask for the passphrase.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_key_agent(path: *const c_char, add: bool) {
    let p = PathBuf::from(unsafe { arg(path) });
    shellship_model::exec::spawn_local(async move {
        let r = shellship_model::rt::blocking(move || if add { keys::agent_add(&p) } else { keys::agent_remove(&p) }).await;
        match r {
            Ok(()) => toast(if add { "Added to the agent" } else { "Removed from the agent" }),
            Err(e) => toast(&e),
        }
        keys_changed(None);
    });
}

/// Key types for New Key: "label\tdefault file name" per line, in KeyType order.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_key_types() -> *mut c_char {
    out(KeyType::ALL.iter().map(|k| format!("{}\t{}", k.label(), k.file())).collect::<Vec<_>>().join("\n"))
}

/// ~/.ssh.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_ssh_dir() -> *mut c_char {
    out(keys::ssh_dir().display().to_string())
}

/// "user@host", the usual key comment.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_key_default_comment() -> *mut c_char {
    let user = std::env::var("USER").unwrap_or_default();
    out(format!("{user}@{}", shellship_model::browser::device_name(&Location::home())))
}

/// Create a key (type index from shellship_key_types).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_key_generate(kind: u32, file: *const c_char, comment: *const c_char, passphrase: *const c_char) {
    let Some(&kind) = KeyType::ALL.get(kind as usize) else { return };
    let (file, comment, pass) = unsafe { (arg(file), arg(comment), arg(passphrase)) };
    let path = keys::ssh_dir().join(file);
    if kind == KeyType::Ed25519Sk {
        toast("Touch your security key when it blinks");
    }
    shellship_model::exec::spawn_local(async move {
        let p = path.clone();
        match shellship_model::rt::blocking(move || keys::generate(kind, &p, &comment, &pass)).await {
            Ok(()) => toast(&format!("Created {}", path.display())),
            Err(e) => toast(&format!("Can't create the key: {e}")),
        }
        keys_changed(None);
    });
}

/// Change (or set, or remove with an empty `new`) a key's passphrase.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_key_change_passphrase(path: *const c_char, old: *const c_char, new: *const c_char) {
    let (path, old, new) = unsafe { (arg(path), arg(old), arg(new)) };
    shellship_model::exec::spawn_local(async move {
        let p = PathBuf::from(&path);
        match shellship_model::rt::blocking(move || keys::change_passphrase(&p, &old, &new)).await {
            Ok(()) => {
                toast("Passphrase changed");
                keys_changed(Some(format!("passphrase:{path}")));
            }
            Err(e) => {
                toast(&format!("Not changed: {e}"));
                keys_changed(None);
            }
        }
    });
}

/// Install the public key on a server (alias, host or user@host[:port]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_key_install(path: *const c_char, server: *const c_char) {
    let (path, server) = unsafe { (arg(path), arg(server)) };
    let (Some(key), Some(server)) = (key_at(&path), Server::parse(&server)) else {
        toast("Enter a server");
        return;
    };
    toast(&format!("Installing on {}…", server.label()));
    shellship_model::exec::spawn_local(async move {
        match keys::install(&server, &key).await {
            Ok(()) => toast(&format!("Installed {} on {}", key.name(), server.label())),
            Err(e) => toast(&format!("Not installed: {e}")),
        }
    });
}

/// Move a key pair (private and .pub) to the Trash; null, or the error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_key_trash(path: *const c_char) -> *mut c_char {
    let private = PathBuf::from(unsafe { arg(path) });
    let mut errors = Vec::new();
    for p in [private.clone(), private.with_extension("pub")] {
        if p.exists()
            && let Err(e) = shellship_model::platform::get().trash(&p) {
                errors.push(format!("{}: {e}", p.display()));
            }
    }
    if errors.is_empty() { std::ptr::null_mut() } else { out(errors.join("\n")) }
}

// ---- the key store --------------------------------------------------------------------------

/// "state\ttext to show": off, new (no master password yet), locked or
/// unlocked; "off+" when it is off and has a file.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_keystore_state() -> *mut c_char {
    let state = keystore::state();
    let has_file = if state == keystore::State::Off && keystore::exists() { "+" } else { "" };
    out(format!("{}{has_file}\t{}", state.id(), clean(&keystore::describe())))
}

/// Run a change of the store, tell the user and refresh the window.
fn change<T>(work: impl Future<Output = Result<T, String>> + 'static, done: impl FnOnce(T) -> String + 'static) {
    shellship_model::exec::spawn_local(async move {
        match work.await {
            Ok(v) => {
                let text = done(v);
                if !text.is_empty() {
                    toast(&text);
                }
            }
            Err(e) => toast(&e),
        }
        keys_changed(None);
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_keystore_create(password: *const c_char) {
    change(keystore::create(unsafe { arg(password) }), |()| "The key store is ready".into());
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_keystore_unlock() {
    change(keystore::unlock(), |_| String::new());
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_keystore_lock() {
    keystore::lock();
    keys_changed(None);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_keystore_change_password(old: *const c_char, new: *const c_char) {
    let (old, new) = unsafe { (arg(old), arg(new)) };
    change(keystore::change_password(old, new), |()| "Master password changed".into());
}

/// Create a key in the store (type index from shellship_key_types).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_keystore_generate(kind: u32, comment: *const c_char) {
    let Some(&kind) = KeyType::ALL.get(kind as usize) else { return };
    change(keystore::generate(kind, unsafe { arg(comment) }), |()| "Created in the key store".into());
}

/// Copy a key file into the store; it may ask for the passphrase.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_keystore_import(path: *const c_char) {
    let path = unsafe { arg(path) };
    change(keystore::import(path.clone().into()), move |()| format!("Copied into the key store. {path} is still there"));
}

/// Write a key to `path` and `path.pub`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_keystore_export(id: *const c_char, path: *const c_char, passphrase: *const c_char) {
    let (id, path, pass) = unsafe { (arg(id), arg(path), arg(passphrase)) };
    change(keystore::export(id, path.clone().into(), pass), move |()| format!("Exported to {path}"));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_keystore_remove(id: *const c_char) {
    change(keystore::remove(unsafe { arg(id) }), |()| "Deleted from the key store".into());
}

/// Known hosts, one per line: "line number\thosts (empty when hashed)\tmarker\ttype\tfingerprint".
#[unsafe(no_mangle)]
pub extern "C" fn shellship_known_hosts() -> *mut c_char {
    let text = std::fs::read_to_string(keys::known_hosts_file()).unwrap_or_default();
    let lines: Vec<String> = keys::parse_known_hosts(&text)
        .iter()
        .map(|h| format!("{}\t{}\t{}\t{}\t{}", h.line, clean(h.hosts.as_deref().unwrap_or("")), clean(h.marker.as_deref().unwrap_or("")), keys::type_label(&h.kind), h.fingerprint))
        .collect();
    out(lines.join("\n"))
}

/// Remove known_hosts line `line`; null, or the error.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_forget_known_host(line: u32) -> *mut c_char {
    match keys::remove_known_host_lines(&keys::known_hosts_file(), &[line as usize]) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => out(e),
    }
}

// ---- compare and sync -------------------------------------------------------------------------

struct Compared {
    left: Location,
    right: Location,
    diffs: Vec<Diff>,
}

thread_local! {
    static COMPARED: RefCell<Option<Compared>> = const { RefCell::new(None) };
}

/// Compare the folders of browsers `left` and `right` (mode 0 left→right,
/// 1 right→left, 2 both ways). The result comes as EVENT_SYNC (text: an
/// error, or null); read it with shellship_sync_count/shellship_sync_item.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_sync_compare(left: u64, right: u64, mode: u32, subfolders: bool, hidden: bool, delete_orphans: bool, size_only: bool) {
    let (Some(l), Some(r)) = (browser(left), browser(right)) else { return };
    let (left, right) = (l.location(), r.location());
    let done = |err: Option<String>| {
        let t = err.map(|e| CString::new(e.replace('\0', "")).unwrap_or_default());
        (host().event)(0, EVENT_SYNC, t.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()));
    };
    if [&left, &right].iter().any(|l| matches!(l, Location::Remote { path, .. } if path.is_empty())) {
        done(Some("Wait until both folders have opened".into()));
        return;
    }
    let mode = [Mode::LeftToRight, Mode::RightToLeft, Mode::Both].get(mode as usize).copied().unwrap_or(Mode::LeftToRight);
    let opts = Opts { mode, delete_orphans: delete_orphans && mode != Mode::Both, size_only };
    shellship_model::exec::spawn_local(async move {
        let (a, b) = (sync::scan(&left, subfolders, hidden).await, sync::scan(&right, subfolders, hidden).await);
        match (a, b) {
            (Ok(a), Ok(b)) => {
                let diffs = sync::compare(&a, &b, &opts);
                COMPARED.with(|c| *c.borrow_mut() = Some(Compared { left, right, diffs }));
                done(None);
            }
            (Err(e), _) | (_, Err(e)) => done(Some(format!("Can't compare: {e}"))),
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_sync_count() -> u32 {
    COMPARED.with(|c| c.borrow().as_ref().map_or(0, |c| c.diffs.len() as u32))
}

fn describe(m: Option<Meta>) -> String {
    match m {
        None => "—".into(),
        Some(m) if m.is_dir => "folder".into(),
        Some(m) => format!("{} · {}", shellship_model::fmt::human_size(m.size), shellship_model::fmt::time(m.mtime)),
    }
}

/// Difference `i`: "relative path\taction\treason\tleft\tright\tsize", action
/// one of copy-right, copy-left, delete-right, delete-left, conflict; size is
/// what a copy moves (bytes).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_sync_item(i: u32) -> *mut c_char {
    COMPARED.with(|c| {
        let c = c.borrow();
        let Some(d) = c.as_ref().and_then(|c| c.diffs.get(i as usize)) else { return std::ptr::null_mut() };
        let action = match d.action {
            Action::CopyRight => "copy-right",
            Action::CopyLeft => "copy-left",
            Action::DeleteRight => "delete-right",
            Action::DeleteLeft => "delete-left",
            Action::Conflict => "conflict",
        };
        let size = match d.action {
            Action::CopyRight => d.left.map_or(0, |m| m.size),
            Action::CopyLeft => d.right.map_or(0, |m| m.size),
            _ => 0,
        };
        let rel = format!("{}{}", d.rel, if d.is_dir { "/" } else { "" });
        out(format!("{}\t{action}\t{}\t{}\t{}\t{size}", clean(&rel), d.reason, describe(d.left), describe(d.right)))
    })
}

/// Queue the chosen differences (indices) as jobs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_sync_run(idx: *const u32, n: u32) {
    let idx = if idx.is_null() || n == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(idx, n as usize) } };
    COMPARED.with(|c| {
        let c = c.borrow();
        let Some(c) = c.as_ref() else { return };
        let chosen: Vec<Diff> = idx.iter().filter_map(|&i| c.diffs.get(i as usize)).filter(|d| d.action != Action::Conflict).cloned().collect();
        sync::queue(&chosen, &c.left, &c.right);
    });
}
