//! The menus: C++ asks for the items when a menu opens and says which one was used.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;

use shellship_ui::draw::Colour;
use shellship_ui::menu::{self, Group, Source, What};

use crate::bridge::{Check, Give, Hold, List, Text};

enum Kept {
    Source(Source),
    Do(Rc<dyn Fn()>),
}

thread_local! {
    static KEPT: RefCell<HashMap<u64, Kept>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

#[repr(C)]
pub enum ItemKind {
    Do,
    Sub,
    Line,
    Gap,
    Heading,
}

/// `what`, `edit`, `remove` and `pin` are numbers for `menu_use`, and that of a `Sub` is for `menu_items`. 0: it has none.
#[repr(C)]
pub struct Item {
    pub kind: ItemKind,
    pub id: Text,
    pub label: Text,
    pub keys: Text,
    pub enabled: bool,
    pub on: Check,
    pub radio: bool,
    pub dot: *const Colour,
    pub picture: Text,
    pub picture_colour: *const Colour,
    pub what: u64,
    pub edit: u64,
    pub remove: u64,
    pub pin: u64,
    pub pinned: bool,
    pub group: *const Group,
}

fn keep(k: Kept) -> u64 {
    let id = NEXT.replace(NEXT.get() + 1);
    KEPT.with_borrow_mut(|m| m.insert(id, k));
    id
}

pub fn source(s: &Source) -> u64 {
    keep(Kept::Source(s.clone()))
}

/// The menu of a title of the menu bar.
#[unsafe(no_mangle)]
pub extern "C" fn menu_of_bar(n: usize) -> u64 {
    menu::bar().get(n).map_or(0, |(_, s)| source(s))
}

/// Gives the items of a menu to `take`, one after the other.
#[unsafe(no_mangle)]
pub extern "C" fn menu_items(source: u64, to: *mut c_void, take: extern "C" fn(*mut c_void, *const Item)) {
    let Some(s) = KEPT.with_borrow(|m| if let Some(Kept::Source(s)) = m.get(&source) { Some(s.clone()) } else { None }) else { return };
    let hold = Hold::default();
    for i in s() {
        let (kind, what) = match &i.what {
            What::Do(f) => (ItemKind::Do, keep(Kept::Do(f.clone()))),
            What::Sub(s) => (ItemKind::Sub, self::source(s)),
            What::Line => (ItemKind::Line, 0),
            What::Gap => (ItemKind::Gap, 0),
            What::Heading => (ItemKind::Heading, 0),
        };
        let of = |f: Option<&Rc<dyn Fn()>>| f.map_or(0, |f| keep(Kept::Do(f.clone())));
        let item = Item {
            kind,
            id: Text::new(i.id.as_bytes()),
            label: i.label.give(&hold),
            keys: i.keys.give(&hold),
            enabled: i.enabled,
            on: i.on.give(&hold),
            radio: i.radio,
            dot: i.dot.give(&hold),
            picture: i.picture.as_ref().map_or(Text::NONE, |(name, _)| name.give(&hold)),
            picture_colour: i.picture.as_ref().map_or(std::ptr::null(), |(_, c)| c.give(&hold)),
            what,
            edit: of(i.edits.as_ref().map(|e| &e.edit)),
            remove: of(i.edits.as_ref().map(|e| &e.remove)),
            pin: of(i.pin.as_ref().map(|p| &p.1)),
            pinned: i.pin.as_ref().is_some_and(|p| p.0),
            group: i.group.give(&hold),
        };
        take(to, &item);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn menu_use(id: u64) {
    let f = KEPT.with_borrow(|m| if let Some(Kept::Do(f)) = m.get(&id) { Some(f.clone()) } else { None });
    if let Some(f) = f {
        f();
    }
}

/// The menu that had these numbers is gone.
#[unsafe(no_mangle)]
pub extern "C" fn menu_gone(ids: List<u64>) {
    let gone: Vec<Option<Kept>> = KEPT.with_borrow_mut(|m| ids.all().iter().map(|id| m.remove(id)).collect());
    // Not borrowed here: what an item held can have menus of its own.
    drop(gone);
}
