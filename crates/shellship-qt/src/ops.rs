//! The C interface, continued: file operations, the transfer queue, editing,
//! settings, the session, favorites and Quick Open.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{CString, OsStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use shellship_model::clipboard::{self, Pasted};
use shellship_model::edit::{Changed, EditUi, With};
use shellship_model::copying::Form;
use shellship_model::fileops::{self, Question, Resolve, Start};
use shellship_model::jobs::{self, Item, Op, State};
use shellship_model::options;
use shellship_model::secrets::LocalFuture;
use shellship_model::settings::{self, Change};
use shellship_model::vfs::{FileEntry, Location};

use crate::ffi::{EVENT_JOBS, EVENT_REFRESH, EVENT_SETTINGS, PROMPT_CHANGED, arg, ask, browser, host, out};
use crate::options::{FIELD, ROW, lines};

pub(crate) fn toast(text: &str) {
    let t = CString::new(text.replace('\0', "")).unwrap_or_default();
    (host().toast)(t.as_ptr());
}

/// Entry indices from C.
pub(crate) unsafe fn indices<'a>(idx: *const u32, n: u32) -> &'a [u32] {
    if idx.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(idx, n as usize) } }
}

/// Entries `idx` of browser `id`.
pub(crate) unsafe fn chosen(id: u64, idx: *const u32, n: u32) -> Vec<FileEntry> {
    let Some(b) = browser(id) else { return Vec::new() };
    let entries = b.entries();
    unsafe { indices(idx, n) }.iter().filter_map(|&i| entries.get(i as usize).cloned()).collect()
}

/// Items for entries `idx` of browser `id`.
pub(crate) fn items(id: u64, idx: &[u32]) -> Vec<Item> {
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
    crate::log::start();
    jobs::restore();
    shellship_model::keeping::start_all();
    settings::listen(|change| {
        (host().event)(0, EVENT_SETTINGS, CString::new(format!("{change:?}")).unwrap_or_default().as_ptr());
        true
    });
}

// ---- copy, move, delete ------------------------------------------------------------------

pub const TRANSFER_REFUSED: i32 = 0;
pub const TRANSFER_NOTHING: i32 = 1;
pub const TRANSFER_QUEUED: i32 = 2;
pub const TRANSFER_ASK: i32 = 3;
/// Replace Older is possible too.
pub const TRANSFER_ASK_OLDER: i32 = 4;

/// A copy whose options are chosen in the window; there is one at a time.
struct Copying {
    form: Form,
    items: Vec<Item>,
    dest: Location,
    taken: HashSet<String>,
}

thread_local! {
    static PLANS: RefCell<HashMap<u64, Question>> = RefCell::new(HashMap::new());
    static NEXT_PLAN: Cell<u64> = const { Cell::new(1) };
    static COPYING: RefCell<Option<Copying>> = const { RefCell::new(None) };
}

/// Queue items into `dest`, refuse (message in `heading`), or ask (question in
/// `heading`/`body`, answer with shellship_transfer_resolve(*plan, …)).
unsafe fn transfer_into(items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool, form: Option<&Form>, plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    unsafe { answer(fileops::transfer(items, &dest, taken, is_move, form), plan, heading, body) }
}

pub(crate) unsafe fn answer(start: Start, plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    match start {
        Start::Refuse(why) => {
            unsafe { *heading = out(why) };
            TRANSFER_REFUSED
        }
        Start::Nothing => TRANSFER_NOTHING,
        Start::Queued => TRANSFER_QUEUED,
        Start::Ask(q) => {
            let id = NEXT_PLAN.replace(NEXT_PLAN.get() + 1);
            unsafe {
                *plan = id;
                *heading = out(q.heading.as_str());
                *body = out(q.text.as_str());
            }
            let how = if q.older() { TRANSFER_ASK_OLDER } else { TRANSFER_ASK };
            PLANS.with(|p| p.borrow_mut().insert(id, q));
            how
        }
    }
}

/// The window for a copy with its own options opens: its title, or null when
/// nothing is selected.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_copying_begin(src: u64, idx: *const u32, n: u32, dst: u64) -> *mut c_char {
    let Some(d) = browser(dst) else { return std::ptr::null_mut() };
    let list = items(src, unsafe { indices(idx, n) });
    if list.is_empty() {
        return std::ptr::null_mut();
    }
    let form = Form::new(&list, &d.location());
    let title = out(form.title());
    COPYING.with(|c| *c.borrow_mut() = Some(Copying { form, items: list, dest: d.location(), taken: names(dst) }));
    title
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_copying_rows() -> *mut c_char {
    lines(&COPYING.with(|c| c.borrow().as_ref().map(|c| c.form.rows())).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_copying_row(id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    lines(COPYING.with(|c| c.borrow().as_ref().and_then(|c| c.form.row_of(&id))).as_slice())
}

/// An empty value is the one from the settings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_copying_set(id: *const c_char, value: *const c_char) {
    let (id, value) = unsafe { (arg(id), arg(value)) };
    COPYING.with(|c| {
        if let Some(c) = c.borrow_mut().as_mut() {
            c.form.set(&id, &value);
        }
    });
}

/// Copy with these options; the result is that of shellship_transfer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_copying_start(plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    let Some(c) = COPYING.with(|c| c.borrow_mut().take()) else { return TRANSFER_NOTHING };
    unsafe { transfer_into(c.items, c.dest, c.taken, false, Some(&c.form), plan, heading, body) }
}

/// Copy (or move) entries `idx` of browser `src` into browser `dst`'s folder.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_transfer(src: u64, idx: *const u32, n: u32, dst: u64, is_move: bool, plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    let Some(d) = browser(dst) else { return TRANSFER_NOTHING };
    let list = items(src, unsafe { indices(idx, n) });
    unsafe { transfer_into(list, d.location(), names(dst), is_move, None, plan, heading, body) }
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
    unsafe { transfer_into(list, d.location(), names(dst), is_move, None, plan, heading, body) }
}

/// The answer to a TRANSFER_ASK: 0 cancel, 1 skip, 2 keep both, 3 replace, 4 replace older.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_transfer_resolve(plan: u64, how: i32) {
    let Some(q) = PLANS.with(|m| m.borrow_mut().remove(&plan)) else { return };
    q.answer(match how {
        1 => Resolve::Skip,
        2 => Resolve::KeepBoth,
        3 => Resolve::Replace,
        4 => Resolve::Older,
        _ => return,
    });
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
    browser(id).map_or(std::ptr::null_mut(), |b| out(fileops::new_folder_name(&b.location(), &names(id))))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_new_file_name(id: u64) -> *mut c_char {
    browser(id).map_or(std::ptr::null_mut(), |b| out(fileops::new_file_name(&b.location(), &names(id))))
}

/// What is wrong with `text` as a name in browser `id`'s folder; null if fine.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_name_problem(id: u64, text: *const c_char, initial: *const c_char, rename: bool) -> *mut c_char {
    let (t, i) = unsafe { (arg(text), arg(initial)) };
    let Some(b) = browser(id) else { return std::ptr::null_mut() };
    match fileops::name_problem(&b.location(), t.trim(), &i, rename, &names(id)) {
        Some(p) => out(p),
        None => std::ptr::null_mut(),
    }
}

/// Create `name` in browser `id`'s folder, then select it (or toast the error).
/// `kind`: 0 a folder, 1 an empty file, 2 a folder that gets the entries `idx`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_make(id: u64, kind: i32, name: *const c_char, idx: *const u32, n: u32) {
    let Some(b) = browser(id) else { return };
    let name = unsafe { arg(name) }.trim().to_string();
    let list = items(id, unsafe { indices(idx, n) });
    shellship_model::exec::spawn_local(async move {
        let dir = b.location();
        let made = match kind {
            0 => fileops::make_folder(&dir.join(&name)).await,
            1 => fileops::make_file(&dir.join(&name)).await,
            _ => fileops::make_folder_with(&dir, &name, list).await,
        };
        match made {
            Ok(()) => b.reload_selecting(&name),
            Err(e) => toast(&format!("Can't create “{name}”: {e}")),
        }
    });
}

/// Go to what the link `name` of browser `id` leads to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_show_original(id: u64, name: *const c_char) {
    let Some(b) = browser(id) else { return };
    let link = b.location().join(&unsafe { arg(name) });
    shellship_model::exec::spawn_local(async move {
        match fileops::original(&link).await {
            Ok((dir, name)) => b.navigate_selecting(dir, &name),
            Err(e) => toast(&e),
        }
    });
}

/// Compare two files in the program for it: entries of browser `id` and of the other pane's.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_compare(id: u64, idx: *const u32, n: u32, other: u64, other_idx: *const u32, other_n: u32) {
    let files = |list: Vec<Item>| list.into_iter().filter(|i| !i.is_dir).map(|i| i.src).collect::<Vec<_>>();
    let (here, there) = unsafe { (files(items(id, indices(idx, n))), files(items(other, indices(other_idx, other_n)))) };
    let same = |name: &str| browser(other).filter(|b| b.entries().iter().any(|e| e.name == name && !e.is_dir)).map(|b| b.location().join(name));
    match shellship_model::edit::pair(&here, &there, same) {
        Ok(two) => {
            let ui: Rc<dyn EditUi> = Rc::new(Ui);
            shellship_model::edit::open(&ui, two, With::Compare);
        }
        Err(why) => toast(why),
    }
}

/// The names, or the URLs, of entries `idx`; of the folder when there are none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_names_text(id: u64, idx: *const u32, n: u32, urls: bool) -> *mut c_char {
    let Some(b) = browser(id) else { return out("") };
    let mut all: Vec<Location> = items(id, unsafe { indices(idx, n) }).into_iter().map(|i| i.src).collect();
    if all.is_empty() {
        all.push(b.location());
    }
    out(all.iter().map(|l| if urls { l.uri() } else { l.name() }).collect::<Vec<_>>().join("\n"))
}

// ---- the clipboard ----------------------------------------------------------------------------

/// The types that shellship_clipboard_paste reads, separated by FIELD.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_clipboard_forms() -> *mut c_char {
    out(clipboard::FORMS.join(FIELD))
}

/// What to put on the clipboard for entries `idx`: for each type, `offer` is called with it and the content.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_clipboard_offer(id: u64, idx: *const u32, n: u32, cut: bool, to: *mut c_void, offer: extern "C" fn(*mut c_void, *const c_char, *const c_char)) {
    let list = items(id, unsafe { indices(idx, n) });
    if list.is_empty() {
        return;
    }
    for (form, text) in clipboard::offer(&list, cut) {
        if let (Ok(form), Ok(text)) = (CString::new(form), CString::new(text)) {
            offer(to, form.as_ptr(), text.as_ptr());
        }
    }
}

/// Paste into browser `dst`: `contents` has one text for each type of
/// shellship_clipboard_forms, or null. The result is that of shellship_transfer, and
/// `*moved` says that these files are moved, so that the clipboard is used up.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_clipboard_paste(dst: u64, contents: *const *const c_char, moved: *mut bool, plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    let Some(b) = browser(dst) else { return TRANSFER_NOTHING };
    let all: Vec<Option<String>> = (0..clipboard::FORMS.len())
        .map(|i| {
            let p = unsafe { *contents.add(i) };
            (!p.is_null()).then(|| unsafe { arg(p) })
        })
        .collect();
    let here = b.location();
    match clipboard::paste(|f| all[clipboard::FORMS.iter().position(|x| *x == f)?].clone(), &here) {
        Pasted::Items(list, cut) => {
            let start = clipboard::insert(list, cut, &here, names(dst));
            unsafe {
                *moved = cut && matches!(start, Start::Queued | Start::Ask(_));
                answer(start, plan, heading, body)
            }
        }
        Pasted::Place(place) => {
            shellship_model::exec::spawn_local(async move {
                match clipboard::resolve(place).await {
                    Ok((dir, name)) => b.navigate_selecting(dir, &name.unwrap_or_default()),
                    Err(e) => toast(&e),
                }
            });
            TRANSFER_NOTHING
        }
        Pasted::Nothing => {
            toast("The clipboard has no files, path or URL");
            TRANSFER_NOTHING
        }
    }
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
    /// 0 copy, 1 move, 2 delete, 3 permissions and owners.
    pub op: i32,
    /// How many errors shellship_job_errors has.
    pub errors: u32,
    /// For its turn (queued) or for the user (paused); nothing of it runs.
    pub waits: bool,
}

thread_local! {
    static SHOWN: RefCell<Vec<Rc<jobs::Job>>> = const { RefCell::new(Vec::new()) };
}

/// The jobs in the order for a list. shellship_job and shellship_job_id read the list
/// as it was at the last call of this.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_job_count() -> u32 {
    let all = jobs::shown();
    let n = all.len() as u32;
    SHOWN.set(all);
    n
}

/// 0: there is no such job.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_job_id(i: u32) -> u64 {
    SHOWN.with_borrow(|all| all.get(i as usize).map_or(0, |j| j.id))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_job(i: u32, out_job: *mut ShellShipJob) -> bool {
    let Some(j) = SHOWN.with_borrow(|all| all.get(i as usize).cloned()) else { return false };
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
        Op::Properties => 3,
        Op::Compress => 4,
        Op::Extract => 5,
    };
    unsafe {
        *out_job = ShellShipJob { id: j.id, title: out(format!("{}{}", j.verb(), j.title())), status: out(jobs::status(&j)), fraction: jobs::fraction(&j).unwrap_or(-1.0), state, op, errors: j.errors.borrow().len() as u32, waits: j.waits() };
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

/// Everything that went wrong in a job, one per line.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_job_errors(id: u64) -> *mut c_char {
    out(jobs::jobs().iter().find(|j| j.id == id).map(|j| j.errors.borrow().join("\n")).unwrap_or_default())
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

/// What else can be done with a job: id, label, and for a speed limit 1 or 0
/// (the present one or not).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_job_menu(id: u64) -> *mut c_char {
    let Some(j) = jobs::jobs().into_iter().find(|j| j.id == id) else { return out("") };
    let chosen = |c: Option<bool>| c.map_or("", |c| if c { "1" } else { "0" });
    out(jobs::menu(&j).iter().map(|e| [e.id.as_str(), &e.label, chosen(e.chosen)].join(FIELD)).collect::<Vec<_>>().join(ROW))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_job_act(id: u64, what: *const c_char) {
    if let Some(j) = jobs::jobs().into_iter().find(|j| j.id == id) {
        jobs::act(&j, &unsafe { arg(what) });
    }
}

/// What to ask before quitting: title and text, or null.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_quit_question() -> *mut c_char {
    jobs::quit_question().map_or(std::ptr::null_mut(), |(title, text)| out([title, text].join(FIELD)))
}

// ---- opening and editing -----------------------------------------------------------------------

/// What shellship_model::edit and ::commands need, through the host.
pub(crate) struct Ui;

thread_local! {
    static UI: Rc<Ui> = Rc::new(Ui);
}

pub(crate) fn ui() -> Rc<Ui> {
    UI.with(Rc::clone)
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

fn open(files: Vec<Location>, editor: bool) {
    let ui: Rc<dyn EditUi> = ui();
    shellship_model::edit::open(&ui, files, if editor { With::Editor } else { With::DefaultApp });
}

/// Open a file: in the editor (`editor`) or with the default application;
/// server files through a working copy whose saves are uploaded.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_open_file(encoded: *const c_char, editor: bool) {
    let Some(loc) = Location::decode(&unsafe { arg(encoded) }) else { return };
    open(vec![loc], editor);
}

/// The same for all files among entries `idx` of browser `id`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_open_files(id: u64, idx: *const u32, n: u32, editor: bool) {
    let Some(dir) = browser(id).map(|b| b.location()) else { return };
    open(unsafe { chosen(id, idx, n) }.iter().filter(|e| !e.is_dir).map(|e| dir.join(&e.name)).collect(), editor);
}

/// Whether files open in the text editor (Settings: "Open files in") rather than in their default application.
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

/// An option as text; null if unknown.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_setting(name: *const c_char) -> *mut c_char {
    let name = unsafe { arg(name) };
    options::get(&name).map_or(std::ptr::null_mut(), out)
}

/// Change a setting (as shellship_setting names it); false if unknown or invalid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_set_setting(name: *const c_char, value: *const c_char) -> bool {
    let (name, value) = unsafe { (arg(name), arg(value)) };
    match options::set(&name, &value) {
        Ok(()) => true,
        Err(e) => {
            toast(&e);
            false
        }
    }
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
    Location::decode(&enc).is_some_and(|l| shellship_model::places::is_favorite(&l))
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
) -> *mut c_char {
    let (enc, name, server, port, folder) = unsafe { (arg(encoded), arg(name), arg(server), arg(port), arg(folder)) };
    let Some(old) = Location::decode(&enc) else { return std::ptr::null_mut() };
    match shellship_model::places::location_from_form(on_server, &server, &port, &folder) {
        Ok(new) => {
            shellship_model::places::replace_favorite(&old, &new, &name);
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
