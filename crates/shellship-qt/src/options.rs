//! The C interface, continued: the options of the Settings window. A row is
//! its fields separated by FIELD, rows by ROW (texts may hold any other character).

use std::ffi::c_char;
use std::path::Path;

use shellship_model::options::{self, FrontEnd, Row, Shape};
use shellship_model::settings;

use crate::ffi::{arg, browser, out};

const ROW: &str = "\u{1e}";
const FIELD: &str = "\u{1f}";
/// Between the parts of the last field, and between a choice's value and label.
const PART: &str = "\u{1d}";
const PAIR: &str = "\u{1c}";

fn line(r: &Row) -> String {
    let (kind, detail) = match &r.kind {
        Shape::Switch => ("switch", String::new()),
        Shape::Choice(all) => ("choice", all.iter().map(|(v, l)| format!("{v}{PAIR}{l}")).collect::<Vec<_>>().join(PART)),
        Shape::Number { min, max, step, unit, zero } => ("number", [&min.to_string(), &max.to_string(), &step.to_string(), unit, zero].map(String::as_str).join(PART)),
        Shape::Text { hint, empty } => ("text", [hint.as_str(), empty].join(PART)),
        Shape::Colour => ("colour", String::new()),
    };
    let flag = |b: bool| if b { "1" } else { "0" };
    [&r.id, &r.page, options::page_title(&r.page), &r.section, &r.title, &r.help, kind, &r.value, flag(r.changed), flag(r.enabled), &detail].join(FIELD)
}

fn lines(rows: &[Row]) -> *mut c_char {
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

/// Servers that can have options of their own.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_option_servers() -> *mut c_char {
    out(options::servers().join(ROW))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_server_options(server: *const c_char) -> *mut c_char {
    lines(&options::server_rows(&unsafe { arg(server) }))
}

/// Null, or why not. `reload`: tabs on the server have to read their folder again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_server_option_set(server: *const c_char, id: *const c_char, value: *const c_char, reload: *mut bool) -> *mut c_char {
    let r = unsafe { options::set_for_server(&arg(server), &arg(id), &arg(value)) };
    if !reload.is_null() {
        unsafe { *reload = r == Ok(true) };
    }
    outcome(r.map(|_| ()))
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
