//! The C interface (see cpp/bridge.h for the same declarations in C).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::rc::Rc;
use std::sync::OnceLock;

use shellship_model::askpass::Prompts;
use shellship_model::browser::{Browser, Event};
use shellship_model::secrets::{LocalFuture, Owner, SecretStore};
use shellship_model::settings;
use shellship_model::vfs::{FileEntry, Location};
use tokio::sync::oneshot;

/// What the Qt application provides, as C function pointers.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ShellShipHost {
    /// Any thread: arrange for `shellship_poll` to be called on the UI thread.
    pub wake: extern "C" fn(),
    /// UI thread: call `shellship_timer_fired(id)` after `ms` milliseconds.
    pub timer: extern "C" fn(id: u64, ms: u32),
    /// Any thread: move a local path to the trash. Returns null, or an error
    /// message allocated with malloc (Rust frees it).
    pub trash: extern "C" fn(path: *const c_char) -> *mut c_char,
    /// UI thread: show an ssh prompt; answer with `shellship_prompt_reply(req, …)`
    /// (not for PROMPT_NOTICE). `kind` is one of the PROMPT_ values.
    pub prompt: extern "C" fn(req: u64, kind: i32, host: *const c_char, text: *const c_char, can_remember: bool, for_key: bool),
    /// UI thread: something happened to browser `id`; `kind` is one of the
    /// EVENT_ values, `text` the selection (LOADED) or the error (FAILED).
    pub event: extern "C" fn(id: u64, kind: i32, text: *const c_char),
    /// UI thread: a short message (a toast in the status bar).
    pub toast: extern "C" fn(text: *const c_char),
    /// UI thread: open a local file with the desktop's default application.
    pub open_default: extern "C" fn(path: *const c_char),
    /// UI thread: whether a Secret Service (KWallet, GNOME Keyring…) is there.
    pub secret_available: extern "C" fn() -> bool,
    /// UI thread: look up a secret by attributes ("key\x1fvalue" pairs joined
    /// by "\x1e"); answer with `shellship_secret_reply(req, found, secret)`.
    pub secret_lookup: extern "C" fn(req: u64, attributes: *const c_char),
    /// UI thread: store a secret; answer with `shellship_secret_reply(req, ok, error)`.
    pub secret_store: extern "C" fn(req: u64, label: *const c_char, attributes: *const c_char, secret: *const c_char),
}

static HOST: OnceLock<ShellShipHost> = OnceLock::new();

pub(crate) fn host() -> &'static ShellShipHost {
    HOST.get().expect("shellship_init was not called")
}

// ---- strings ----------------------------------------------------------------------------

pub(crate) fn out(s: impl Into<Vec<u8>>) -> *mut c_char {
    let mut v: Vec<u8> = s.into();
    v.retain(|&b| b != 0);
    CString::new(v).expect("no NUL bytes").into_raw()
}

/// A C string argument (null reads as empty).
pub(crate) unsafe fn arg(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

/// Free a string Rust returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_free(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}

// ---- start and stop ------------------------------------------------------------------------

struct QtPlatform;

impl shellship_model::platform::Platform for QtPlatform {
    fn trash(&self, path: &Path) -> Result<(), String> {
        let p = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        let err = (host().trash)(p.as_ptr());
        if err.is_null() {
            return Ok(());
        }
        let msg = unsafe { CStr::from_ptr(err) }.to_string_lossy().into_owned();
        unsafe { libc::free(err.cast()) };
        Err(msg)
    }
}

/// Started by ssh as its askpass program: answer and return the exit code;
/// -1 for a normal start. Call first, before Qt.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_askpass_main() -> i32 {
    shellship_model::askpass::client_main().unwrap_or(-1)
}

/// Install the host, the executor and the platform; start the askpass listener.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_init(h: *const ShellShipHost) {
    let h = unsafe { &*h };
    let _ = HOST.set(*h);
    shellship_model::exec::install(crate::exec::QtLoop);
    shellship_model::platform::install(QtPlatform);
    shellship_model::askpass::start(QtPrompts, HostKeyring);
    shellship_model::conn::watch(|server, status| {
        if status == shellship_model::conn::Status::Online
            && let Some(text) = shellship_model::protocol::notice(server)
        {
            crate::ops::toast(&text);
        }
        true
    });
    crate::ops::start();
}

/// At quit: save the queue and break off the transfers, close server connections, remove the askpass socket.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_shutdown() {
    shellship_model::jobs::quit();
    shellship_model::conn::close_all();
    shellship_model::askpass::remove_socket();
}

// ---- ssh prompts ----------------------------------------------------------------------------

pub const PROMPT_NOTICE: i32 = 0;
pub const PROMPT_CONFIRM: i32 = 1;
pub const PROMPT_HOST_KEY: i32 = 2;
pub const PROMPT_SECRET: i32 = 3;
/// An edited server file changed on the server: reply ok with "mine" or "server" (not ok: later).
pub const PROMPT_CHANGED: i32 = 4;

type Reply = (bool, String, bool);

thread_local! {
    static PENDING: RefCell<HashMap<u64, oneshot::Sender<Reply>>> = RefCell::new(HashMap::new());
    static NEXT_REQ: Cell<u64> = const { Cell::new(1) };
}

pub(crate) fn ask(kind: i32, host_name: &str, text: &str, can_remember: bool, for_key: bool) -> oneshot::Receiver<Reply> {
    let (tx, rx) = oneshot::channel();
    let req = NEXT_REQ.with(|n| {
        let r = n.get();
        n.set(r + 1);
        r
    });
    PENDING.with(|p| p.borrow_mut().insert(req, tx));
    let (h, t) = (CString::new(host_name).unwrap_or_default(), CString::new(text).unwrap_or_default());
    (host().prompt)(req, kind, h.as_ptr(), t.as_ptr(), can_remember, for_key);
    rx
}

/// The answer to prompt `req`: accepted or not, the text typed, and whether
/// to remember it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_prompt_reply(req: u64, ok: bool, text: *const c_char, remember: bool) {
    let text = unsafe { arg(text) };
    if let Some(tx) = PENDING.with(|p| p.borrow_mut().remove(&req)) {
        let _ = tx.send((ok, text, remember));
    }
}

struct QtPrompts;

impl Prompts for QtPrompts {
    fn notice(&self, host_name: &str, text: &str) {
        let (h, t) = (CString::new(host_name).unwrap_or_default(), CString::new(text).unwrap_or_default());
        (host().prompt)(0, PROMPT_NOTICE, h.as_ptr(), t.as_ptr(), false, false);
    }
    fn confirm(&self, host_name: String, text: String) -> LocalFuture<bool> {
        let rx = ask(PROMPT_CONFIRM, &host_name, &text, false, false);
        Box::pin(async move { rx.await.is_ok_and(|r| r.0) })
    }
    fn host_key(&self, host_name: String, text: String) -> LocalFuture<bool> {
        let rx = ask(PROMPT_HOST_KEY, &host_name, &text, false, false);
        Box::pin(async move { rx.await.is_ok_and(|r| r.0) })
    }
    fn secret(&self, host_name: String, prompt: String, can_remember: bool, for_key: bool) -> LocalFuture<Option<(String, bool)>> {
        // Remembering is offered only when a keyring is there.
        let rx = ask(PROMPT_SECRET, &host_name, &prompt, can_remember && (host().secret_available)(), for_key);
        Box::pin(async move { rx.await.ok().filter(|r| r.0).map(|r| (r.1, r.2)) })
    }
}

/// The keyring through the host (Secret Service over QtDBus).
pub(crate) struct HostKeyring;

thread_local! {
    static SECRET_REPLIES: RefCell<HashMap<u64, oneshot::Sender<(bool, String)>>> = RefCell::new(HashMap::new());
}

fn attributes(owner: &Owner) -> CString {
    let joined = owner.attributes().into_iter().map(|(k, v)| format!("{k}\u{1f}{v}")).collect::<Vec<_>>().join("\u{1e}");
    CString::new(joined.replace('\0', "")).unwrap_or_default()
}

fn secret_request() -> (u64, oneshot::Receiver<(bool, String)>) {
    let (tx, rx) = oneshot::channel();
    let req = NEXT_REQ.with(|n| {
        let r = n.get();
        n.set(r + 1);
        r
    });
    SECRET_REPLIES.with(|p| p.borrow_mut().insert(req, tx));
    (req, rx)
}

/// The answer to `secret_lookup` (found, secret) or `secret_store` (ok, error).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_secret_reply(req: u64, ok: bool, text: *const c_char) {
    let text = unsafe { arg(text) };
    if let Some(tx) = SECRET_REPLIES.with(|p| p.borrow_mut().remove(&req)) {
        let _ = tx.send((ok, text));
    }
}

impl SecretStore for HostKeyring {
    fn lookup(&self, owner: Owner) -> LocalFuture<Option<String>> {
        let (req, rx) = secret_request();
        (host().secret_lookup)(req, attributes(&owner).as_ptr());
        Box::pin(async move { rx.await.ok().filter(|r| r.0).map(|r| r.1) })
    }
    fn store(&self, owner: Owner, secret: String) -> LocalFuture<Result<(), String>> {
        let (req, rx) = secret_request();
        let label = CString::new(owner.label()).unwrap_or_default();
        let secret = CString::new(secret).unwrap_or_default();
        (host().secret_store)(req, label.as_ptr(), attributes(&owner).as_ptr(), secret.as_ptr());
        Box::pin(async move {
            match rx.await {
                Ok((true, _)) => Ok(()),
                Ok((false, e)) => Err(e),
                Err(_) => Err("no answer from the keyring".into()),
            }
        })
    }
}

// ---- browsers (one per tab) -----------------------------------------------------------------

pub const EVENT_MOVED: i32 = 0;
pub const EVENT_LOADING: i32 = 1;
pub const EVENT_LOADED: i32 = 2;
pub const EVENT_FAILED: i32 = 3;
/// More sizes of folders, see shellship_browser_size.
pub const EVENT_SIZES: i32 = 4;
/// The name, colour or pin of the tab.
pub const EVENT_LOOK: i32 = 5;
pub const EVENT_CHANGED: i32 = 6;
/// For id 0: the transfer queue changed.
pub const EVENT_JOBS: i32 = 10;
/// For id 0: a folder changed (text: its encoded location); reload tabs showing it.
pub const EVENT_REFRESH: i32 = 11;
/// For id 0: keys, the agent or known_hosts changed (text: "passphrase:<path>" after a passphrase change).
pub const EVENT_KEYS: i32 = 12;
/// For id 0: Compare finished (text: an error, or null).
/// For id 0: a request finished (text: "req\t<result>").
pub const EVENT_DONE: i32 = 14;
/// For id 0: a folder listing is ready (text: "req" or "req\t<error>").
pub const EVENT_LISTED: i32 = 15;
/// For id 0: settings changed (text: which kind, a `settings::Change`).
pub const EVENT_SETTINGS: i32 = 16;
/// For id 0: a window for a command's output (text: "number\t<title>"), more
/// output for it, and how the command ended.
pub const EVENT_OUTPUT_OPENS: i32 = 17;
pub const EVENT_OUTPUT: i32 = 18;
pub const EVENT_OUTPUT_ENDS: i32 = 19;
/// For id 0: all transfers have ended: "failed (0 or 1)\tthen\ttext", see
/// `shellship_model::afterwards::Ended`; `then` as in shellship_then.
pub const EVENT_ENDED: i32 = 20;
/// For id 0: a log that is followed has new lines (text: which one, 0 or 1).
pub const EVENT_LOG: i32 = 21;

thread_local! {
    static BROWSERS: RefCell<HashMap<u64, Rc<Browser>>> = RefCell::new(HashMap::new());
    static NEXT_BROWSER: Cell<u64> = const { Cell::new(1) };
}

pub(crate) fn browser(id: u64) -> Option<Rc<Browser>> {
    BROWSERS.with(|b| b.borrow().get(&id).cloned())
}

pub(crate) fn browsers() -> Vec<(u64, Rc<Browser>)> {
    BROWSERS.with(|b| b.borrow().iter().map(|(id, b)| (*id, b.clone())).collect())
}

/// A location from its encoded form (null or invalid: the home folder).
unsafe fn location(enc: *const c_char) -> Location {
    Location::decode(&unsafe { arg(enc) }).unwrap_or_else(Location::home)
}

/// A browser at `encoded` (null: home), which can be a stored tab. Nothing loads until `shellship_browser_reload`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_browser_new(encoded: *const c_char) -> u64 {
    let id = NEXT_BROWSER.with(|n| {
        let i = n.get();
        n.set(i + 1);
        i
    });
    let text = unsafe { arg(encoded) };
    let (look, at) = shellship_model::tablook::split(&text);
    crate::tabs::start(id, look);
    let b = Browser::new(Location::decode(at).unwrap_or_else(Location::home));
    b.listen(move |e| {
        let (kind, text) = match e {
            Event::Moved => (EVENT_MOVED, None),
            Event::Loading => (EVENT_LOADING, None),
            Event::Loaded { select } => (EVENT_LOADED, select),
            Event::Changed => (EVENT_CHANGED, None),
            Event::Sizes => (EVENT_SIZES, None),
            Event::Failed { message, .. } => (EVENT_FAILED, Some(message)),
        };
        let text = text.map(|t| CString::new(t.replace('\0', "")).unwrap_or_default());
        (host().event)(id, kind, text.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()));
    });
    BROWSERS.with(|m| m.borrow_mut().insert(id, b));
    id
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_free(id: u64) {
    BROWSERS.with(|m| m.borrow_mut().remove(&id));
    crate::views::forget(id);
    crate::tabs::forget(id);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_browser_navigate(id: u64, encoded: *const c_char) {
    if let Some(b) = browser(id) {
        b.navigate(unsafe { location(encoded) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_back(id: u64) {
    if let Some(b) = browser(id) {
        b.back();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_forward(id: u64) {
    if let Some(b) = browser(id) {
        b.forward();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_up(id: u64) {
    if let Some(b) = browser(id) {
        b.up();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_reload(id: u64) {
    if let Some(b) = browser(id) {
        b.reload_now();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_can_go_back(id: u64) -> bool {
    browser(id).is_some_and(|b| b.can_go_back())
}

/// Open listing entry `i`: a folder is entered (returns null); a file's
/// encoded location is returned.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_open(id: u64, i: u32) -> *mut c_char {
    match browser(id).and_then(|b| b.open(i as usize)) {
        Some(file) => out(file.encode()),
        None => std::ptr::null_mut(),
    }
}

/// The location, encoded (for navigate and new tabs).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_encoded(id: u64) -> *mut c_char {
    out(browser(id).map(|b| b.location().encode()).unwrap_or_default())
}

/// The location as shown: "/home/u" or "server:/path".
#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_display(id: u64) -> *mut c_char {
    out(browser(id).map(|b| b.location().display()).unwrap_or_default())
}

/// The device the tab names: "Local", or the server.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_device(id: u64) -> *mut c_char {
    out(browser(id).map(|b| shellship_model::browser::device_name(&b.location())).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_remote(id: u64) -> bool {
    browser(id).is_some_and(|b| b.location().server().is_some())
}

/// The path bar: crumbs from the root down. Returns their number.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_crumb_count(id: u64) -> u32 {
    browser(id).map_or(0, |b| b.location().crumbs().len() as u32)
}

/// Crumb `i`: its label ("/" for the root, "~" while a server tab finds its
/// login folder) and its encoded location. Both must be freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_browser_crumb(id: u64, i: u32, label: *mut *mut c_char, encoded: *mut *mut c_char) -> bool {
    let Some(b) = browser(id) else { return false };
    let crumbs = b.location().crumbs();
    let Some((name, target)) = crumbs.get(i as usize) else { return false };
    let text = if i == 0 {
        if target.path_string().is_empty() { "~".to_string() } else { "/".to_string() }
    } else {
        name.clone()
    };
    unsafe {
        *label = out(text);
        *encoded = out(target.encode());
    }
    true
}

/// One listing entry. Strings are owned: free them with `shellship_entry_clear`.
#[repr(C)]
pub struct ShellShipEntry {
    pub name: *mut c_char,
    pub owner: *mut c_char,
    pub group: *mut c_char,
    pub size: u64,
    /// Unix time, valid when `has_mtime`.
    pub mtime: i64,
    pub mode: u32,
    pub has_mtime: bool,
    pub has_mode: bool,
    pub is_dir: bool,
    pub is_link: bool,
    pub hidden: bool,
    pub executable: bool,
    /// Colour tags, comma-separated.
    pub tags: *mut c_char,
    pub created: i64,
    pub accessed: i64,
    pub has_created: bool,
    pub has_accessed: bool,
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_browser_entry_count(id: u64) -> u32 {
    browser(id).map_or(0, |b| b.entries().len() as u32)
}

/// The text for the size of entry `i`, which a folder can get later, and the bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_browser_size(id: u64, i: u32, bytes: *mut u64) -> *mut c_char {
    let Some(b) = browser(id) else { return std::ptr::null_mut() };
    let entries = b.entries();
    let Some(e) = entries.get(i as usize) else { return std::ptr::null_mut() };
    // SAFETY: `bytes` is a variable of the caller.
    unsafe { *bytes = e.size };
    out(e.size_text())
}

fn fill(e: &FileEntry) -> ShellShipEntry {
    ShellShipEntry {
        name: out(e.name.clone()),
        owner: out(e.owner.clone().unwrap_or_default()),
        group: out(e.group.clone().unwrap_or_default()),
        size: e.size,
        mtime: e.mtime.unwrap_or(0),
        mode: e.mode.unwrap_or(0),
        has_mtime: e.mtime.is_some(),
        has_mode: e.mode.is_some(),
        is_dir: e.is_dir,
        is_link: e.is_link,
        hidden: e.is_hidden(),
        executable: e.executable(),
        tags: out(e.tags.join(",")),
        created: e.created.unwrap_or(0),
        accessed: e.accessed.unwrap_or(0),
        has_created: e.created.is_some(),
        has_accessed: e.accessed.is_some(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_browser_entry(id: u64, i: u32, e: *mut ShellShipEntry) -> bool {
    let Some(b) = browser(id) else { return false };
    let entries = b.entries();
    let Some(entry) = entries.get(i as usize) else { return false };
    unsafe { *e = fill(entry) };
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_entry_clear(e: *mut ShellShipEntry) {
    let e = unsafe { &mut *e };
    for s in [&mut e.name, &mut e.owner, &mut e.group, &mut e.tags] {
        unsafe { shellship_free(*s) };
        *s = std::ptr::null_mut();
    }
}

// ---- formatting, settings, servers ------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn shellship_format_size(bytes: u64) -> *mut c_char {
    out(shellship_model::fmt::human_size(bytes))
}

/// "Today 09:14", "Yesterday 21:06" or "12 Dec 2026 11:05".
#[unsafe(no_mangle)]
pub extern "C" fn shellship_format_time(secs: i64) -> *mut c_char {
    out(shellship_model::fmt::time(Some(secs)))
}

/// "drwxr-xr-x".
#[unsafe(no_mangle)]
pub extern "C" fn shellship_format_mode(mode: u32, is_dir: bool, is_link: bool) -> *mut c_char {
    out(FileEntry { mode: Some(mode), is_dir, is_link, ..Default::default() }.perms())
}

/// Name order: case-insensitive, numbers by value (file2 < file10).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_natural_cmp(a: *const c_char, b: *const c_char) -> i32 {
    shellship_model::fmt::natural(&unsafe { arg(a) }, &unsafe { arg(b) }) as i32
}

/// A switch among the settings, by its option id ("show-hidden", "folders-first").
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_setting_bool(name: *const c_char) -> bool {
    shellship_model::options::get(&unsafe { arg(name) }).as_deref() == Some("true")
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_set_setting_bool(name: *const c_char, value: bool) {
    let _ = shellship_model::options::set(&unsafe { arg(name) }, if value { "true" } else { "false" });
}

/// Apply the date and size formats from the settings (call once at start).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_apply_settings() {
    shellship_model::fmt::apply(&settings::get());
}

/// The labels of all connections, one per line.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_servers() -> *mut c_char {
    out(shellship_model::places::servers().iter().map(|s| s.label()).collect::<Vec<_>>().join("\n"))
}

/// What to know before choosing the master password.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_keystore_hint() -> *mut c_char {
    out(shellship_model::keystore::HINT.to_string())
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_keystore_set_up_text() -> *mut c_char {
    out(shellship_model::keystore::set_up())
}

/// A location from a command-line argument (path, file://, sftp://…), encoded; null if not one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_location_from_uri(uri: *const c_char) -> *mut c_char {
    match Location::from_uri(&unsafe { arg(uri) }) {
        Some(l) => out(l.encode()),
        None => std::ptr::null_mut(),
    }
}

/// An icon that the user can choose, for `look::named`: "sign:<name>:<colour, or nothing>".
pub(crate) fn picture(sign: &shellship_model::signs::Sign) -> String {
    format!("sign:{}:{}", sign.icon, sign.rgb().unwrap_or_default())
}

/// Favorite places, then connections: one per line,
/// "name\tdetail\ticon name\tencoded location\tkind" (kind: place or server). A favorite can have a
/// location for each pane, see [`shellship_pair`].
#[unsafe(no_mangle)]
pub extern "C" fn shellship_places() -> *mut c_char {
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    let mut lines: Vec<String> = shellship_model::places::places()
        .into_iter()
        .map(|p| {
            // Breeze has another name for it.
            let usual = if p.right.is_some() { "view-split-left-right" } else { p.icon };
            let icon = if p.sign.icon.is_empty() { usual.into() } else { picture(&p.sign) };
            format!("{}\t{}\t{icon}\t{}\tplace", clean(&p.name), clean(&p.detail), clean(&p.id()))
        })
        .collect();
    for s in shellship_model::places::servers() {
        let loc = Location::Remote { server: s.clone(), path: String::new() };
        let icon = picture(&shellship_model::signs::of_server(&s));
        lines.push(format!("{}\t{}\t{icon}\t{}\tserver", clean(&shellship_model::sites::title(&s)), clean(&s.label()), clean(&loc.encode())));
    }
    out(lines.join("\n"))
}
