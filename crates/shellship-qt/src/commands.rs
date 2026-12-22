//! The C interface, continued: the user's own commands and the editors for
//! file types (shellship_model::commands). Rows as in options.rs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CString, c_char};
use std::rc::Rc;

use shellship_model::commands::{self, CommandUi, Draft, Item, List, Output};

use crate::ffi::{EVENT_OUTPUT, EVENT_OUTPUT_ENDS, EVENT_OUTPUT_OPENS, arg, browser, host, out};
use crate::ops::{Ui, chosen, ui};
use crate::options::{FIELD, ROW, lines};

thread_local! {
    /// Of the form; there is one at a time.
    static DRAFT: RefCell<Draft> = RefCell::new(Draft::load(List::Commands, None));
    /// What ends the command of an output window.
    static RUNNING: RefCell<HashMap<u64, Box<dyn Fn()>>> = RefCell::default();
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

unsafe fn list(name: *const c_char) -> List {
    List::parse(&unsafe { arg(name) })
}

/// "commands" or "editors": id, title, command line and shortcut of each.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_commands(list_name: *const c_char) -> *mut c_char {
    let all = commands::all(unsafe { list(list_name) });
    out(all.iter().map(|e| [e.id.as_str(), &e.title, &e.line, &e.shortcut].join(FIELD)).collect::<Vec<_>>().join(ROW))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_command_remove(list_name: *const c_char, id: *const c_char) {
    commands::remove(unsafe { list(list_name) }, &unsafe { arg(id) });
}

/// Up (-1) or down (1) in its list.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_command_shift(list_name: *const c_char, id: *const c_char, step: i32) {
    commands::shift(unsafe { list(list_name) }, &unsafe { arg(id) }, step as isize);
}

/// The form opens for an entry (empty: a new one). Gives its title.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_command_begin(list_name: *const c_char, id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    let draft = Draft::load(unsafe { list(list_name) }, Some(id.as_str()).filter(|i| !i.is_empty()));
    let title = draft.title();
    DRAFT.with(|d| *d.borrow_mut() = draft);
    out(title)
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_command_rows() -> *mut c_char {
    lines(&DRAFT.with(|d| d.borrow().rows()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_command_row(id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    lines(DRAFT.with(|d| d.borrow().row_of(&id)).as_slice())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_command_set(id: *const c_char, value: *const c_char) {
    let (id, value) = unsafe { (arg(id), arg(value)) };
    DRAFT.with(|d| d.borrow_mut().set(&id, &value));
}

/// Null when it was saved, else the id of the wrong row and why.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_command_save() -> *mut c_char {
    match DRAFT.with(|d| d.borrow().save()) {
        Ok(()) => std::ptr::null_mut(),
        Err(p) => out([p.id, &p.text].join(FIELD)),
    }
}

/// The window's own shortcuts, one row each: keys and what they do.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_shortcuts_taken(rows: *const c_char) {
    let rows = unsafe { arg(rows) };
    commands::set_taken(rows.split(ROW).filter_map(|r| r.split_once(FIELD)).map(|(k, w)| (k.to_string(), w.to_string())));
}

/// Run a command on entries `idx` of browser `browser_id`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_command_run(id: *const c_char, browser_id: u64, idx: *const u32, n: u32) {
    let Some(dir) = browser(browser_id).map(|b| b.location()) else { return };
    let items = unsafe { chosen(browser_id, idx, n) }.into_iter().map(|e| Item { place: dir.join(&e.name), is_dir: e.is_dir }).collect();
    let ui: Rc<dyn CommandUi> = ui();
    commands::run(&ui, &unsafe { arg(id) }, &dir, items);
}

/// End the command of an output window.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_command_stop(window: u64) {
    RUNNING.with(|r| {
        if let Some(stop) = r.borrow().get(&window) {
            stop();
        }
    });
}

struct Window(u64);

fn event(window: u64, kind: i32, text: &str) {
    let t = CString::new(format!("{window}\t{}", text.replace('\0', "␀"))).unwrap_or_default();
    (host().event)(0, kind, t.as_ptr());
}

impl CommandUi for Ui {
    fn output(&self, title: &str, stop: Box<dyn Fn()>) -> Box<dyn Output> {
        let window = NEXT.replace(NEXT.get() + 1);
        RUNNING.with(|r| r.borrow_mut().insert(window, stop));
        event(window, EVENT_OUTPUT_OPENS, title);
        Box::new(Window(window))
    }
}

impl Output for Window {
    fn add(&self, text: &str) {
        event(self.0, EVENT_OUTPUT, text);
    }

    fn finished(&self, how: &str) {
        RUNNING.with(|r| r.borrow_mut().remove(&self.0));
        event(self.0, EVENT_OUTPUT_ENDS, how);
    }
}
