//! The C interface, continued: what a tab has of its own (name, colour, pin),
//! marks for what differs from the other pane, the text filter and free space.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_char;

use shellship_model::copyto::CopyTo;
use shellship_model::favorite::Favorite;
use shellship_model::history::Narrow;
use shellship_model::marks::{self, Mark};
use shellship_model::programs::OpenWith;
use shellship_model::settings::{self, Change};
use shellship_model::tablook::{Look, TabOptions};
use shellship_model::vfs::Location;

use crate::ffi::{EVENT_LOOK, arg, browser, host, out};
use crate::more::done;
use crate::ops::{chosen, indices, items};
use crate::options::FIELD;
use crate::tools::open;

thread_local! {
    static LOOKS: RefCell<HashMap<u64, Look>> = RefCell::default();
}

pub(crate) fn start(id: u64, look: Look) {
    static HEARS: std::sync::Once = std::sync::Once::new();
    // The tabs have the colours of the connections.
    HEARS.call_once(|| {
        settings::listen(|change| {
            if change == Change::Favorites {
                let all: Vec<u64> = LOOKS.with(|l| l.borrow().keys().copied().collect());
                all.into_iter().for_each(|id| (host().event)(id, EVENT_LOOK, std::ptr::null()));
            }
            true
        });
    });
    LOOKS.with(|l| l.borrow_mut().insert(id, look));
}

pub(crate) fn forget(id: u64) {
    LOOKS.with(|l| l.borrow_mut().remove(&id));
}

fn look(id: u64) -> Look {
    LOOKS.with(|l| l.borrow().get(&id).cloned()).unwrap_or_default()
}

/// As it is shown.
fn seen(id: u64) -> Look {
    browser(id).map(|b| look(id).at(&b.location())).unwrap_or_default()
}

fn change(id: u64, new: Look) {
    // The tab can be gone by now.
    if LOOKS.with(|l| l.borrow_mut().get_mut(&id).map(|l| *l = new)).is_some() {
        (host().event)(id, EVENT_LOOK, std::ptr::null());
    }
}

/// The tab for the session and workspaces: its look and location.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_stored(id: u64) -> *mut c_char {
    out(browser(id).map(|b| look(id).join(&b.location().encode())).unwrap_or_default())
}

/// The same for a duplicate, which is not pinned.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_copy(id: u64) -> *mut c_char {
    out(browser(id).map(|b| Look { pinned: false, ..look(id) }.join(&b.location().encode())).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_title(id: u64) -> *mut c_char {
    out(browser(id).map(|b| look(id).title(&b.location())).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_pinned(id: u64) -> bool {
    look(id).pinned
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_pin(id: u64, on: bool) {
    change(id, Look { pinned: on, ..look(id) });
}

/// The colour of a tab ("" for none).
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_colour(id: u64) -> *mut c_char {
    out(seen(id).rgb().unwrap_or_default())
}

/// The icon of a tab for `look::named`; empty: the usual one.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_icon(id: u64) -> *mut c_char {
    let look = seen(id);
    let Some(b) = browser(id).filter(|_| !look.icon.is_empty() || !look.colour.is_empty()) else { return out("") };
    out(crate::ffi::picture(&shellship_model::signs::Sign { icon: look.picture(&b.location()), colour: look.colour }))
}

/// How the colours are shown: 1 for a bar (0: a frame), and 2 for a tint.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tab_colour_style() -> u32 {
    let s = shellship_model::tablook::style();
    u32::from(s.bar) | u32::from(s.tint) << 1
}

/// The sign for the pin into `pixels`, which has size x size x 4 bytes
/// (RGBA, premultiplied); false if the tab has none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tab_badge(id: u64, size: u32, pixels: *mut u8) -> bool {
    let Some(all) = seen(id).badge(size as usize) else { return false };
    // SAFETY: the caller has this much room, see above.
    unsafe { std::ptr::copy_nonoverlapping(all.as_ptr(), pixels, all.len()) };
    true
}

/// Add to Favorites, for the folders of browsers `left` and `right`; `active`: the pane that is used.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_add_favorite(left: u64, right: u64, active: u32) {
    if let (Some(l), Some(r)) = (browser(left), browser(right)) {
        open(Favorite::add([&l.location(), &r.location()], active as usize));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_edit_favorite(id: *const c_char) -> bool {
    Favorite::edit(&unsafe { arg(id) }).map(open).is_some()
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_tool_tab_options(id: u64) {
    if let Some(b) = browser(id) {
        open(TabOptions::open(&b.location(), look(id), move |new| change(id, new)));
    }
}

/// Whether a list that is filtered by `text` shows `name`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_filter_fits(text: *const c_char, name: *const c_char) -> bool {
    let (text, name) = unsafe { (arg(text), arg(name)) };
    Narrow { text, ..Narrow::default() }.fits(&name)
}

const MARKS: [Mark; 4] = [Mark::Only, Mark::Newer, Mark::Older, Mark::Size];

/// How each entry of browser `id` differs from the list of `other`: 0 not at
/// all, or a number for shellship_mark.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_marks(id: u64, other: u64, all: *mut u8, n: u32) {
    let (Some(a), Some(b)) = (browser(id), browser(other)) else { return };
    let marks = marks::compare(&a.entries(), &b.entries());
    for (i, e) in a.entries().iter().enumerate().take(n as usize) {
        let mark = marks.get(&e.name).and_then(|m| MARKS.iter().position(|x| x == m)).map_or(0, |p| p as u8 + 1);
        // SAFETY: `all` has room for `n`.
        unsafe { *all.add(i) = mark };
    }
}

/// The sign, the text and the id of a mark.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_mark(n: u8) -> *mut c_char {
    let mark = MARKS.get((n as usize).wrapping_sub(1));
    out(mark.map(|m| [m.sign(), m.text(), m.id()].join(FIELD)).unwrap_or_default())
}

/// `req` is answered with the free space in the folder, or an empty text if it is not known.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_free_space(req: u64, id: u64) {
    let Some(loc) = browser(id).map(|b| b.location()) else { return done(req, "") };
    shellship_model::exec::spawn_local(async move {
        let free = shellship_model::vfs::free_space(&loc).await;
        done(req, &free.map(shellship_model::fmt::human_size).unwrap_or_default());
    });
}

/// Copy or move entries `idx` into a folder to choose. `tabs`: the open
/// folders, one per line, that of the other pane first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_copy_to(id: u64, idx: *const u32, n: u32, tabs: *const c_char, is_move: bool) {
    let Some(b) = browser(id) else { return };
    let (list, tabs) = unsafe { (items(id, indices(idx, n)), arg(tabs)) };
    open(CopyTo::open(&b.location(), list, tabs.lines().filter_map(Location::decode).collect(), is_move));
}

/// Choose the program for the files among entries `idx`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_tool_open_with(id: u64, idx: *const u32, n: u32) {
    let Some(b) = browser(id) else { return };
    let files = unsafe { chosen(id, idx, n) }.iter().filter(|e| !e.is_dir).map(|e| b.location().join(&e.name)).collect();
    open(OpenWith::open(files));
}
