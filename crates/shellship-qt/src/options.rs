//! The C interface, continued: the options of the Settings window, and the
//! connections. A row is its fields separated by FIELD, rows by ROW (texts may
//! hold any other character).

use std::cell::RefCell;
use std::ffi::c_char;
use std::path::Path;

use shellship_model::arrange;
use shellship_model::options::{self, FrontEnd, Row, Shape};
use shellship_model::settings;
use shellship_model::sites::{self, Editor};
use shellship_model::vfs::{Location, Server};

use crate::ffi::{arg, browser, out};

pub(crate) const ROW: &str = "\u{1e}";
pub(crate) const FIELD: &str = "\u{1f}";
/// Between the parts of the last field, and between a choice's value and label.
const PART: &str = "\u{1d}";
const PAIR: &str = "\u{1c}";

fn line(r: &Row) -> String {
    let (kind, detail) = match &r.kind {
        Shape::Switch => ("switch", String::new()),
        Shape::Choice(all) => ("choice", all.iter().map(|(v, l)| format!("{v}{PAIR}{l}")).collect::<Vec<_>>().join(PART)),
        Shape::Number { min, max, step, unit, zero } => ("number", [&min.to_string(), &max.to_string(), &step.to_string(), unit, zero].map(String::as_str).join(PART)),
        Shape::Text { hint, empty } => ("text", [hint.as_str(), empty].join(PART)),
        Shape::File { hint, folder, keys } => ("file", [hint.as_str(), if *folder { "folder" } else { "file" }, if *keys { "keys" } else { "" }].join(PART)),
        Shape::Colour => ("colour", String::new()),
        Shape::Icon { usual } => ("icon", usual.clone()),
        Shape::Keys => ("keys", String::new()),
        Shape::Example => ("example", String::new()),
    };
    let flag = |b: bool| if b { "1" } else { "0" };
    [&r.id, &r.page, options::page_title(&r.page), &r.section, &r.title, &r.help, kind, &r.value, flag(r.changed), flag(r.enabled), &detail].join(FIELD)
}

pub(crate) fn lines(rows: &[Row]) -> *mut c_char {
    out(rows.iter().map(line).collect::<Vec<_>>().join(ROW))
}

/// Null when it went well, else why not.
fn outcome(r: Result<(), String>) -> *mut c_char {
    r.map_or_else(out, |()| std::ptr::null_mut())
}

/// The pages: id, title and icon.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_option_pages() -> *mut c_char {
    out(options::PAGES.iter().map(|p| [p.id, p.title, p.icons.1].join(FIELD)).collect::<Vec<_>>().join(ROW))
}

/// The options of a page.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_options(page: *const c_char) -> *mut c_char {
    lines(&options::rows(&unsafe { arg(page) }, FrontEnd::Qt))
}

/// One option, to show it again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_option(id: *const c_char) -> *mut c_char {
    lines(options::row_of(&unsafe { arg(id) }).as_slice())
}

/// The options that the text finds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_option_search(text: *const c_char) -> *mut c_char {
    lines(&options::search(&unsafe { arg(text) }, FrontEnd::Qt))
}

/// Pages that the text finds for what is on them besides options: ids.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_option_search_pages(text: *const c_char) -> *mut c_char {
    out(options::search_pages(&unsafe { arg(text) }).iter().map(|p| p.id).collect::<Vec<_>>().join(ROW))
}

/// Back to the default. Null, or why not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_option_reset(id: *const c_char) -> *mut c_char {
    outcome(options::reset(&unsafe { arg(id) }))
}

/// Null, or why not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_option_set(id: *const c_char, value: *const c_char) -> *mut c_char {
    outcome(options::set(&unsafe { arg(id) }, &unsafe { arg(value) }))
}

/// Something else has these keys (null: the default ones): the question before
/// they are taken from it, as a heading and a text. Else null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_option_takes(id: *const c_char, keys: *const c_char) -> *mut c_char {
    let keys = (!keys.is_null()).then(|| unsafe { arg(keys) });
    options::takes_from(&unsafe { arg(id) }, keys.as_deref()).map_or(std::ptr::null_mut(), |(heading, text)| out([heading, text].join(FIELD)))
}

// ---- connections (sites.rs) ------------------------------------------------------------------

thread_local! {
    /// Of the connection window; there is one at a time.
    static EDITOR: RefCell<Editor> = RefCell::default();
}

fn edit<T>(f: impl FnOnce(&mut Editor) -> T) -> T {
    EDITOR.with(|e| f(&mut e.borrow_mut()))
}

/// Whether ☰ is at the end of the toolbar.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_menu_button_in_toolbar(toolbar: bool, menu_bar: bool) -> bool {
    arrange::menu_button(toolbar, menu_bar) == arrange::MenuButton::Toolbar
}

/// The size of the program's icon, see `arrange`.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_program_icon(beside_tools: bool, tool: i32, text: i32) -> i32 {
    arrange::program_icon(beside_tools, tool, text)
}

/// The left edge of "+". `tabs`: where the last tab ends, or negative without one.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_new_tab_place(tabs: i32, start: i32, end: i32, width: i32, gap: i32) -> i32 {
    arrange::new_tab((tabs >= 0).then_some(tabs), start, end, width, gap)
}

/// The width of the column on the left of a line that is dragged by `by`; the one on the right has the rest of both.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_column_edge(left: i32, left_least: i32, right: i32, right_least: i32, by: i32) -> i32 {
    arrange::column_edge((left, left_least), (right, right_least), by).0
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_column_least() -> i32 {
    arrange::COLUMN_LEAST
}

/// The tabs of this theme share the whole width of their pane.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_wide_tabs() -> bool {
    shellship_model::settings::peek(shellship_model::theme::wide_tabs)
}

/// The list, for connections with these words: depth, title, label (empty: a group), the group for
/// [`shellship_site_fold`], whether it is open, icon, tip, connected, and pinned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_sites(words: *const c_char) -> *mut c_char {
    let flag = |b: bool| if b { "1" } else { "0" };
    let line = |l: sites::Line| {
        let depth = l.depth.to_string();
        match &l.site {
            None => [&depth, &l.title, "", &l.group, flag(l.open), "", "", "0", "0"].join(FIELD),
            Some(s) => [&depth, &l.title, &s.label, "", "0", &crate::ffi::picture(&s.sign), &sites::tip(s), flag(shellship_model::conn::peek(&s.server).is_some()), flag(s.pinned)].join(FIELD),
        }
    };
    out(sites::lines(&unsafe { arg(words) }).into_iter().map(line).collect::<Vec<_>>().join(ROW))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_fold(group: *const c_char, closed: bool) {
    sites::fold(&unsafe { arg(group) }, closed);
}

fn site(label: &str) -> Option<sites::Site> {
    sites::all().into_iter().find(|s| s.label == label)
}

/// Always in the menu, or not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_pin(label: *const c_char, on: bool) {
    if let Some(s) = site(&unsafe { arg(label) }) {
        edit(|e| e.pin(&s.server, on));
    }
}

/// The encoded location of the login folder.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_location(label: *const c_char) -> *mut c_char {
    out(site(&unsafe { arg(label) }).map(|s| Location::Remote { server: s.server, path: String::new() }.encode()).unwrap_or_default())
}

fn server(encoded: &str) -> Option<Server> {
    Location::decode(encoded)?.server().cloned()
}

/// Keys for a connection: the path as it is kept there, and the name.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_key_choices() -> *mut c_char {
    out(shellship_model::keys::choices().iter().map(|(path, name)| [path.as_str(), name].join(FIELD)).collect::<Vec<_>>().join(ROW))
}

/// What an icon is called; empty: there is no such icon.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_sign_label(id: *const c_char) -> *mut c_char {
    out(shellship_model::signs::label(&unsafe { arg(id) }).unwrap_or_default())
}

/// The icons to choose from that the text finds: a row for each group, its name and then name and label of each.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_signs(text: *const c_char) -> *mut c_char {
    let groups = shellship_model::signs::find(&unsafe { arg(text) });
    let row = |(name, all): (&str, Vec<(&str, &str)>)| std::iter::once(name.to_string()).chain(all.into_iter().map(|(id, l)| format!("{id}{PAIR}{l}"))).collect::<Vec<_>>().join(FIELD);
    out(groups.into_iter().map(row).collect::<Vec<_>>().join(ROW))
}

/// The window opens: nothing is typed yet. `label`: the connection to show (null: a new one).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_begin(label: *const c_char) {
    edit(|e| *e = Editor::default());
    unsafe { shellship_site_show(label) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_show(label: *const c_char) {
    let label = Some(unsafe { arg(label) }).filter(|l| !l.is_empty());
    edit(|e| e.show(label.as_deref()));
}

/// The connection shown: label (empty: a new one), title, whether it changed,
/// whether there are changes that closing the window would lose, whether it is a saved one, and
/// whether it can be duplicated.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_site_state() -> *mut c_char {
    let flag = |b: bool| if b { "1" } else { "0" };
    edit(|e| {
        let unsaved = e.unsaved() > 0;
        let d = e.draft();
        out([d.label().unwrap_or_default(), &d.title(), flag(d.changed()), flag(unsaved), flag(d.saved()), flag(d.can_be_copied())].join(FIELD))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_site_rows() -> *mut c_char {
    lines(&edit(|e| e.draft().rows()))
}

/// Of the small window.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_site_quick_rows() -> *mut c_char {
    lines(&edit(|e| e.draft().quick_rows()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_row(id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    lines(edit(|e| e.draft().row_of(&id)).as_slice())
}

/// As typed: it is checked when the connection is saved or used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_set(id: *const c_char, value: *const c_char) {
    let (id, value) = unsafe { (arg(id), arg(value)) };
    edit(|e| e.draft().set(&id, &value));
}

/// Keep the values. `list`: among the saved connections. Gives the server's
/// encoded location, the encoded folder for the other pane (or empty), and
/// whether its connection was closed, so that its tabs have to be read again.
/// When something is wrong: null, and `*problem` is the row's id and why.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_site_save(list: bool, problem: *mut *mut c_char) -> *mut c_char {
    match edit(|e| e.save(list)) {
        Ok(done) => {
            let local = done.local_folder.map(|f| Location::Local(f).encode()).unwrap_or_default();
            let server = Location::Remote { server: done.server, path: String::new() }.encode();
            out([server.as_str(), &local, if done.closed { "1" } else { "0" }].join(FIELD))
        }
        Err(p) => {
            unsafe { *problem = out([p.id, &p.text].join(FIELD)) };
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_site_duplicate() {
    edit(Editor::duplicate);
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_site_remove() {
    edit(Editor::remove);
}

/// From WinSCP, PuTTY or FileZilla: a file, or PuTTY's folder. What happened, or why not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_sites_import(path: *const c_char) -> *mut c_char {
    out(shellship_model::siteimport::import(Path::new(&unsafe { arg(path) })).unwrap_or_else(|e| e))
}

/// The label of an encoded location's server; empty for this computer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_location_server(encoded: *const c_char) -> *mut c_char {
    out(server(&unsafe { arg(encoded) }).map(|s| s.label()).unwrap_or_default())
}

/// What the server of an encoded location can do: EVENT_DONE "req\t<rows>" (section,
/// title, value) or "req\t!<error>".
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_server_info(req: u64, encoded: *const c_char) {
    let Some(server) = server(&unsafe { arg(encoded) }) else { return };
    shellship_model::exec::spawn_local(async move {
        let text = match shellship_model::serverinfo::gather(&server).await {
            Ok(rows) => rows.iter().map(|r| [r.section, r.title, &r.value].join(FIELD)).collect::<Vec<_>>().join(ROW),
            Err(e) => format!("!{e}"),
        };
        crate::more::done(req, &text);
    });
}

/// Whether tab `id` shows a folder of this server.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_browser_on_server(id: u64, server: *const c_char) -> bool {
    let server = unsafe { arg(server) };
    browser(id).is_some_and(|b| b.location().server().is_some_and(|s| s.label() == server))
}

/// Null, or why not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_settings_export(file: *const c_char) -> *mut c_char {
    outcome(settings::export(Path::new(&unsafe { arg(file) })))
}

/// Null, or why not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_settings_import(file: *const c_char) -> *mut c_char {
    outcome(settings::import(Path::new(&unsafe { arg(file) })))
}
