//! The C interface, continued: the window of one shellship_model::tool::Tool.
//! There is one at a time.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::ffi::c_char;
use std::rc::Rc;

use shellship_model::finder::Finder;
use shellship_model::archives::{self, Compress};
use shellship_model::edit::EditUi;
use shellship_model::fileops;
use shellship_model::jobs::Item;
use shellship_model::links::Link;
use shellship_model::renames::Renames;
use shellship_model::tool::{Mark, News, Tell, Tool};
use shellship_model::vfs::Location;

use crate::ffi::{arg, browser, out};
use crate::more::done;
use crate::ops::{TRANSFER_NOTHING, answer, chosen};
use crate::options::{FIELD, ROW, lines};

/// The open tool, and what its window was not told yet.
struct Open {
    tool: Rc<dyn Tool>,
    news: RefCell<VecDeque<String>>,
    waiting: Cell<Option<u64>>,
}

/// What a tool wants to copy or move, until its window asks for it.
struct Wanted {
    items: Vec<Item>,
    dest: Location,
    taken: HashSet<String>,
    is_move: bool,
}

thread_local! {
    static WANTED: RefCell<Option<Wanted>> = const { RefCell::new(None) };
    static OPEN: RefCell<Option<Rc<Open>>> = const { RefCell::new(None) };
}

fn now() -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().clone())
}

pub(crate) fn open(tool: Rc<dyn Tool>) {
    OPEN.with(|o| *o.borrow_mut() = Some(Rc::new(Open { tool, news: RefCell::default(), waiting: Cell::new(None) })));
}

impl Open {
    fn tell(self: &Rc<Self>) -> Tell {
        let weak = Rc::downgrade(self);
        Rc::new(move |news| {
            let Some(o) = weak.upgrade() else { return };
            let text = match news {
                News::Changed => "changed".to_string(),
                News::Done(dir, name) => format!("done{FIELD}{}{FIELD}{}", dir.encode(), name.unwrap_or_default()),
                News::Failed(errors) => format!("failed{FIELD}{}", errors.join("\n")),
                News::Options => "options".to_string(),
                News::Close => "close".to_string(),
                News::Transfer { items, dest, taken, is_move } => {
                    WANTED.with(|w| *w.borrow_mut() = Some(Wanted { items, dest, taken, is_move }));
                    "transfer".to_string()
                }
                News::Open(files, with) => {
                    let ui: Rc<dyn EditUi> = crate::ops::ui();
                    shellship_model::edit::open(&ui, files, with);
                    "close".to_string()
                }
                News::Show(dir, name) => format!("show{FIELD}{}{FIELD}{name}", dir.encode()),
            };
            // One change is as good as many.
            if o.news.borrow().back() != Some(&text) {
                o.news.borrow_mut().push_back(text);
            }
            o.answer();
        })
    }

    fn answer(&self) {
        if self.news.borrow().is_empty() {
            return;
        }
        if let Some(req) = self.waiting.take() {
            let text = self.news.borrow_mut().pop_front().unwrap_or_default();
            done(req, &text);
        }
    }
}

/// Rename entries `idx` of browser `id` in one go.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_rename(id: u64, idx: *const u32, n: u32) {
    let Some(b) = browser(id) else { return };
    let taken = b.entries().iter().map(|e| e.name.clone()).collect();
    open(Renames::open(&b.location(), unsafe { chosen(id, idx, n) }, taken));
}

/// Pack entries `idx` of browser `id` into an archive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_compress(id: u64, idx: *const u32, n: u32) {
    let Some(b) = browser(id) else { return };
    let taken = b.entries().iter().map(|e| e.name.clone()).collect();
    open(Compress::open(&b.location(), unsafe { chosen(id, idx, n) }, taken));
}

/// Is one of entries `idx` an archive? With `extract` they are extracted, too.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_archives(id: u64, idx: *const u32, n: u32, extract: bool) -> bool {
    let Some(b) = browser(id) else { return false };
    let entries = unsafe { chosen(id, idx, n) };
    if extract { archives::extract(&b.location(), &entries) } else { entries.iter().any(archives::is_archive) }
}

/// Find files in the folder of browser `id`.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_find(id: u64) {
    if let Some(b) = browser(id) {
        open(Finder::open(&b.location()));
    }
}

/// A new symbolic link in the folder of browser `id`; `to`: the entry that it leads to, or empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_link(id: u64, to: *const c_char) {
    let Some(b) = browser(id) else { return };
    let (dir, to) = (b.location(), unsafe { arg(to) });
    let to = (!to.is_empty()).then(|| dir.join(&to));
    open(Link::new(&dir, to.as_ref(), b.entries().iter().map(|e| e.name.clone()).collect()));
}

/// Where the link `name` leads. `req` is answered with an empty text when the
/// tool is open, or with what went wrong.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_change_link(req: u64, id: u64, name: *const c_char) {
    let Some(b) = browser(id) else { return };
    let (dir, name) = (b.location(), unsafe { arg(name) });
    shellship_model::exec::spawn_local(async move {
        match shellship_model::fileops::link_target(&dir.join(&name)).await {
            Ok(target) => {
                open(Link::change(&dir, &name, target));
                done(req, "");
            }
            Err(e) => done(req, &format!("Can't read “{name}”: {e}")),
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_close() {
    if let Some(o) = OPEN.with(|o| o.borrow_mut().take()) {
        o.tool.close();
    }
}

/// Start what the news "transfer" is about; the result is that of shellship_transfer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_transfer(plan: *mut u64, heading: *mut *mut c_char, body: *mut *mut c_char) -> i32 {
    let Some(w) = WANTED.with(|w| w.borrow_mut().take()) else { return TRANSFER_NOTHING };
    unsafe { answer(fileops::transfer(w.items, &w.dest, w.taken, w.is_move, None), plan, heading, body) }
}

/// `req` is answered with the next news: changed, options, done, failed, show, transfer or close.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_wait(req: u64) {
    if let Some(o) = now() {
        o.waiting.set(Some(req));
        o.answer();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_title() -> *mut c_char {
    out(now().map(|o| o.tool.title()).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_rows() -> *mut c_char {
    lines(&now().map(|o| o.tool.rows()).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_row(id: *const c_char) -> *mut c_char {
    let id = unsafe { arg(id) };
    lines(now().and_then(|o| o.tool.row_of(&id)).as_slice())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_set(id: *const c_char, value: *const c_char) {
    if let Some(o) = now() {
        let (id, value) = unsafe { (arg(id), arg(value)) };
        o.tool.set(&id, &value);
    }
}

/// The heads of the table; empty when it has none.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_columns() -> *mut c_char {
    out(now().map(|o| o.tool.columns().join(FIELD)).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_count() -> u32 {
    now().map_or(0, |o| o.tool.count() as u32)
}

/// 0 plain, 1 dim or 2 a problem, the hint, then the cells.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_line(n: u32) -> *mut c_char {
    let Some(o) = now() else { return out("") };
    let l = o.tool.line(n as usize);
    let mark = match l.mark {
        Mark::None => 0,
        Mark::Dim => 1,
        Mark::Problem => 2,
    };
    out(format!("{mark}{FIELD}{}{FIELD}{}", l.hint, l.cells.join(FIELD)))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_open(n: u32) {
    if let Some(o) = now() {
        o.tool.open(n as usize, &o.tell());
    }
}

/// The line below, the text of the button, and 1 when it can be pressed.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_state() -> *mut c_char {
    let Some(o) = now() else { return out("") };
    let (text, possible) = o.tool.button();
    out([o.tool.status(), text, (possible as i32).to_string()].join(ROW))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_press() {
    if let Some(o) = now() {
        o.tool.clone().press(o.tell());
    }
}
