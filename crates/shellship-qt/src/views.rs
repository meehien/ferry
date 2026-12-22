//! The C interface, continued: how the folder of a tab is shown, its groups,
//! and the window with its options (shellship_model::views). Rows as in options.rs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_char;

use shellship_model::views::{self, Form, Group, Groups, Tab};

use crate::ffi::{arg, browser, out};
use crate::options::{FIELD, lines};

thread_local! {
    static TABS: RefCell<HashMap<u64, Tab>> = RefCell::default();
    static GROUPS: RefCell<HashMap<u64, Groups>> = RefCell::default();
    /// Of the options window; there is one at a time.
    static FORM: RefCell<Option<Form>> = const { RefCell::new(None) };
}

pub(crate) fn forget(id: u64) {
    TABS.with(|t| t.borrow_mut().remove(&id));
    GROUPS.with(|g| g.borrow_mut().remove(&id));
}

fn tab(id: u64) -> Tab {
    TABS.with(|t| t.borrow().get(&id).cloned()).unwrap_or_default()
}

/// View, column that gives the order, descending, folders first, groups by,
/// hidden files, row height, sizes of folders.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view(id: u64) -> *mut c_char {
    let Some(b) = browser(id) else { return std::ptr::null_mut() };
    let v = tab(id).view(&b.location());
    let flag = |b: bool| if b { "1" } else { "0" };
    out([v.mode.as_str(), &v.sort, flag(v.descending), flag(v.folders_first), v.group.id(), flag(v.show_hidden), v.density.id(), flag(v.counts(b.location().server().is_some()))].join(FIELD))
}

/// Count the sizes of the folders if the options want them; `again`: also those that are known.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_count_sizes(id: u64, again: bool) {
    let Some(b) = browser(id) else { return };
    let loc = b.location();
    b.count_sizes(tab(id).view(&loc).counts(loc.server().is_some()), again);
}

/// A click on a header: for this tab, or kept with the folder's own options.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_view_sort(id: u64, column: *const c_char, descending: bool) {
    let Some(b) = browser(id) else { return };
    // Nothing borrowed: a change can call back.
    let mut t = tab(id);
    t.sort_by(&b.location(), &unsafe { arg(column) }, descending);
    TABS.with(|all| all.borrow_mut().insert(id, t));
}

/// Change an option of the set that the tab's folder uses.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_view_set(id: u64, option: *const c_char, value: *const c_char) {
    if let Some(b) = browser(id) {
        views::set(&b.location(), &unsafe { arg(option) }, &unsafe { arg(value) });
    }
}

/// The place of each entry's group in the list; false when there are no groups.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_view_groups(id: u64, places: *mut u32, n: u32) -> bool {
    let Some(b) = browser(id) else { return false };
    let groups = Groups::new(&tab(id).view(&b.location()));
    let grouped = groups.by() != Group::None;
    if grouped {
        for (i, e) in b.entries().iter().enumerate().take(n as usize) {
            // SAFETY: `places` has room for `n`.
            unsafe { *places.add(i) = groups.place(e) };
        }
    }
    GROUPS.with(|g| g.borrow_mut().insert(id, groups));
    grouped
}

/// The title of a group with so many entries, and whether it is open.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_group(id: u64, place: u32, count: u32) -> *mut c_char {
    let Some(b) = browser(id) else { return std::ptr::null_mut() };
    GROUPS.with(|g| {
        let g = g.borrow();
        let Some(g) = g.get(&id) else { return std::ptr::null_mut() };
        let h = g.header(&b.location(), place, count);
        out([h.text().as_str(), if h.open { "1" } else { "0" }].join(FIELD))
    })
}

/// Close or open a group.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_group_toggle(id: u64, place: u32) {
    let Some(b) = browser(id) else { return };
    GROUPS.with(|g| {
        if let Some(g) = g.borrow().get(&id) {
            g.toggle(&b.location(), place);
        }
    });
}

/// The columns and groups to choose from in menus: id and title of each.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_group_kinds() -> *mut c_char {
    out(Group::ALL.iter().map(|(_, id, title)| [*id, *title].join(FIELD)).collect::<Vec<_>>().join(crate::options::ROW))
}

// ---- the window ----------------------------------------------------------------------------------

fn form<T>(f: impl FnOnce(&mut Form) -> T) -> Option<T> {
    FORM.with(|o| o.borrow_mut().as_mut().map(f))
}

/// The window opens for the folder of a tab.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_begin(id: u64) {
    let new = browser(id).map(|b| Form::new(&b.location(), &tab(id)));
    FORM.with(|f| *f.borrow_mut() = new);
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_rows() -> *mut c_char {
    lines(&form(|f| f.rows()).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_view_row(id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    lines(form(|f| f.row_of(&id)).flatten().as_slice())
}

/// Active at once. An empty value is the normal one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_view_row_set(id: *const c_char, value: *const c_char) {
    let (id, value) = unsafe { (arg(id), arg(value)) };
    form(|f| f.set(&id, &value));
}

/// Text of the button that takes away the set in use; null without one.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_back() -> *mut c_char {
    form(|f| f.back()).flatten().map_or(std::ptr::null_mut(), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_go_back() {
    form(|f| f.go_back());
}

/// The question before all folders are shown like this one: heading and text.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_question() -> *mut c_char {
    let (heading, text) = form(|f| f.question()).unwrap_or_default();
    out([heading, text].join(FIELD))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_view_apply_to_all() {
    form(|f| f.apply_to_all());
}
