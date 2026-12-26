//! The long lists: C++ has a number of each, asks for the rows that are on the screen, and hears what changed.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use shellship_ui::draw::{self, Changed, Rows};

use crate::bridge::{Entry, Give, Hold, Line};
use crate::host;

type Known<T> = RefCell<Vec<(u64, Weak<Rows<T>>)>>;

thread_local! {
    static ENTRIES: Known<draw::Entry> = const { RefCell::new(Vec::new()) };
    static LINES: Known<draw::Line> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

#[repr(C)]
pub enum RowsChange {
    /// Everything: ask for the size again.
    All,
    /// From `at`: so many went, and so many came.
    Some,
    /// Only what the row at `at` shows.
    One,
}

fn number<T: Clone + PartialEq + 'static>(known: &Known<T>, rows: &Rc<Rows<T>>) -> u64 {
    let mut known = known.borrow_mut();
    if let Some((id, _)) = known.iter().find(|(_, r)| std::ptr::eq(r.as_ptr(), Rc::as_ptr(rows))) {
        return *id;
    }
    known.retain(|(_, r)| r.strong_count() > 0);
    let id = NEXT.replace(NEXT.get() + 1);
    known.push((id, Rc::downgrade(rows)));
    rows.watch(move |c| match c {
        Changed::Reset => (host().rows_changed)(id, RowsChange::All, 0, 0, 0),
        Changed::Rows { at, removed, added } => (host().rows_changed)(id, RowsChange::Some, at, removed, added),
        Changed::Row(n) => (host().rows_changed)(id, RowsChange::One, n, 0, 0),
    });
    id
}

fn find<T>(known: &Known<T>, id: u64) -> Option<Rc<Rows<T>>> {
    known.borrow().iter().find(|(n, _)| *n == id).and_then(|(_, r)| r.upgrade())
}

pub fn entries(rows: &Rc<Rows<draw::Entry>>) -> u64 {
    ENTRIES.with(|k| number(k, rows))
}
pub fn lines(rows: &Rc<Rows<draw::Line>>) -> u64 {
    LINES.with(|k| number(k, rows))
}

#[unsafe(no_mangle)]
pub extern "C" fn list_size(id: u64) -> usize {
    ENTRIES.with(|k| find(k, id)).map(|r| r.len()).or_else(|| LINES.with(|k| find(k, id)).map(|r| r.len())).unwrap_or(0)
}

/// Gives the entry of a row to `take`, if it is there.
#[unsafe(no_mangle)]
pub extern "C" fn list_entry(id: u64, row: usize, to: *mut c_void, take: extern "C" fn(*mut c_void, *const Entry)) {
    if let Some(e) = ENTRIES.with(|k| find(k, id)).and_then(|r| r.get(row)) {
        let hold = Hold::default();
        take(to, &e.give(&hold));
    }
}

/// Gives the line of a row to `take`, if it is there.
#[unsafe(no_mangle)]
pub extern "C" fn list_line(id: u64, row: usize, to: *mut c_void, take: extern "C" fn(*mut c_void, *const Line)) {
    if let Some(l) = LINES.with(|k| find(k, id)).and_then(|r| r.get(row)) {
        let hold = Hold::default();
        take(to, &l.give(&hold));
    }
}
