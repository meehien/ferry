//! The C interface, the rest: list columns, tags, workspaces,
//! Quick Select, Sync Browsing, Get Info, Preview, and listing any
//! folder (the column view).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CString, c_char};
use std::rc::Rc;

use shellship_model::properties::{self, Cell, Form, Sheet};
use shellship_model::settings::{self, Change, Workspace};
use shellship_model::vfs::Location;
use shellship_model::views;

use crate::ffi::{EVENT_DONE, EVENT_LISTED, arg, browser, host, out};

fn clean(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

/// EVENT_DONE for request `req`: "req\tresult" (the result's meaning depends on the call).
pub(crate) fn done(req: u64, result: &str) {
    let t = CString::new(format!("{req}\t{}", result.replace('\0', ""))).unwrap_or_default();
    (host().event)(0, EVENT_DONE, t.as_ptr());
}

unsafe fn lines(p: *const c_char) -> Vec<String> {
    unsafe { arg(p) }.lines().filter(|l| !l.is_empty()).map(String::from).collect()
}

// ---- list columns -----------------------------------------------------------------------------

/// The set that tab `id` uses; 0 is the general one, as in the Settings window.
fn change(id: u64, f: impl FnOnce(&mut settings::ColumnLayout)) {
    views::update(browser(id).map(|b| b.location()).as_ref(), |v| f(&mut v.columns));
}

/// Every column in the saved order: "id\ttitle\tshown (1/0)\twidth (0: default)".
#[unsafe(no_mangle)]
pub extern "C" fn shellship_columns(id: u64, remote: bool, pane: u32) -> *mut c_char {
    let widths = views::widths(pane as usize);
    let c = browser(id).map_or_else(|| settings::get().view, |b| views::Tab::default().view(&b.location())).columns;
    let title = |id: &str| settings::ColumnLayout::ALL.iter().find(|(k, _)| *k == id).map_or_else(|| id.to_string(), |(_, t)| t.to_string());
    let lines: Vec<String> = c.full_order().iter().map(|id| format!("{id}\t{}\t{}\t{}", title(id), u8::from(c.shows(id, remote)), widths.get(id).copied().unwrap_or(0))).collect();
    out(lines.join("\n"))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_column_show(id: u64, column: *const c_char, remote: bool, on: bool) {
    let column = unsafe { arg(column) };
    change(id, |c| c.set_shown(&column, remote, on));
}

/// Move a column one place left (-1) or right (+1) among the shown ones.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_column_move(id: u64, column: *const c_char, remote: bool, step: i32) {
    let column = unsafe { arg(column) };
    change(id, |c| c.move_shown(&column, remote, step as isize));
}

/// The new order of the shown columns after a header drag (ids, one per line).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_column_order(id: u64, shown: *const c_char, remote: bool) {
    let shown = unsafe { lines(shown) };
    change(id, |c| c.arrange(&shown, remote));
}

/// The user has dragged these in a pane: "id\twidth" per line.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_column_widths(pane: u32, widths: *const c_char) {
    let new = unsafe { lines(widths) };
    views::set_widths(pane as usize, new.iter().filter_map(|l| l.split_once('\t')).filter_map(|(id, w)| Some((id.to_string(), w.parse().ok()?))));
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_columns_reset(id: u64, pane: u32) {
    views::reset_columns(browser(id).map(|b| b.location()).as_ref(), Some(pane as usize));
}

// ---- tags --------------------------------------------------------------------------------------

/// The colour tags: "id\tlabel" per line.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tag_colours() -> *mut c_char {
    out(shellship_model::tags::COLOURS.iter().map(|(id, l)| format!("{id}\t{l}")).collect::<Vec<_>>().join("\n"))
}

/// Add `tag` to entries `idx` of browser `id` (or remove it from all if they
/// all have it); local folders only. Null, or the error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_toggle_tag(id: u64, idx: *const u32, n: u32, tag: *const c_char) -> *mut c_char {
    let Some(b) = browser(id) else { return std::ptr::null_mut() };
    let Location::Local(dir) = b.location() else { return out("Tags are for local files: servers have no extended attributes over SFTP") };
    let idx = if idx.is_null() || n == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(idx, n as usize) } };
    let paths: Vec<std::path::PathBuf> = {
        let entries = b.entries();
        idx.iter().filter_map(|&i| entries.get(i as usize)).map(|e| dir.join(&e.name)).collect()
    };
    match shellship_model::tags::toggle(&paths, &unsafe { arg(tag) }) {
        Ok(_) => {
            b.reload();
            std::ptr::null_mut()
        }
        Err(e) => out(e),
    }
}

// ---- workspaces ------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn shellship_workspaces() -> *mut c_char {
    out(settings::get().workspaces.iter().map(|w| clean(&w.name)).collect::<Vec<_>>().join("\n"))
}

/// Workspace `name`'s tabs in pane `pane` (encoded, one per line) and the selected one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_workspace_tabs(name: *const c_char, pane: u32, selected: *mut u32, active: *mut u32) -> *mut c_char {
    let name = unsafe { arg(name) };
    let ws = settings::get().workspaces.into_iter().find(|w| w.name == name);
    let (tabs, sel) = ws.as_ref().and_then(|w| w.panes.get(pane as usize).cloned()).unwrap_or_default();
    unsafe {
        *selected = sel;
        *active = ws.map_or(0, |w| w.active);
    }
    out(tabs.join("\n"))
}

/// Save (or replace) workspace `name` from both panes' tabs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_save_workspace(name: *const c_char, left: *const c_char, left_selected: u32, right: *const c_char, right_selected: u32, active: u32) {
    let (name, l, r) = unsafe { (arg(name).trim().to_string(), lines(left), lines(right)) };
    if name.is_empty() {
        return;
    }
    settings::update(Change::Session, |s| {
        let ws = Workspace { name: name.clone(), panes: vec![(l, left_selected), (r, right_selected)], active };
        match s.workspaces.iter_mut().find(|w| w.name == name) {
            Some(w) => *w = ws,
            None => s.workspaces.push(ws),
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_delete_workspace(name: *const c_char) {
    let name = unsafe { arg(name) };
    settings::update(Change::Session, |s| s.workspaces.retain(|w| w.name != name));
}

// ---- Quick Select, Sync Browsing ------------------------------------------------------------------

/// "*.php *.js, README*": case-insensitive globs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_pattern_matches(patterns: *const c_char, name: *const c_char) -> bool {
    shellship_model::quickopen::matches(&unsafe { arg(patterns) }, &unsafe { arg(name) })
}

/// What Sync Browsing repeats in the other pane after a step from `from` to
/// `to` (encoded): "into\t<name>", "up", or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_mirror_step(from: *const c_char, to: *const c_char) -> *mut c_char {
    let (Some(f), Some(t)) = (Location::decode(&unsafe { arg(from) }), Location::decode(&unsafe { arg(to) })) else { return std::ptr::null_mut() };
    match shellship_model::history::mirror_step(&f, &t) {
        Some(shellship_model::history::Mirror::Into(n)) => out(format!("into\t{n}")),
        Some(shellship_model::history::Mirror::Up) => out("up"),
        None => std::ptr::null_mut(),
    }
}

/// The parent of an encoded location and the name in it, as "parent\tname"; null at the root.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_location_parent(encoded: *const c_char) -> *mut c_char {
    let Some(l) = Location::decode(&unsafe { arg(encoded) }) else { return std::ptr::null_mut() };
    match l.parent() {
        Some(p) => out(format!("{}\t{}", clean(&p.encode()), clean(&l.name()))),
        None => std::ptr::null_mut(),
    }
}

/// An encoded location's child `name`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_location_join(encoded: *const c_char, name: *const c_char) -> *mut c_char {
    match Location::decode(&unsafe { arg(encoded) }) {
        Some(l) => out(l.join(&unsafe { arg(name) }).encode()),
        None => std::ptr::null_mut(),
    }
}

/// An encoded location as shown ("/path" or "server:/path").
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_location_display(encoded: *const c_char) -> *mut c_char {
    out(Location::decode(&unsafe { arg(encoded) }).map(|l| l.display()).unwrap_or_default())
}

// ---- Get Info, Preview ------------------------------------------------------------------------------

/// The total size of `targets` ("encoded\tis folder (1/0)\tsize" per line),
/// folders counted: EVENT_DONE "req\t<bytes>" (empty when unknown).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_total_size(req: u64, targets: *const c_char) {
    let items: Vec<(Location, bool, u64)> = unsafe { lines(targets) }
        .iter()
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((Location::decode(f.next()?)?, f.next()? == "1", f.next()?.parse().ok()?))
        })
        .collect();
    shellship_model::exec::spawn_local(async move {
        let total = shellship_model::fileops::total_size(items).await;
        done(req, &total.map(|t| t.to_string()).unwrap_or_default());
    });
}

thread_local! {
    /// By the request that loaded them, until shellship_properties_free.
    static SHEETS: RefCell<HashMap<u64, Rc<Sheet>>> = RefCell::new(HashMap::new());
}

/// Read owners and permissions of entries `idx` of browser `id` (none: of its
/// folder): EVENT_DONE "req\t" or "req\t<error>". The other shellship_properties
/// calls then take `req` for them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_properties_load(req: u64, id: u64, idx: *const u32, n: u32) {
    let Some(b) = browser(id) else { return };
    let entries = b.entries();
    let chosen: Vec<_> = unsafe { crate::ops::indices(idx, n) }.iter().filter_map(|&i| entries.get(i as usize).cloned()).collect();
    let dir = b.location();
    shellship_model::exec::spawn_local(async move {
        match Sheet::load(&dir, &chosen).await {
            Ok(s) => {
                SHEETS.with(|m| m.borrow_mut().insert(req, Rc::new(s)));
                done(req, "");
            }
            Err(e) => done(req, &e),
        }
    });
}

fn sheet(req: u64) -> Option<Rc<Sheet>> {
    SHEETS.with(|m| m.borrow().get(&req).cloned())
}

/// Lines: the user now, the group now (empty: they differ), whether a folder
/// is among them (1/0), the users and the groups to choose from (by tabs).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_properties_about(req: u64) -> *mut c_char {
    let Some(s) = sheet(req) else { return std::ptr::null_mut() };
    out([s.user.clone(), s.group.clone(), u8::from(s.has_folder()).to_string(), s.users().join("\t"), s.groups().join("\t")].join("\n"))
}

/// The grid: a line with the columns' titles, then one per row: title, four
/// bits, name and meaning of the last. A last line explains the mode's text.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_properties_rows() -> *mut c_char {
    let mut lines = vec![properties::COLUMNS.join("\t")];
    lines.extend(properties::ROWS.iter().map(|(who, b, name, meaning)| format!("{who}\t{}\t{}\t{}\t{}\t{name}\t{meaning}", b[0], b[1], b[2], b[3])));
    lines.push(properties::MODE_HELP.into());
    out(lines.join("\n"))
}

fn form(text: &str) -> Form {
    let mut f = text.split('\t').map(String::from);
    let mut next = || f.next().unwrap_or_default();
    Form { user: next(), group: next(), mode: next(), enclosed: next() == "1", files: next(), folders: next() }
}

/// What the form shows, by lines: the twelve boxes (0, 1 or - for mixed, from
/// bit 0), the preview, the hints for files and folders inside, the problem,
/// the warning, and whether it changes anything (1/0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_properties_view(req: u64, text: *const c_char) -> *mut c_char {
    let Some(s) = sheet(req) else { return std::ptr::null_mut() };
    let v = s.view(&form(&unsafe { arg(text) }));
    let cells: String = v.cells.iter().map(|c| match c {
        Cell::Off => '0',
        Cell::On => '1',
        Cell::Mixed => '-',
    }).collect();
    out([cells, v.preview, v.files_hint, v.folders_hint, clean(&v.problem.unwrap_or_default()), v.warning.unwrap_or_default().into(), u8::from(v.changes).to_string()].join("\n"))
}

/// The mode's text after a click on the box of `bit`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_properties_click(req: u64, mode: *const c_char, bit: u32) -> *mut c_char {
    let mode = unsafe { arg(mode) };
    match sheet(req) {
        Some(s) if bit < 12 => out(s.click(&mode, bit as usize)),
        _ => out(mode),
    }
}

/// Apply the form: EVENT_DONE "req\t" when done, "req\tqueued", or "req\t!<errors by lines>".
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_properties_apply(req: u64, sheet_req: u64, text: *const c_char) {
    let (Some(s), form) = (sheet(sheet_req), form(&unsafe { arg(text) })) else { return };
    shellship_model::exec::spawn_local(async move {
        match s.apply(&form).await {
            Ok(None) => done(req, "queued"),
            Ok(Some(errors)) if errors.is_empty() => done(req, ""),
            Ok(Some(errors)) => done(req, &format!("!{}", errors.join("\n"))),
            Err(e) => done(req, &format!("!{e}")),
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_properties_free(req: u64) {
    SHEETS.with(|m| m.borrow_mut().remove(&req));
}

/// A local copy to preview `encoded` from: EVENT_DONE "req\t<path>" or "req\t!<error>".
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_preview_fetch(req: u64, encoded: *const c_char, size: u64) {
    let Some(loc) = Location::decode(&unsafe { arg(encoded) }) else { return };
    shellship_model::exec::spawn_local(async move {
        match shellship_model::preview::fetch(&loc, size).await {
            Ok(p) => done(req, &p.display().to_string()),
            Err(e) => done(req, &format!("!{e}")),
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_is_image(name: *const c_char) -> bool {
    shellship_model::preview::is_image(&unsafe { arg(name) })
}

/// The text of a local file if it looks like text (first 512 KB; `cut` says
/// whether there was more); null otherwise.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_text_of(path: *const c_char, cut: *mut bool) -> *mut c_char {
    match shellship_model::preview::text_of(std::path::Path::new(&unsafe { arg(path) })) {
        Some((t, c)) => {
            unsafe { *cut = c };
            out(t)
        }
        None => std::ptr::null_mut(),
    }
}

// ---- listing any folder -------------------------------------------------------------------------------

thread_local! {
    static LISTED: RefCell<HashMap<u64, Vec<shellship_model::vfs::FileEntry>>> = RefCell::new(HashMap::new());
}

/// List `encoded` in the background: EVENT_LISTED with text "req" (or
/// "req\t<error>"); read with shellship_listed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_list(req: u64, encoded: *const c_char) {
    let Some(loc) = Location::decode(&unsafe { arg(encoded) }) else { return };
    shellship_model::exec::spawn_local(async move {
        let text = match shellship_model::vfs::list(&loc).await {
            Ok(entries) => {
                LISTED.with(|l| l.borrow_mut().insert(req, entries));
                req.to_string()
            }
            Err(e) => format!("{req}\t{e}"),
        };
        let t = CString::new(text.replace('\0', "")).unwrap_or_default();
        (host().event)(0, EVENT_LISTED, t.as_ptr());
    });
}

/// The listing of request `req` (and forget it): "name\tfolder (1/0)\thidden (1/0)" per line.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_listed(req: u64) -> *mut c_char {
    let entries = LISTED.with(|l| l.borrow_mut().remove(&req)).unwrap_or_default();
    out(entries.iter().map(|e| format!("{}\t{}\t{}", clean(&e.name), u8::from(e.is_dir), u8::from(e.is_hidden()))).collect::<Vec<_>>().join("\n"))
}
