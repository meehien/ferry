//! The C interface, continued: the checksums window (shellship_model::checksums)
//! and Duplicate. A window holds the number of its sheet.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_char;
use std::rc::Rc;

use shellship_model::checksums::{Kind, Sheet};
use shellship_model::fileops::{self, Start};

use crate::ffi::{arg, browser, out};
use crate::more::done;
use crate::ops::{chosen, toast};
use crate::options::{FIELD, ROW};

struct Open {
    sheet: Rc<Sheet>,
    /// The request that the next change answers.
    waiting: Cell<Option<u64>>,
    /// Something changed while no request was there.
    changed: Cell<bool>,
}

thread_local! {
    static OPEN: RefCell<HashMap<u64, Rc<Open>>> = RefCell::default();
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

fn get(sheet: u64) -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().get(&sheet).cloned())
}

fn text(sheet: u64, f: impl FnOnce(&Sheet) -> String) -> *mut c_char {
    out(get(sheet).map(|o| f(&o.sheet)).unwrap_or_default())
}

/// The sums of entries `idx` of browser `id`, beside the files of browser
/// `other`. 0 when no file is selected, which a message says.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_sums_open(id: u64, idx: *const u32, n: u32, other: u64) -> u64 {
    let (Some(b), Some(o)) = (browser(id), browser(other)) else { return 0 };
    let there = o.entries().iter().filter(|e| !e.is_dir).map(|e| e.name.clone()).collect();
    match Sheet::new(&b.location(), &unsafe { chosen(id, idx, n) }, &o.location(), &there) {
        Ok(sheet) => {
            let id = NEXT.with(|n| n.replace(n.get() + 1));
            OPEN.with(|o| o.borrow_mut().insert(id, Rc::new(Open { sheet, waiting: Cell::new(None), changed: Cell::new(false) })));
            id
        }
        Err(why) => {
            toast(why);
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_close(sheet: u64) {
    OPEN.with(|o| o.borrow_mut().remove(&sheet));
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_kinds() -> *mut c_char {
    out(Kind::ALL.map(Kind::label).join(ROW))
}

/// Calculate all sums anew, of kind number `kind`.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_calculate(sheet: u64, kind: u32) {
    let (Some(o), Some(kind)) = (get(sheet), Kind::ALL.get(kind as usize)) else { return };
    let weak = Rc::downgrade(&o);
    o.sheet.calculate(*kind, move || {
        let Some(o) = weak.upgrade() else { return };
        match o.waiting.take() {
            Some(req) => done(req, ""),
            None => o.changed.set(true),
        }
    });
}

/// `req` is answered at the next change.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_wait(sheet: u64, req: u64) {
    let Some(o) = get(sheet) else { return };
    if o.changed.take() { done(req, "") } else { o.waiting.set(Some(req)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_title(sheet: u64) -> *mut c_char {
    text(sheet, Sheet::title)
}

/// The two folders; the second is empty when it has none of the files.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_places(sheet: u64) -> *mut c_char {
    text(sheet, |s| s.places().map(Option::unwrap_or_default).join(FIELD))
}

/// Name, sum here, sum there, and 1 for the same, 0 for different or nothing.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_rows(sheet: u64) -> *mut c_char {
    text(sheet, |s| {
        let row = |r: &shellship_model::checksums::Row| format!("{}{FIELD}{}{FIELD}{}{FIELD}{}", r.name, r.sums[0].text(), r.sums[1].text(), r.same().map_or("", |s| if s { "1" } else { "0" }));
        s.rows().iter().map(row).collect::<Vec<_>>().join(ROW)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_status(sheet: u64) -> *mut c_char {
    text(sheet, Sheet::status)
}

/// What a pasted sum says about the files; empty while there is none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_sums_compare(sheet: u64, sum: *const c_char) -> *mut c_char {
    let sum = unsafe { arg(sum) };
    text(sheet, |s| s.compare(&sum))
}

/// All sums as sha256sum prints them.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_sums_text(sheet: u64) -> *mut c_char {
    text(sheet, Sheet::as_text)
}

/// Copies of entries `idx` of browser `id` beside them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_duplicate(id: u64, idx: *const u32, n: u32) {
    let Some(b) = browser(id) else { return };
    let items = fileops::items_in(&b.location(), &unsafe { chosen(id, idx, n) });
    let taken = b.entries().iter().map(|e| e.name.clone()).collect();
    if let Start::Refuse(why) = fileops::duplicate(items, &b.location(), taken) {
        toast(&why);
    }
}
