//! The C interface, continued: file operations, the transfer queue, editing,
//! settings, the session, favorites and Quick Open.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{CString, OsStr, c_char};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use shellship_model::edit::{Changed, EditUi, With};
use shellship_model::fileops::{self, Plan, Resolve};
use shellship_model::jobs::{self, Item, Op, State};
use shellship_model::secrets::LocalFuture;
use shellship_model::settings::{self, Change};
use shellship_model::vfs::Location;

use crate::ffi::{EVENT_JOBS, EVENT_REFRESH, PROMPT_CHANGED, arg, ask, browser, host, out};

pub(crate) fn toast(text: &str) {
    let t = CString::new(text.replace('\0', "")).unwrap_or_default();
    (host().toast)(t.as_ptr());
}

/// Entry indices from C.
unsafe fn indices<'a>(idx: *const u32, n: u32) -> &'a [u32] {
    if idx.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(idx, n as usize) } }
}

/// Items for entries `idx` of browser `id`.
fn items(id: u64, idx: &[u32]) -> Vec<Item> {
    let Some(b) = browser(id) else { return Vec::new() };
    let entries = b.entries();
    let chosen: Vec<_> = idx.iter().filter_map(|&i| entries.get(i as usize).cloned()).collect();
    fileops::items_in(&b.location(), &chosen)
}

fn names(id: u64) -> HashSet<String> {
    browser(id).map(|b| b.entries().iter().map(|e| e.name.clone()).collect()).unwrap_or_default()
}

/// Called from shellship_init.
pub(crate) fn start() {
    jobs::listen(|| {
        (host().event)(0, EVENT_JOBS, std::ptr::null());
        true
    });
    jobs::on_refresh(|loc| {
        let enc = CString::new(loc.encode().replace('\0', "")).unwrap_or_default();
        (host().event)(0, EVENT_REFRESH, enc.as_ptr());
    });
    jobs::watch_settings();
}

// ---- copy, move, delete ------------------------------------------------------------------

pub const TRANSFER_REFUSED: i32 = 0;
pub const TRANSFER_NOTHING: i32 = 1;
pub const TRANSFER_QUEUED: i32 = 2;
pub const TRANSFER_ASK: i32 = 3;

struct Pending {
    op: Op,
    items: Vec<Item>,
    dest: Location,
    taken: HashSet<String>,
}

thread_local! {
    static PLANS: RefCell<HashMap<u64, Pending>> = RefCell::new(HashMap::new());
    static NEXT_PLAN: Cell<u64> = const { Cell::new(1) };
}

/// Plan items into `dest`: queue, refuse (message in `heading`), or ask
/// (question in `heading`/`body`, answer with shellship_transfer_resolve(*plan, …)).
unsafe fn transfer_into(items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool, plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    match fileops::plan_transfer(items, &dest, &taken, is_move) {
        Plan::Refuse(why) => {
            unsafe { *heading = out(why) };
            TRANSFER_REFUSED
        }
        Plan::Nothing => TRANSFER_NOTHING,
        Plan::Go(op, items) => {
            jobs::add(op, items, Some(dest), false);
            TRANSFER_QUEUED
        }
        Plan::Ask { op, items, clashes } => {
            let title = match clashes.as_slice() {
                [one] => format!("“{one}” Already Exists"),
                many => format!("{} Items Already Exist", many.len()),
            };
            let mut list = clashes.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
            if clashes.len() > 6 {
                list.push_str(&format!(" and {} more", clashes.len() - 6));
            }
            let text = format!("In “{}”: {list}.\n\nReplace overwrites files and merges folders.", dest.name());
            let id = NEXT_PLAN.with(|n| {
                let i = n.get();
                n.set(i + 1);
                i
            });
            PLANS.with(|p| p.borrow_mut().insert(id, Pending { op, items, dest, taken }));
            unsafe {
                *plan = id;
                *heading = out(title);
                *body = out(text);
            }
            TRANSFER_ASK
        }
    }
}

/// Copy (or move) entries `idx` of browser `src` into browser `dst`'s folder.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_transfer(src: u64, idx: *const u32, n: u32, dst: u64, is_move: bool, plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    let Some(d) = browser(dst) else { return TRANSFER_NOTHING };
    let list = items(src, unsafe { indices(idx, n) });
    unsafe { transfer_into(list, d.location(), names(dst), is_move, plan, heading, body) }
}

/// A drop on browser `dst`: ShellShip's own payload (shellship_drag_payload) or local
/// paths, one per line.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_drop(dst: u64, payload: *const c_char, is_move: bool, plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    let Some(d) = browser(dst) else { return TRANSFER_NOTHING };
    let text = unsafe { arg(payload) };
    let list = fileops::decode_drag(&text).unwrap_or_else(|| {
        let files: Vec<PathBuf> = text.lines().filter(|l| l.starts_with('/')).map(PathBuf::from).collect();
        fileops::items_from_files(&files)
    });
    if list.is_empty() {
        return TRANSFER_NOTHING;
    }
    unsafe { transfer_into(list, d.location(), names(dst), is_move, plan, heading, body) }
}

/// The answer to a TRANSFER_ASK: 0 cancel, 1 skip, 2 keep both, 3 replace.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_transfer_resolve(plan: u64, how: i32) {
    let Some(p) = PLANS.with(|m| m.borrow_mut().remove(&plan)) else { return };
    let how = match how {
        1 => Resolve::Skip,
        2 => Resolve::KeepBoth,
        3 => Resolve::Replace,
        _ => return,
    };
    let items = fileops::resolve(p.items, &p.taken, how);
    if !items.is_empty() {
        jobs::add(p.op, items, Some(p.dest), false);
    }
}

/// ShellShip's drag payload for entries `idx` of browser `src`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_drag_payload(src: u64, idx: *const u32, n: u32) -> *mut c_char {
    out(fileops::encode_drag(&items(src, unsafe { indices(idx, n) })))
}

/// Deleting entries `idx`: true with a question to ask first (heading, body,
/// button), false when shellship_delete can go ahead.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_delete_question(id: u64, idx: *const u32, n: u32, permanent: bool, heading: *mut *mut c_char, body: *mut *mut c_char, button: *mut *mut c_char) -> bool {
    let Some(b) = browser(id) else { return false };
    let list: Vec<String> = items(id, unsafe { indices(idx, n) }).into_iter().map(|i| i.target_name).collect();
    match fileops::delete_plan(&list, &b.location(), permanent).1 {
        Some((h, t, k)) => {
            unsafe {
                *heading = out(h);
                *body = out(t);
                *button = out(k);
            }
            true
        }
        None => false,
    }
}

/// Queue deleting entries `idx` (local: to the trash unless `permanent`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_delete(id: u64, idx: *const u32, n: u32, permanent: bool) {
    let Some(b) = browser(id) else { return };
    let list = items(id, unsafe { indices(idx, n) });
    if list.is_empty() {
        return;
    }
    let trash = b.location().server().is_none() && !permanent;
    jobs::add(Op::Delete, list, None, trash);
}

// ---- new folder, rename ---------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn shellship_new_folder_name(id: u64) -> *mut c_char {
    out(fileops::new_folder_name(&names(id)))
}

/// What is wrong with `text` as a name in browser `id`'s folder; null if fine.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_name_problem(id: u64, text: *const c_char, initial: *const c_char, rename: bool) -> *mut c_char {
    let (t, i) = unsafe { (arg(text), arg(initial)) };
    match fileops::name_problem(t.trim(), &i, rename, &names(id)) {
        Some(p) => out(p),
        None => std::ptr::null_mut(),
    }
}

/// Create folder `name` in browser `id`'s folder, then select it (or toast the error).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_make_folder(id: u64, name: *const c_char) {
    let Some(b) = browser(id) else { return };
    let name = unsafe { arg(name) }.trim().to_string();
    shellship_model::exec::spawn_local(async move {
        match fileops::make_folder(&b.location().join(&name)).await {
            Ok(()) => b.reload_selecting(&name),
            Err(e) => toast(&format!("Can't create “{name}”: {e}")),
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_rename(id: u64, old: *const c_char, new: *const c_char) {
    let Some(b) = browser(id) else { return };
    let (old, new) = unsafe { (arg(old), arg(new).trim().to_string()) };
    shellship_model::exec::spawn_local(async move {
        match fileops::rename(&b.location(), &old, &new).await {
            Ok(()) => b.reload_selecting(&new),
            Err(e) => toast(&format!("Can't rename “{old}”: {e}")),
        }
    });
}

// ---- the transfer queue -----------------------------------------------------------------------

#[repr(C)]
pub struct ShellShipJob {
    pub id: u64,
    pub title: *mut c_char,
    pub status: *mut c_char,
    /// 0…1, or -1 when the total is not known yet.
    pub fraction: f64,
    /// 0 queued, 1 running, 2 paused, 3 done, 4 failed, 5 stopped.
    pub state: i32,
    /// 0 copy, 1 move, 2 delete.
    pub op: i32,
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_job_count() -> u32 {
    jobs::jobs().len() as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_job(i: u32, out_job: *mut ShellShipJob) -> bool {
    let all = jobs::jobs();
    let Some(j) = all.get(i as usize) else { return false };
    let state = match &*j.state.borrow() {
        State::Queued => 0,
        State::Running => 1,
        State::Paused => 2,
        State::Done => 3,
        State::Failed(_) => 4,
        State::Stopped => 5,
    };
    let op = match j.op {
        Op::Copy => 0,
        Op::Move => 1,
        Op::Delete => 2,
    };
    unsafe {
        *out_job = ShellShipJob { id: j.id, title: out(j.title()), status: out(jobs::status(j)), fraction: jobs::fraction(j).unwrap_or(-1.0), state, op };
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_job_clear(j: *mut ShellShipJob) {
    let j = unsafe { &mut *j };
    unsafe {
        crate::ffi::shellship_free(j.title);
        crate::ffi::shellship_free(j.status);
    }
    j.title = std::ptr::null_mut();
    j.status = std::ptr::null_mut();
}

/// 0 pause, 1 resume, 2 stop, 3 retry, 4 remove, 5 start now.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_job_action(id: u64, action: i32) {
    let Some(j) = jobs::jobs().into_iter().find(|j| j.id == id) else { return };
    match action {
        0 => jobs::pause(&j),
        1 => jobs::resume(&j),
        2 => jobs::stop(&j),
        3 => jobs::retry(&j),
        4 => jobs::remove(&j),
        5 => jobs::start_now(&j),
        _ => {}
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_jobs_clear_finished() {
    jobs::clear_finished();
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_jobs_pause_all(pause: bool) {
    if pause { jobs::pause_all() } else { jobs::resume_all() }
}

/// Jobs not finished (waiting, running or paused).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_jobs_active() -> u32 {
    jobs::jobs().iter().filter(|j| !j.state.borrow().finished()).count() as u32
}

// ---- opening and editing -----------------------------------------------------------------------

/// What shellship_model::edit needs, through the host.
struct Ui;

thread_local! {
    static UI: Rc<dyn EditUi> = Rc::new(Ui);
}

impl EditUi for Ui {
    fn toast(&self, text: &str) {
        toast(text);
    }
    fn refresh(&self, folder: &Location) {
        let enc = CString::new(folder.encode().replace('\0', "")).unwrap_or_default();
        (host().event)(0, EVENT_REFRESH, enc.as_ptr());
    }
    fn ask_changed(&self, name: String, server: String) -> LocalFuture<Changed> {
        let rx = ask(PROMPT_CHANGED, &server, &name, false, false);
        Box::pin(async move {
            match rx.await {
                Ok((true, t, _)) if t == "server" => Changed::UseServer,
                Ok((true, _, _)) => Changed::Overwrite,
                _ => Changed::Later,
            }
        })
    }
    fn watch_dir(&self, dir: &Path, changed: Box<dyn Fn(&OsStr)>) -> Option<Box<dyn std::any::Any>> {
        crate::watch::watch_dir(dir, changed)
    }
    fn open_default(&self, path: &Path) {
        let p = CString::new(path.as_os_str().as_encoded_bytes()).unwrap_or_default();
        (host().open_default)(p.as_ptr());
    }
}

/// Open a file: in the editor (`editor`) or with the default application;
/// server files through a working copy whose saves are uploaded.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_open_file(encoded: *const c_char, editor: bool) {
    let Some(loc) = Location::decode(&unsafe { arg(encoded) }) else { return };
    UI.with(|ui| shellship_model::edit::open(ui, &loc, if editor { With::Editor } else { With::DefaultApp }));
}

/// Whether a double-click edits (Settings > Editing) rather than opens.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_double_click_edits() -> bool {
    settings::get().double_click != "open"
}

/// A terminal in that folder; null, or the error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_open_terminal(encoded: *const c_char) -> *mut c_char {
    let Some(loc) = Location::decode(&unsafe { arg(encoded) }) else { return std::ptr::null_mut() };
    match shellship_model::terminal::open(&loc) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => out(e),
    }
}

/// That folder in VS Code (Remote-SSH on servers); null, or the error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_open_vscode(encoded: *const c_char) -> *mut c_char {
    let Some(loc) = Location::decode(&unsafe { arg(encoded) }) else { return std::ptr::null_mut() };
    match shellship_model::edit::open_folder_in_vscode(&loc) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => out(e),
    }
}

// ---- settings -------------------------------------------------------------------------------

/// A setting as text, by its settings-file name; null if unknown.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_setting(name: *const c_char) -> *mut c_char {
    let s = settings::get();
    let b = |v: bool| if v { "true".to_string() } else { "false".to_string() };
    let v = match unsafe { arg(name) }.as_str() {
        "show-hidden" => b(s.show_hidden),
        "parent-row" => b(s.parent_row),
        "folders-first" => b(s.folders_first),
        "relative-dates" => b(s.relative_dates),
        "binary-sizes" => b(s.binary_sizes),
        "confirm-delete" => b(s.confirm_delete),
        "restore-session" => b(s.restore_session),
        "confirm-quit" => b(s.confirm_quit),
        "front-end" => s.front_end,
        "ssh-engine" => s.ssh_engine,
        "key-store" => b(s.key_store),
        "at-once" => s.transfers_at_once.to_string(),
        "retries" => s.transfer_retries.to_string(),
        "upload-limit" => s.upload_limit.to_string(),
        "download-limit" => s.download_limit.to_string(),
        "tar-folders" => b(s.tar_folders),
        "terminal" => s.terminal,
        "terminal-custom" => s.terminal_custom,
        "editor" => s.editor,
        "upload-on-save" => b(s.upload_on_save),
        "double-click" => s.double_click,
        "view-mode" => s.view_mode,
        "highlight" => s.highlight,
        _ => return std::ptr::null_mut(),
    };
    out(v)
}

/// Change a setting (as shellship_setting names it); false if unknown or invalid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_set_setting(name: *const c_char, value: *const c_char) -> bool {
    let (name, value) = unsafe { (arg(name), arg(value)) };
    let on = value == "true";
    if name == "key-store" {
        if let Err(e) = shellship_model::keystore::turn(on) {
            toast(&e);
        }
        return true;
    }
    let num = value.parse::<u32>().ok();
    let change = match name.as_str() {
        "show-hidden" | "parent-row" | "folders-first" | "relative-dates" | "binary-sizes" => Change::Browsing,
        "at-once" | "retries" | "upload-limit" | "download-limit" | "tar-folders" | "confirm-delete" => Change::Transfers,
        "terminal" | "terminal-custom" | "editor" | "upload-on-save" | "double-click" => Change::Editing,
        "restore-session" | "confirm-quit" | "front-end" | "ssh-engine" | "view-mode" => Change::Session,
        "highlight" => Change::Theme,
        _ => return false,
    };
    if matches!(name.as_str(), "at-once" | "retries" | "upload-limit" | "download-limit") && num.is_none() {
        return false;
    }
    if name == "front-end" && !["auto", "gtk", "qt"].contains(&value.as_str()) {
        return false;
    }
    if name == "ssh-engine" && !shellship_model::engine::CHOICES.iter().any(|(id, _)| *id == value) {
        return false;
    }
    settings::update(change, |s| match name.as_str() {
        "show-hidden" => s.show_hidden = on,
        "parent-row" => s.parent_row = on,
        "folders-first" => s.folders_first = on,
        "relative-dates" => s.relative_dates = on,
        "binary-sizes" => s.binary_sizes = on,
        "confirm-delete" => s.confirm_delete = on,
        "restore-session" => s.restore_session = on,
        "confirm-quit" => s.confirm_quit = on,
        "front-end" => s.front_end = value.clone(),
        "ssh-engine" => s.ssh_engine = value.clone(),
        "at-once" => s.transfers_at_once = num.unwrap_or(3).clamp(1, 8),
        "retries" => s.transfer_retries = num.unwrap_or(0).min(10),
        "upload-limit" => s.upload_limit = num.unwrap_or(0),
        "download-limit" => s.download_limit = num.unwrap_or(0),
        "tar-folders" => s.tar_folders = on,
        "terminal" => s.terminal = value.clone(),
        "terminal-custom" => s.terminal_custom = value.clone(),
        "editor" => s.editor = value.clone(),
        "upload-on-save" => s.upload_on_save = on,
        "double-click" => s.double_click = if value == "open" { "open".into() } else { "edit".into() },
        "highlight" => s.highlight = if value.len() == 7 && value.starts_with('#') { value.clone() } else { String::new() },
        "view-mode" => s.view_mode = if ["icons", "columns"].contains(&value.as_str()) { value.clone() } else { "list".into() },
        _ => {}
    });
    if change == Change::Browsing {
        shellship_model::fmt::apply(&settings::get());
    }
    true
}

/// Terminals found on this system: "id\tlabel" per line.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_terminals() -> *mut c_char {
    out(shellship_model::terminal::installed().iter().map(|(id, label)| format!("{id}\t{label}")).collect::<Vec<_>>().join("\n"))
}

// ---- session and favorites ---------------------------------------------------------------------

/// Pane `pane`'s tabs from the last run (encoded, one per line; empty when
/// sessions are not restored), and the selected tab.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_session_tabs(pane: u32, selected: *mut u32) -> *mut c_char {
    let s = settings::get();
    let (tabs, sel) = if s.restore_session { s.session.get(pane as usize).cloned().unwrap_or_default() } else { Default::default() };
    unsafe { *selected = sel };
    out(tabs.join("\n"))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_session_active() -> u32 {
    settings::get().active_pane.min(1)
}

/// Save both panes' tabs (encoded, one per line), the selected tab of each, and the active pane.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_save_session(left: *const c_char, left_selected: u32, right: *const c_char, right_selected: u32, active: u32) {
    let lines = |t: String| t.lines().filter(|l| !l.is_empty()).map(String::from).collect::<Vec<_>>();
    let (l, r) = unsafe { (lines(arg(left)), lines(arg(right))) };
    settings::update(Change::Session, |s| {
        s.session = vec![(l, left_selected), (r, right_selected)];
        s.active_pane = active;
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_is_favorite(encoded: *const c_char) -> bool {
    let enc = unsafe { arg(encoded) };
    settings::get().favorites.contains(&enc)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_set_favorite(encoded: *const c_char, on: bool) {
    if let Some(loc) = Location::decode(&unsafe { arg(encoded) }) {
        shellship_model::places::set_favorite(&loc, on);
    }
}

/// A favorite for its edit form: "name\tserver\tport\tfolder" (server empty: this computer).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_favorite(encoded: *const c_char) -> *mut c_char {
    let enc = unsafe { arg(encoded) };
    let Some(loc) = Location::decode(&enc) else { return std::ptr::null_mut() };
    let name = settings::get().favorite_names.get(&enc).cloned().unwrap_or_else(|| shellship_model::places::default_name(&loc));
    let (host, port) = match loc.server() {
        Some(s) => (s.host.clone(), s.port.map(|p| p.to_string()).unwrap_or_default()),
        None => Default::default(),
    };
    out([name, host, port, loc.path_string()].map(|f| f.replace(['\t', '\n'], " ")).join("\t"))
}

/// Change a favorite in place. Returns null, or what is wrong with the form.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_edit_favorite(
    encoded: *const c_char,
    name: *const c_char,
    on_server: bool,
    server: *const c_char,
    port: *const c_char,
    folder: *const c_char,
    protocol: *const c_char,
) -> *mut c_char {
    let (enc, name, server, port, folder, protocol) = unsafe { (arg(encoded), arg(name), arg(server), arg(port), arg(folder), arg(protocol)) };
    let Some(old) = Location::decode(&enc) else { return std::ptr::null_mut() };
    match shellship_model::places::location_from_form(on_server, &server, &port, &folder) {
        Ok(new) => {
            shellship_model::places::replace_favorite(&old, &new, &name);
            if let Some(s) = new.server() {
                shellship_model::protocol::set(s, &protocol);
            }
            std::ptr::null_mut()
        }
        Err(e) => out(e),
    }
}

// ---- Quick Open ----------------------------------------------------------------------------------

thread_local! {
    static CANDIDATES: RefCell<Vec<shellship_model::quickopen::Cand>> = const { RefCell::new(Vec::new()) };
}

/// Collect Quick Open's candidates: browser `active`'s and `other`'s items,
/// favorites, servers, recent folders.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_quickopen_begin(active: u64, other: u64) {
    let panes: Vec<_> = [active, other].into_iter().filter_map(browser).map(|b| (b.location(), b.entries().clone())).collect();
    let mimes = |_: &shellship_model::vfs::FileEntry| String::new();
    let all = shellship_model::quickopen::candidates(&panes, mimes);
    CANDIDATES.with(|c| *c.borrow_mut() = all);
}

/// The best matches: "title\tdetail\ticon\tkind\tencoded\tname" per line;
/// kind D (go to the folder) or F (go to the file's folder and select `name`).
/// File icons are empty: the front end types them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_quickopen_rank(query: *const c_char, limit: u32) -> *mut c_char {
    let q = unsafe { arg(query) };
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    CANDIDATES.with(|c| {
        let all = c.borrow();
        let lines: Vec<String> = shellship_model::quickopen::rank(&q, &all, limit as usize)
            .into_iter()
            .map(|c| {
                let (kind, enc, name) = match &c.target {
                    shellship_model::quickopen::Target::Folder(l) => ("D", l.encode(), String::new()),
                    shellship_model::quickopen::Target::File(l, n) => ("F", l.encode(), n.clone()),
                };
                format!("{}\t{}\t{}\t{kind}\t{}\t{}", clean(&c.title), clean(&c.detail), c.icon, clean(&enc), clean(&name))
            })
            .collect();
        out(lines.join("\n"))
    })
}

/// Go to `encoded` and select `name` there.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_browser_navigate_selecting(id: u64, encoded: *const c_char, name: *const c_char) {
    let Some(b) = browser(id) else { return };
    let (enc, name) = unsafe { (arg(encoded), arg(name)) };
    if let Some(loc) = Location::decode(&enc) {
        b.navigate_selecting(loc, &name);
    }
}
