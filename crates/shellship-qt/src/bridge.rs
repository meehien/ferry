//! What a window shows and what the C++ half does, as C has it. `build.rs` makes the C++ header of this. The values are
//! those of `shellship_ui::draw` with the same names; a field that is missing here does not compile. Everything a pointer
//! leads to lives until the call returns.

use std::any::Any;
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;

use shellship_ui::draw::{self, BtnKind, Colour, Fold, Form, Line as DrawnLine, Mark, PaneState, Panes, RowKind, Rows, Sort, Stand, ToolKind, ToolsAt, ViewMode};
use shellship_ui::menu::Group;

use crate::lists::{self, RowsChange};

/// Bytes, UTF-8 except in the names of files. `at` is null for a text that is not there.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    pub at: *const u8,
    pub size: usize,
}

impl Text {
    pub const NONE: Text = Text { at: std::ptr::null(), size: 0 };

    pub fn new(b: &[u8]) -> Text {
        Text { at: b.as_ptr(), size: b.len() }
    }
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: made by `new` or by C++ from a byte array that lives during the call.
        if self.at.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(self.at, self.size) } }
    }
    pub fn str(&self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
    /// Without one: what C++ gives as a null string.
    pub fn some(&self) -> Option<String> {
        (!self.at.is_null()).then(|| self.str())
    }
    pub fn path(&self) -> PathBuf {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(self.bytes()))
    }
}

/// `at` is null for a list that is not there.
#[repr(C)]
pub struct List<T> {
    pub at: *const T,
    pub size: usize,
}

impl<T> List<T> {
    pub fn new(all: &[T]) -> List<T> {
        List { at: all.as_ptr(), size: all.len() }
    }
    pub fn all(&self) -> &[T] {
        // SAFETY: as in `Text::bytes`.
        if self.at.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(self.at, self.size) } }
    }
}

/// A place in the window in pixels.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct At {
    pub x: f32,
    pub y: f32,
}

impl From<At> for (f32, f32) {
    fn from(a: At) -> (f32, f32) {
        (a.x, a.y)
    }
}

#[repr(C)]
pub enum Check {
    None,
    Off,
    On,
}

// ---- what is drawn -------------------------------------------------------------------------------------

#[repr(C)]
pub struct Btn {
    pub id: Text,
    pub label: Text,
    pub icon: Text,
    pub enabled: bool,
    pub kind: BtnKind,
    pub tip: Text,
    pub on: bool,
    pub opens: bool,
    pub usual: bool,
}

#[repr(C)]
pub struct Tab {
    pub title: Text,
    pub icon: Text,
    pub tip: Text,
    pub pinned: bool,
    pub colour: *const Colour,
    pub on: bool,
}

#[repr(C)]
pub struct Crumb {
    pub text: Text,
    pub tip: Text,
    pub last: bool,
}

#[repr(C)]
pub struct Column {
    pub id: Text,
    pub title: Text,
    pub width: f32,
    pub right: bool,
    pub mono: bool,
    pub tags: bool,
    pub sort: Sort,
    pub icon: bool,
}

#[repr(C)]
pub struct Entry {
    pub name: Text,
    pub icon: Text,
    pub cells: List<Text>,
    pub tags: List<Colour>,
    pub sign: Text,
    pub sign_colour: *const Colour,
    pub tip: Text,
    pub header: bool,
    pub open: bool,
    pub selected: bool,
    pub current: bool,
    pub dim: bool,
}

/// `rows` is the number of a list, see `entry()`.
#[repr(C)]
pub struct Pane {
    pub tabs: List<Tab>,
    pub crumbs: List<Crumb>,
    pub columns: List<Column>,
    pub rows: u64,
    pub active: bool,
    pub mode: ViewMode,
    pub row_height: f32,
    pub icon_size: f32,
    pub zebra: bool,
    pub status_bar: bool,
    pub state: PaneState,
    pub message: Text,
    pub empty: Text,
    pub path: Text,
    pub filtering: bool,
    pub filter: Text,
    pub before: List<List<Entry>>,
    pub after: List<Entry>,
}

#[repr(C)]
pub struct Spot {
    pub status: Text,
    pub scroll_tick: i32,
    pub scroll_row: i32,
    pub top_tick: i32,
}

#[repr(C)]
pub struct Cell {
    pub label: Text,
    pub on: bool,
    pub part: bool,
    pub tip: Text,
}

#[repr(C)]
pub struct Row {
    pub id: Text,
    pub kind: RowKind,
    pub title: Text,
    pub help: Text,
    pub value: Text,
    pub hint: Text,
    pub detail: Text,
    pub icon: Text,
    pub choices: List<Text>,
    pub choice: Text,
    pub on: bool,
    pub enabled: bool,
    pub changed: bool,
    pub bad: bool,
    pub unit: Text,
    pub colour: *const Colour,
    pub cells: List<Cell>,
    pub buttons: List<Btn>,
    pub part: usize,
    pub among: Text,
    pub range: Range,
    pub mono: bool,
    pub colours: List<Colour>,
    pub wide: bool,
    pub lines: List<Line>,
    pub tools: List<Tool>,
}

#[repr(C)]
pub struct Range {
    pub least: u32,
    pub most: u32,
    pub step: u32,
}

#[repr(C)]
pub struct Line {
    pub cells: List<Text>,
    pub detail: Text,
    pub icon: Text,
    pub colour: *const Colour,
    pub mark: Mark,
    pub check: Check,
    pub tip: Text,
    pub selected: bool,
    pub current: bool,
    pub header: bool,
}

#[repr(C)]
pub struct Side {
    pub title: Text,
    pub detail: Text,
    pub icon: Text,
    pub header: bool,
    pub colour: *const Colour,
    pub on: bool,
    pub sign: Text,
    pub tip: Text,
    pub depth: i32,
    pub fold: Fold,
    pub pinned: bool,
}

#[repr(C)]
pub struct Find {
    pub hint: Text,
    pub text: Text,
}

/// `lines` is the number of a list, see `line()`.
#[repr(C)]
pub struct Sheet {
    pub stand: Stand,
    pub beside: bool,
    pub id: Text,
    pub title: Text,
    pub width: f32,
    pub height: f32,
    pub info: Text,
    pub side: List<Side>,
    pub side_width: f32,
    pub side_tree: bool,
    pub tabs: bool,
    pub side_find: *const Find,
    pub side_buttons: List<Btn>,
    pub heading: Text,
    pub rows: List<Row>,
    pub below: List<Row>,
    pub form: Form,
    pub halves: bool,
    pub find: *const Find,
    pub columns: List<Column>,
    pub lines: u64,
    pub line_height: f32,
    pub zebra: bool,
    pub table: bool,
    pub log: bool,
    pub heads: bool,
    pub empty: Text,
    pub resets: bool,
    pub text: Text,
    pub mono: bool,
    pub icon: Text,
    pub picture: Text,
    pub status: Text,
    pub bad: bool,
    pub busy: bool,
    pub left: List<Btn>,
    pub right: List<Btn>,
    pub scroll_tick: i32,
    pub scroll_line: i32,
    pub focus_tick: i32,
    pub focus: Text,
}

#[repr(C)]
pub struct Tool {
    pub id: Text,
    pub label: Text,
    pub icon: Text,
    pub tip: Text,
    pub shown: bool,
    pub on: bool,
    pub enabled: bool,
    pub switches: bool,
    pub opens: bool,
    pub kind: ToolKind,
    pub place: Text,
}

#[repr(C)]
pub struct Bars {
    pub blend: bool,
    pub menu_bar: bool,
    pub menu_titles: List<Text>,
    pub tools: bool,
    pub tools_at: ToolsAt,
    pub tools_start: List<Tool>,
    pub tools_center: List<Tool>,
    pub tools_end: List<Tool>,
    pub tools_under: bool,
    pub tools_pictures: bool,
    pub tools_more: bool,
    pub narrowed: Text,
}

#[repr(C)]
pub struct Place {
    pub title: Text,
    pub detail: Text,
    pub icon: Text,
    pub header: bool,
    pub colour: *const Colour,
    pub tint: *const Colour,
    pub on: bool,
    pub connected: bool,
    pub connecting: bool,
}

#[repr(C)]
pub struct Job {
    pub title: Text,
    pub route: Text,
    pub icon: Text,
    pub status: Text,
    pub fraction: f32,
    pub busy: bool,
    pub bar: bool,
    pub bad: bool,
    pub buttons: List<Btn>,
}

#[repr(C)]
pub struct Panel {
    pub title: Text,
}

#[repr(C)]
pub struct Then {
    pub label: Text,
    pub choices: List<Text>,
    pub chosen: usize,
    pub tip: Text,
}

#[repr(C)]
pub struct Bottom {
    pub panels: List<Panel>,
    pub panel: usize,
    pub panel_buttons: List<Btn>,
    pub then: *const Then,
    pub jobs: List<Job>,
    pub log: u64,
    pub panel_empty: Text,
}

#[repr(C)]
pub struct Summary {
    pub shown: bool,
    pub summary: Text,
    pub keeping: Text,
    pub keeping_bad: bool,
}

#[repr(C)]
pub struct Layout {
    pub sidebar: bool,
    pub sidebar_width: f32,
    pub panes: Panes,
    pub active: usize,
    pub share: f32,
    pub bottom: bool,
    pub bottom_height: f32,
}

#[repr(C)]
pub struct Theme {
    pub window: *const Colour,
    pub text: *const Colour,
    pub list: *const Colour,
    pub toolbar: *const Colour,
    pub sidebar: *const Colour,
    pub popover: *const Colour,
    pub accent: *const Colour,
    pub accent_text: *const Colour,
    pub on_accent: *const Colour,
    pub zebra: *const Colour,
    pub secondary: *const Colour,
    pub bar: *const Colour,
    pub line: *const Colour,
    pub other_selection: *const Colour,
    pub icon: *const Colour,
    pub tint: *const Colour,
    pub tab: *const Colour,
    pub panel: *const Colour,
    pub folder: *const Colour,
    pub font: f32,
    pub list_text: f32,
    pub mono: Text,
    pub wide_tabs: bool,
    pub tab_bar: bool,
    pub tab_tint: bool,
    pub desktop_icons: bool,
}

// ---- how the values become those -------------------------------------------------------------------------

/// The lists that were made for a call.
#[derive(Default)]
pub struct Hold(RefCell<Vec<Box<dyn Any>>>);

impl Hold {
    fn list<T: 'static>(&self, all: Vec<T>) -> List<T> {
        let l = List::new(&all);
        // The items stay where they are when the vector moves.
        self.0.borrow_mut().push(Box::new(all));
        l
    }
    fn one<T: 'static>(&self, v: T) -> *const T {
        self.list(vec![v]).at
    }
}

/// A value as C has it.
pub trait Give {
    type C;
    fn give(&self, h: &Hold) -> Self::C;
}

macro_rules! itself {
    ($($kind:ty),*) => {$(
        impl Give for $kind {
            type C = $kind;
            fn give(&self, _: &Hold) -> $kind {
                *self
            }
        }
    )*};
}
itself!(bool, i32, usize, f32, BtnKind, Colour, Fold, Form, Mark, PaneState, Panes, RowKind, Sort, Stand, ToolKind, ToolsAt, ViewMode);

impl Give for (u32, u32, u32) {
    type C = Range;
    fn give(&self, _: &Hold) -> Range {
        Range { least: self.0, most: self.1, step: self.2 }
    }
}

impl Give for String {
    type C = Text;
    fn give(&self, _: &Hold) -> Text {
        Text::new(self.as_bytes())
    }
}

impl<T: Give<C: 'static>> Give for Vec<T> {
    type C = List<T::C>;
    fn give(&self, h: &Hold) -> List<T::C> {
        h.list(self.iter().map(|v| v.give(h)).collect())
    }
}

impl Give for Option<Colour> {
    type C = *const Colour;
    fn give(&self, _: &Hold) -> *const Colour {
        self.as_ref().map_or(std::ptr::null(), std::ptr::from_ref)
    }
}

impl Give for Option<draw::Find> {
    type C = *const Find;
    fn give(&self, h: &Hold) -> *const Find {
        self.as_ref().map_or(std::ptr::null(), |f| h.one(f.give(h)))
    }
}

impl Give for Option<draw::Then> {
    type C = *const Then;
    fn give(&self, h: &Hold) -> *const Then {
        self.as_ref().map_or(std::ptr::null(), |t| h.one(t.give(h)))
    }
}

impl Give for Option<Vec<draw::Side>> {
    type C = List<Side>;
    fn give(&self, h: &Hold) -> List<Side> {
        self.as_ref().map_or(List { at: std::ptr::null(), size: 0 }, |s| s.give(h))
    }
}

impl Give for Option<String> {
    type C = Text;
    fn give(&self, h: &Hold) -> Text {
        self.as_ref().map_or(Text::NONE, |t| t.give(h))
    }
}

impl Give for Option<PathBuf> {
    type C = Text;
    fn give(&self, _: &Hold) -> Text {
        self.as_ref().map_or(Text::NONE, |p| Text::new(p.as_os_str().as_encoded_bytes()))
    }
}

impl Give for Option<bool> {
    type C = Check;
    fn give(&self, _: &Hold) -> Check {
        match self {
            None => Check::None,
            Some(false) => Check::Off,
            Some(true) => Check::On,
        }
    }
}

impl Give for Option<f32> {
    type C = f32;
    fn give(&self, _: &Hold) -> f32 {
        self.unwrap_or(-1.0)
    }
}

impl Give for Rc<Rows<draw::Entry>> {
    type C = u64;
    fn give(&self, _: &Hold) -> u64 {
        lists::entries(self)
    }
}

impl Give for Rc<Rows<DrawnLine>> {
    type C = u64;
    fn give(&self, _: &Hold) -> u64 {
        lists::lines(self)
    }
}

impl Give for Option<Group> {
    type C = *const Group;
    fn give(&self, _: &Hold) -> *const Group {
        self.as_ref().map_or(std::ptr::null(), std::ptr::from_ref)
    }
}

macro_rules! same {
    ($($name:ident { $($field:ident),* $(,)? })*) => {$(
        impl Give for draw::$name {
            type C = $name;
            fn give(&self, h: &Hold) -> $name {
                $name { $($field: self.$field.give(h)),* }
            }
        }
    )*};
}

same! {
    Btn { id, label, icon, enabled, kind, tip, on, opens, usual }
    Tab { title, icon, tip, pinned, colour, on }
    Crumb { text, tip, last }
    Column { id, title, width, right, mono, tags, sort, icon }
    Entry { name, icon, cells, tags, sign, sign_colour, tip, header, open, selected, current, dim }
    Pane {
        tabs, crumbs, columns, rows, active, mode, row_height, icon_size, zebra, status_bar, state, message, empty, path,
        filtering, filter, before, after,
    }
    Spot { status, scroll_tick, scroll_row, top_tick }
    Cell { label, on, part, tip }
    Row { id, kind, title, help, value, hint, detail, icon, choices, choice, on, enabled, changed, bad, unit, colour, cells, buttons, part, among, range, mono, colours, wide, lines, tools }
    Line { cells, detail, icon, colour, mark, check, tip, selected, current, header }
    Side { title, detail, icon, header, colour, on, sign, tip, depth, fold, pinned }
    Find { hint, text }
    Sheet {
        stand, beside, log, tabs, id, title, width, height, info, side, side_width, side_tree, side_find, side_buttons, heading, rows, below, form, halves, find, columns, lines, line_height, zebra,
        table, heads, empty, resets, text, mono, icon, picture, status, bad, busy, left, right, scroll_tick, scroll_line, focus_tick, focus,
    }
    Tool { id, label, icon, tip, shown, on, enabled, switches, opens, kind, place }
    Bars { blend, menu_bar, menu_titles, tools, tools_at, tools_start, tools_center, tools_end, tools_under, tools_pictures, tools_more, narrowed }
    Place { title, detail, icon, header, colour, tint, on, connected, connecting }
    Job { title, route, icon, status, fraction, busy, bar, bad, buttons }
    Panel { title }
    Then { label, choices, chosen, tip }
    Bottom { panels, panel, panel_buttons, then, jobs, log, panel_empty }
    Summary { shown, summary, keeping, keeping_bad }
    Layout { sidebar, sidebar_width, panes, active, share, bottom, bottom_height }
    Theme {
        window, text, list, toolbar, sidebar, popover, accent, accent_text, on_accent, zebra, secondary, bar, line,
        other_selection, icon, tint, tab, panel, folder, font, list_text, mono, wide_tabs, tab_bar, tab_tint, desktop_icons,
    }
}

// ---- what C++ does -----------------------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Metrics {
    pub character: f32,
    pub line: f32,
    pub letter: f32,
    pub unit: f32,
    pub bar: f32,
    pub head: f32,
    pub cell: f32,
    pub name: f32,
    pub dot: f32,
    pub tile: f32,
    pub title: f32,
}

#[repr(C)]
pub enum ListText {
    Cell,
    Mono,
    Title,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// `items` is for `menu_items`. 
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MenuRequest {
    pub items: u64,
    pub at: At,
    pub above: f32,
    pub width: f32,
}

/// An action by its name, as `user_run` takes it.
#[repr(C)]
pub struct Action {
    pub id: Text,
    pub label: Text,
    pub enabled: bool,
    pub on: Check,
}

#[repr(C)]
pub struct Pair {
    pub name: Text,
    pub value: Text,
}

/// Where a text is given to: `take(to, text)`, once for each.
pub type Take = extern "C" fn(to: *mut c_void, text: Text);

/// `shellship_ui::screen::Screen` and `shellship_ui::system::System`, and the loop. What has a `req` answers with
/// `answered(req, …)`, and may do so later.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Host {
    /// From any thread: call `poll_tasks` soon.
    pub wake: extern "C" fn(),
    /// Call `timer_fired` with this in so many milliseconds.
    pub timer: extern "C" fn(id: u64, ms: u32),
    /// Call `render` once the event is over.
    pub redraw: extern "C" fn(),
    pub rows_changed: extern "C" fn(list: u64, how: RowsChange, at: usize, removed: usize, added: usize),

    pub layout: extern "C" fn(l: *const Layout),
    pub pane: extern "C" fn(n: usize, p: *const Pane, s: *const Spot),
    pub tools: extern "C" fn(b: *const Bars),
    pub actions: extern "C" fn(all: List<Action>),
    pub places: extern "C" fn(all: List<Place>),
    pub bottom: extern "C" fn(b: *const Bottom),
    pub summary: extern "C" fn(s: *const Summary),
    pub sheets: extern "C" fn(all: List<Sheet>),
    pub theme: extern "C" fn(t: *const Theme),
    pub caption: extern "C" fn(text: Text),
    pub toast: extern "C" fn(text: Text),
    pub focus: extern "C" fn(),
    pub menu: extern "C" fn(m: MenuRequest),
    pub close_menus: extern "C" fn(),
    pub open_menu_bar: extern "C" fn(),
    /// The text that says what has ended.
    pub attention: extern "C" fn(text: Text),
    pub quit: extern "C" fn(),
    pub metrics: extern "C" fn() -> Metrics,
    pub text_width: extern "C" fn(text: Text, of: ListText) -> f32,
    /// The size of the window.
    pub room: extern "C" fn() -> At,
    /// The size that a sheet can have.
    pub sheet_room: extern "C" fn() -> At,
    /// Where the two panes are in it.
    pub area: extern "C" fn() -> Area,
    pub is_maximized: extern "C" fn() -> bool,
    pub can_draw: extern "C" fn(file: Text) -> bool,

    /// The size of the text and of the small one.
    pub text_sizes: extern "C" fn() -> At,
    pub mono: extern "C" fn(to: *mut c_void, take: Take),
    pub devices: extern "C" fn(to: *mut c_void, take: extern "C" fn(to: *mut c_void, device: Pair)),
    /// The name of the icon, and the kind in words. `local`: where the file is on this computer, or null.
    pub file_kind: extern "C" fn(name: Text, local: Text, to: *mut c_void, take: extern "C" fn(to: *mut c_void, kind: Pair)),
    /// These two give a problem, if there is one. From any thread.
    pub open: extern "C" fn(file: Text, to: *mut c_void, problem: Take),
    pub trash: extern "C" fn(file: Text, to: *mut c_void, problem: Take),
    pub keeps_secrets: extern "C" fn() -> bool,
    /// From any thread. The answer is the secret, or null.
    pub find_secret: extern "C" fn(req: u64, owner: List<Pair>),
    /// From any thread. The answer is a problem, or null. Without a secret it is removed.
    pub keep_secret: extern "C" fn(req: u64, label: Text, owner: List<Pair>, secret: Text),
    pub copy_text: extern "C" fn(text: Text),
    pub offer: extern "C" fn(forms: List<Pair>, files: List<Text>, text: Text, cut: bool) -> bool,
    pub clipboard: extern "C" fn(form: Text, to: *mut c_void, take: Take),
    pub clear_clipboard: extern "C" fn(),
    /// Returns when they were dropped, or not.
    pub drag_files: extern "C" fn(files: List<Text>),
    /// The answer is a file, or null.
    pub choose: extern "C" fn(req: u64, title: Text, folder: bool, from: Text),
    pub save: extern "C" fn(req: u64, title: Text, name: Text),
}
