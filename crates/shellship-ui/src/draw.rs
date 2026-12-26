//! What a window shows, as values. This crate makes them and a version of the program draws them. All can read them and
//! nothing outside can make one: every struct is `non_exhaustive` and has no public constructor, so that a version cannot
//! show an entry of its own. The enums are complete: a new kind is an error in each version that does not draw it.

use std::path::PathBuf;
use std::rc::Rc;

pub use crate::rows::{Changed, Rows};

/// Red, green, blue, and how much it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
#[non_exhaustive]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Colour {
    /// "#rrggbb", or "rgb(r g b / a%)", as the theme gives colours that let through.
    pub(crate) fn parse(s: &str) -> Option<Colour> {
        if let Some(c) = shellship_model::theme::Rgb::parse(s) {
            let v = |v: f32| (v * 255.0).round() as u8;
            return Some(Colour { r: v(c.0), g: v(c.1), b: v(c.2), a: 255 });
        }
        let (rgb, alpha) = s.strip_prefix("rgb(")?.strip_suffix(')')?.split_once('/')?;
        let mut c = rgb.split_whitespace().map(|v| v.parse::<u8>());
        let alpha: f32 = alpha.trim().strip_suffix('%')?.parse().ok()?;
        Some(Colour { r: c.next()?.ok()?, g: c.next()?.ok()?, b: c.next()?.ok()?, a: (alpha * 2.55).round() as u8 })
    }
}

/// Every struct here: all fields can be read, and only this crate can make one.
macro_rules! drawn {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $kind:ty),* $(,)? })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        #[non_exhaustive]
        pub struct $name { $($(#[$field_doc])* pub $field: $kind),* }
    )*};
}

// ---- buttons ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Tone {
    Neutral,
    Good,
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum BtnKind {
    Plain,
    /// Return presses it.
    Primary,
    /// The same, and something is lost.
    Danger,
}

drawn! {
    Btn {
        id: String, label: String, icon: String, enabled: bool, kind: BtnKind, tip: String, on: bool,
        /// A menu opens under it.
        opens: bool,
        /// Return presses it whatever its kind is.
        usual: bool,
    }
    /// A word about a row, on a ground of its own.
    Badge { label: String, tone: Tone, tip: String }
}

// ---- panes -----------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Sort {
    None,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum ViewMode {
    List,
    Icons,
    Columns,
}

impl ViewMode {
    pub(crate) fn of(mode: &str) -> ViewMode {
        match mode {
            "icons" => ViewMode::Icons,
            "columns" => ViewMode::Columns,
            _ => ViewMode::List,
        }
    }
}

/// Of a transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Waiting,
    Running,
    Paused,
    Done,
    Failed,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum PaneState {
    List,
    Loading,
    /// `Pane::message` says why there is no list.
    Message,
}

drawn! {
    /// `off`: its server is not connected.
    Tab { title: String, icon: String, tip: String, pinned: bool, colour: Option<Colour>, on: bool, off: bool }
    Crumb { text: String, tip: String, last: bool }
    /// `width` 0: what the others leave.
    Column { id: String, title: String, width: f32, right: bool, mono: bool, tags: bool, sort: Sort,
        /// The picture of a line stands here and not in the first column.
        icon: bool,
    }
    /// A file or a folder. A cell for each column.
    Entry {
        name: String, icon: String, cells: Vec<String>, tags: Vec<Colour>, sign: String, sign_colour: Option<Colour>, tip: String,
        header: bool, open: bool, selected: bool, current: bool, dim: bool,
    }
    Pane {
        tabs: Vec<Tab>, crumbs: Vec<Crumb>, columns: Vec<Column>, rows: Rc<Rows<Entry>>,
        active: bool,
        mode: ViewMode,
        row_height: f32, icon_size: f32, zebra: bool, status_bar: bool, name_width: f32,
        state: PaneState, message: String,
        /// For a page with the message: its picture, and all that can be done about it.
        message_icon: String, ways: Vec<Btn>,
        /// Said in the middle of a list without files.
        empty: String,
        editing: bool, path: String,
        filtering: bool, filter: String,
        /// In the view of columns: the enclosing folders, the nearest one last, and the folder that is selected.
        before: Vec<Vec<Entry>>, after: Vec<Entry>,
        /// Files are over it that it takes.
        drop: bool,
    }
    /// What changes in a pane with each key.
    Spot {
        status: String,
        /// Changes when `scroll_row` has to come into view.
        scroll_tick: i32, scroll_row: i32,
        /// Changes when the list has to be at its top.
        top_tick: i32,
    }
}

// ---- windows ("sheets") inside the window -------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum RowKind {
    Heading,
    Line,
    Switch,
    /// `choices`, and nothing else.
    Choice,
    /// `choices`, or what is typed.
    Combo,
    Number,
    Text,
    Password,
    File,
    Colour,
    Icon,
    Keys,
    Example,
    /// A text that is hidden until it is asked for.
    Secret,
    Code,
    Tick,
    Value,
    Buttons,
    Item,
    /// Boxes to tick beside a title.
    Cells,
    /// Pictures to choose from.
    Signs,
    /// A small table: `lines`, with `choices` as its heads, and the buttons for the chosen one. What is done with a line is
    /// told with its number behind the id: "select", "open", "check".
    List,
    /// `tools` that wrap like words. With `hint`, said while it is empty, they are a part of the toolbar and take the ones that
    /// are dragged to them; without it they are all that there are.
    Chips,
    Note,
}

/// What a window inside the window is for, where a toolkit has a form for that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Stand {
    /// Something to look at or to set: it is only closed.
    Page,
    /// The same, with its buttons in the title bar.
    Reader,
    /// Drawn as a page, and gone after one answer: where to connect to, or an icon.
    Choice,
    /// Something is done with what is filled in.
    Task,
    /// The same, with settings only.
    Form,
    /// A few words, and answers.
    Question,
    /// A field, and what it finds.
    Palette,
    /// Something to choose, at the button that asks for it.
    Popover,
    /// The program about itself.
    About,
}

impl Stand {
    /// Where a window of this kind is. This is the only place that says it: a window can choose its kind, and nothing else.
    /// What is looked at, set or worked with has a window of its own, and the main one stays in use beside it. What has to
    /// be answered first, or is gone after one choice, is inside the window that asks.
    pub(crate) const fn is_beside(self) -> bool {
        match self {
            Stand::Page | Stand::Reader | Stand::Task => true,
            Stand::Choice | Stand::Form | Stand::Question | Stand::Palette | Stand::Popover | Stand::About => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Mark {
    Usual,
    Dim,
    Problem,
}

/// In a tree: what is below a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Fold {
    None,
    Closed,
    Open,
}

drawn! {
    Cell { label: String, on: bool, part: bool, tip: String, enabled: bool }
    /// The colours of a theme.
    Look {
        accent: Colour, window: Colour, toolbar: Colour, text: Colour, secondary: Colour, list: Colour, alternate: Colour,
        inactive_selection: Colour, bars: Colour, lines: Colour, folder: Colour,
    }
    /// A row of a form.
    Row {
        id: String, kind: RowKind, title: String, help: String, value: String, hint: String, detail: String, icon: String,
        choices: Vec<String>, choice: String, on: bool, enabled: bool, changed: bool, bad: bool, warns: bool,
        unit: String,
        /// The least and the most that a number can be, and the step.
        range: (u32, u32, u32),
        colour: Option<Colour>, cells: Vec<Cell>, buttons: Vec<Btn>, badges: Vec<Badge>,
        /// The colours that each choice stands for, for a small picture of the window; two are one beside the other.
        looks: Vec<Vec<Look>>,
        /// Of `Chips`.
        tools: Vec<Tool>,
        /// So many bytes of a name are selected at first (0: all of it).
        part: usize,
        /// It is moved among the rows with the same word.
        among: String,
        mono: bool,
        /// Of the choices, when they are colours. One that covers nothing: it has none.
        colours: Vec<Colour>,
        /// The control needs the whole width: it is below the title.
        wide: bool,
        lines: Vec<Line>,
        /// Of the sign in a field for a file.
        tip: String,
    }
    /// A line of a table or of the log.
    Line {
        cells: Vec<String>, detail: String, icon: String, colour: Option<Colour>,
        mark: Mark,
        /// None: it has no box.
        check: Option<bool>,
        tip: String, selected: bool, current: bool, header: bool,
    }
    Side {
        title: String, detail: String, icon: String, header: bool, colour: Option<Colour>, on: bool, sign: String, tip: String,
        depth: i32, fold: Fold, pinned: bool,
        /// The server is being connected; `sign` says that it is.
        connecting: bool,
    }
    /// A field for a search: what it says when it is empty, and its text.
    Find { hint: String, text: String }
    Sheet {
        stand: Stand,
        /// In a window of its own, and the main one stays in use beside it.
        beside: bool,
        /// The one of these that this sheet is inside; empty: the main window.
        over: String,
        id: String, title: String, width: f32, height: f32, info: String,
        side: Option<Vec<Side>>, side_width: f32, side_tree: bool,
        /// The list at the side is a row of tabs above the rest.
        tabs: bool,
        side_find: Option<Find>, side_buttons: Vec<Btn>,
        heading: String, rows: Vec<Row>,
        /// Under the lines of a table.
        below: Vec<Row>,
        form: Form, halves: bool,
        find: Option<Find>,
        columns: Vec<Column>, lines: Rc<Rows<Line>>, line_height: f32, zebra: bool, table: bool,
        /// The lines are one text that grows.
        log: bool,
        /// Columns with titles
        heads: bool,
        /// Said in place of the lines, or of a content that is not there yet; with `icon` its first line is a name.
        empty: String,
        /// Rows with a default to go back to
        resets: bool,
        text: Option<String>, mono: bool, icon: String,
        /// A file that is shown as a picture. [`Screen::can_draw`](crate::Screen::can_draw) has said yes to it.
        picture: Option<PathBuf>,
        status: String, bad: bool, busy: bool,
        left: Vec<Btn>, right: Vec<Btn>,
        scroll_tick: i32, scroll_line: i32,
        /// Changes when the field `focus` has to get the keyboard: a row, "find" or "side".
        focus_tick: i32, focus: String,
    }
}

// ---- the rest of the window -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum ToolKind {
    Button,
    Search,
    Separator,
    Space,
    /// Room that grows.
    Flexible,
}

/// How the rows of a form stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Form {
    /// A title at one side, what it is set to at the other.
    Rows,
    /// The titles in a column of their own, as wide as they need, and the fields beside it.
    Fields,
    /// The same, with a frame around what a heading names.
    Groups,
}

/// Where the toolbar is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum ToolsAt {
    Top,
    Bottom,
    Left,
    Right,
}

impl ToolsAt {
    pub(crate) fn of(s: &str) -> ToolsAt {
        match s {
            "bottom" => ToolsAt::Bottom,
            "left" => ToolsAt::Left,
            "right" => ToolsAt::Right,
            _ => ToolsAt::Top,
        }
    }
}

/// How the two panes stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Panes {
    Side,
    Stacked,
    One,
}

impl Panes {
    pub(crate) fn now() -> Panes {
        shellship_model::settings::peek(|s| match s.panes.as_str() {
            "stacked" => Panes::Stacked,
            "one" => Panes::One,
            _ => Panes::Side,
        })
    }
}

drawn! {
    Tool {
        id: String, label: String, icon: String, tip: String, shown: bool, on: bool, enabled: bool,
        /// It stays pressed while what it does is on.
        switches: bool,
        /// It opens a menu.
        opens: bool,
        kind: ToolKind, place: String,
    }
    /// The menu bar and the toolbar.
    Bars {
        /// The bar is where the title of the window would be.
        blend: bool,
        menu_bar: bool, menu_titles: Vec<String>,
        tools: bool, tools_at: ToolsAt,
        tools_start: Vec<Tool>, tools_center: Vec<Tool>, tools_end: Vec<Tool>,
        /// Texts are below the pictures, and pictures are shown at all.
        tools_under: bool, tools_pictures: bool,
        /// The button with every menu.
        tools_more: bool,
        /// The text of the search field: what the list in front is narrowed to.
        narrowed: String,
    }
    /// A line of the sidebar. `tint`: of its picture, `colour`: of the spot in its place, `aside`: at its end.
    Place {
        title: String, detail: String, aside: String, icon: String, header: bool, colour: Option<Colour>, tint: Option<Colour>,
        on: bool, server: bool, connected: bool, connecting: bool,
    }
    /// A transfer. `bar`: `fraction` of it is done; `busy`: nobody knows how much.
    /// `route`: where it goes, for a line of its own below the title.
    Job {
        title: String, route: String, icon: String, status: String, stage: Stage,
        fraction: f32, busy: bool, bar: bool, bad: bool, buttons: Vec<Btn>,
    }
    Panel { title: String, closes: bool }
    /// What happens when all transfers are done, as a choice.
    Then { label: String, choices: Vec<String>, chosen: usize, tip: String }
    /// The panel at the bottom.
    Bottom {
        panels: Vec<Panel>, panel: usize, panel_buttons: Vec<Btn>,
        /// Before the buttons. None: one of them opens a menu for it.
        then: Option<Then>,
        jobs: Vec<Job>, log: Rc<Rows<Line>>, panel_empty: String,
        /// How many transfers there are of each kind, and how they are done.
        about: String, foot: String,
        /// Changes when the end of the log has to come into view.
        log_tick: i32,
    }
    /// The line at the bottom of the window.
    Summary {
        summary: String, summary_part: Option<f32>, keeping: String, keeping_bad: bool,
        /// Its picture while nothing runs, how far the first transfer is, and what waits or went wrong.
        icon: String, status: String, queue: String,
        /// Something runs now. `pause`: there is something to pause or to resume.
        busy: bool, pause: Option<Btn>,
        /// Hidden by the user it still says what runs and what went wrong.
        shown: bool,
    }
    Layout {
        sidebar: bool, sidebar_width: f32,
        panes: Panes, active: usize,
        /// Of the first pane
        share: f32,
        bottom: bool, bottom_height: f32,
    }
    /// What is dragged, beside the pointer.
    Drag { drag_text: String, drag_x: f32, drag_y: f32 }
    /// The colours and sizes of everything.
    Theme {
        dark: bool,
        window: Option<Colour>, text: Option<Colour>, list: Option<Colour>, toolbar: Option<Colour>, sidebar: Option<Colour>,
        popover: Option<Colour>, card: Option<Colour>, accent: Option<Colour>, accent_text: Option<Colour>, on_accent: Option<Colour>,
        border: Option<Colour>, zebra: Option<Colour>, secondary: Option<Colour>, faint: Option<Colour>, bar: Option<Colour>,
        line: Option<Colour>, other_selection: Option<Colour>, icon: Option<Colour>, hover: Option<Colour>, tint: Option<Colour>,
        tint_strong: Option<Colour>, tab: Option<Colour>, panel: Option<Colour>, trough: Option<Colour>, folder: Option<Colour>,
        font: f32, small: f32,
        /// Of the text in the lists: so many times the font
        list_text: f32,
        mono: String,
        wide_tabs: bool, tab_bar: bool, tab_tint: bool,
        /// The pictures of the toolbar are the desktop's own.
        desktop_icons: bool,
    }
}

// ---- how one begins -------------------------------------------------------------------------------------

impl Btn {
    pub(crate) fn blank() -> Btn {
        Btn { id: String::new(), label: String::new(), icon: String::new(), enabled: true, kind: BtnKind::Plain, tip: String::new(), on: false, opens: false, usual: false }
    }
}

impl Column {
    pub(crate) fn blank() -> Column {
        Column { id: String::new(), title: String::new(), width: 0.0, right: false, mono: false, tags: false, sort: Sort::None, icon: false }
    }
}

impl Entry {
    pub(crate) fn blank() -> Entry {
        Entry {
            name: String::new(),
            icon: String::new(),
            cells: Vec::new(),
            tags: Vec::new(),
            sign: String::new(),
            sign_colour: None,
            tip: String::new(),
            header: false,
            open: false,
            selected: false,
            current: false,
            dim: false,
        }
    }
}

impl Line {
    pub(crate) fn blank() -> Line {
        Line { cells: Vec::new(), detail: String::new(), icon: String::new(), colour: None, mark: Mark::Usual, check: None, tip: String::new(), selected: false, current: false, header: false }
    }
}

impl Side {
    pub(crate) fn blank() -> Side {
        Side { title: String::new(), detail: String::new(), icon: String::new(), header: false, colour: None, on: false, sign: String::new(), tip: String::new(), depth: 0, fold: Fold::None, pinned: false, connecting: false }
    }
}

impl Tool {
    pub(crate) fn blank() -> Tool {
        Tool { id: String::new(), label: String::new(), icon: String::new(), tip: String::new(), shown: false, on: false, enabled: false, switches: false, opens: false, kind: ToolKind::Button, place: String::new() }
    }
}

impl Place {
    pub(crate) fn blank() -> Place {
        Place { title: String::new(), detail: String::new(), aside: String::new(), icon: String::new(), header: false, colour: None, tint: None, on: false, server: false, connected: false, connecting: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(Colour::parse("#102030"), Some(Colour { r: 16, g: 32, b: 48, a: 255 }));
        assert_eq!(Colour::parse("rgb(222 222 222 / 10%)"), Some(Colour { r: 222, g: 222, b: 222, a: 26 }));
        assert_eq!(Colour::parse(""), None);
    }
}
