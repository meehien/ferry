//! Windows inside the window. Each kind is a [`Sheet`]: it says what it shows as
//! plain values, and hears what the user does. Only the one on top is in use.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use shellship_model::options::{self, Shape};
use shellship_model::theme;

use crate::app::{SHEETS, app};
use crate::draw::{self, BtnKind, Colour, Column, Form, Stand};
use crate::for_gtk;
use crate::menu::Item;
use crate::rows::Rows;

pub use crate::draw::{Btn, Cell as Tick, Line, RowKind, Side};

/// One row of a form.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub kind: RowKind,
    pub title: String,
    pub help: String,
    pub value: String,
    pub hint: String,
    pub detail: String,
    pub icon: String,
    /// Value and label.
    pub choices: Vec<(String, String)>,
    pub on: bool,
    pub enabled: bool,
    pub changed: bool,
    pub bad: bool,
    pub unit: String,
    /// The least and the most that a number can be, and the step.
    pub range: (u32, u32, u32),
    pub cells: Vec<Tick>,
    pub buttons: Vec<Btn>,
    /// In a note: not wrong, but good to know.
    pub warns: bool,
    pub badges: Vec<draw::Badge>,
    pub tip: String,
    /// The colours that each choice stands for, twice where it is one of two.
    pub looks: Vec<Vec<draw::Look>>,
    /// Items of the toolbar, to be dragged to their places.
    pub tools: Vec<draw::Tool>,
    /// So many bytes of the value are selected at first (0: all).
    pub part: usize,
    /// The rows with the same word can be put into another order.
    pub among: String,
    /// Every letter is as wide as the others.
    pub mono: bool,
    /// Of a list.
    pub lines: Vec<Line>,
}

impl Row {
    #[must_use]
    pub fn new(kind: RowKind, id: &str, title: &str) -> Row {
        let none = String::new;
        Row {
            id: id.into(),
            kind,
            title: title.into(),
            help: none(),
            value: none(),
            hint: none(),
            detail: none(),
            icon: none(),
            choices: Vec::new(),
            on: false,
            enabled: true,
            changed: false,
            bad: false,
            unit: none(),
            range: (0, 0, 0),
            cells: Vec::new(),
            buttons: Vec::new(),
            warns: false,
            badges: Vec::new(),
            tip: String::new(),
            looks: Vec::new(),
            tools: Vec::new(),
            part: 0,
            among: none(),
            mono: false,
            lines: Vec::new(),
        }
    }
    #[must_use]
    pub fn heading(title: &str) -> Row {
        Row::new(RowKind::Heading, "", title)
    }
    #[must_use]
    pub fn value(mut self, value: impl Into<String>) -> Row {
        self.value = value.into();
        self
    }
    #[must_use]
    pub fn hint(mut self, hint: &str) -> Row {
        self.hint = hint.into();
        self
    }
    #[must_use]
    pub fn help(mut self, help: &str) -> Row {
        self.help = help.into();
        self
    }
    #[must_use]
    pub fn on(mut self, on: bool) -> Row {
        self.on = on;
        self
    }
    #[must_use]
    pub fn choices(mut self, choices: Vec<(String, String)>) -> Row {
        self.choices = choices;
        self
    }
    #[must_use]
    pub fn among(mut self, rows: impl Into<String>) -> Row {
        self.among = rows.into();
        self
    }
    #[must_use]
    pub fn buttons(mut self, buttons: Vec<Btn>) -> Row {
        self.buttons = buttons;
        self
    }

    /// An option of the model.
    #[must_use]
    pub fn option(r: &options::Row) -> Row {
        let kind = match r.kind {
            Shape::Switch => RowKind::Switch,
            Shape::Choice(_) => RowKind::Choice,
            Shape::Number { .. } => RowKind::Number,
            Shape::Text { .. } => RowKind::Text,
            Shape::File { .. } => RowKind::File,
            Shape::Colour => RowKind::Colour,
            Shape::Icon { .. } => RowKind::Icon,
            Shape::Keys => RowKind::Keys,
            Shape::Example => RowKind::Example,
        };
        let mut row = Row { help: r.help.clone(), value: r.value.clone(), changed: r.changed, enabled: r.enabled, ..Row::new(kind, &r.id, &r.title) };
        match &r.kind {
            Shape::Switch => row.on = r.value == "true",
            Shape::Choice(all) => row.choices = all.clone(),
            Shape::Number { unit, zero, min, max, step } => {
                row.range = (*min, *max, *step);
                row.unit = unit.clone();
                if r.value == "0" && !zero.is_empty() {
                    (row.value, row.hint, row.unit) = (String::new(), zero.clone(), String::new());
                }
            }
            Shape::Text { hint, empty } => {
                row.hint = hint.clone();
                if r.value == *empty {
                    row.value.clear();
                }
            }
            Shape::File { hint, folder, keys } => {
                row.hint = hint.clone();
                row.tip = if *keys { "Choose…" } else if *folder { "Choose Folder…" } else { "Choose File…" }.into();
            }
            Shape::Colour => {
                row.hint = "#rrggbb".into();
                // Qt has them as a list.
                if crate::qt() {
                    let own = r.id.strip_prefix("colour:");
                    row.choices = theme::choices(own.unwrap_or("accent"));
                    // Those of a theme always have a colour.
                    if own.is_none() {
                        row.choices.insert(0, (String::new(), "The desktop’s".into()));
                    }
                }
            }
            Shape::Icon { usual } => {
                let own = shellship_model::signs::label(&r.value);
                row.hint = own.unwrap_or("Default").into();
                row.icon = own.map_or(usual.clone(), |_| r.value.clone());
            }
            Shape::Keys | Shape::Example => {}
        }
        row
    }

    /// Those of a page, with the headings of their sections.
    #[must_use]
    pub fn options(all: &[options::Row]) -> Vec<Row> {
        let mut out = Vec::new();
        let mut section = "";
        for r in all {
            if r.section != section {
                section = &r.section;
                if !section.is_empty() {
                    out.push(Row::heading(section));
                }
            }
            out.push(Row::option(r));
        }
        out
    }
}

/// What "less" and "more" make of a number.
#[must_use]
pub fn step(r: &options::Row, up: bool) -> Option<String> {
    let Shape::Number { min, max, step, .. } = r.kind else { return None };
    let now: i64 = r.value.parse().ok()?;
    let step = i64::from(step);
    // To the next multiple.
    let to = if up { (now / step + 1) * step } else { (now - 1).div_euclid(step) * step };
    Some(to.clamp(min.into(), max.into()).to_string())
}

#[must_use]
pub fn btn(id: &str, label: &str) -> Btn {
    Btn { id: id.into(), label: label.into(), ..Btn::blank() }
}
#[must_use]
pub fn sign(id: &str, icon: &str, tip: &str) -> Btn {
    Btn { id: id.into(), icon: icon.into(), tip: tip.into(), ..Btn::blank() }
}

impl Btn {
    #[must_use]
    pub(crate) fn when(mut self, enabled: bool) -> Btn {
        self.enabled = enabled;
        self
    }
    #[must_use]
    pub(crate) fn icon(mut self, icon: &str) -> Btn {
        self.icon = icon.into();
        self
    }
    /// Qt's buttons have pictures beside their words, by the names that all desktops know.
    #[must_use]
    pub(crate) fn pictured(self, icon: &str) -> Btn {
        if crate::qt() { self.icon(icon) } else { self }
    }
    /// The same for one that is only a picture elsewhere: Qt's says what the others have as a tip.
    #[must_use]
    pub(crate) fn worded(mut self, icon: &str) -> Btn {
        if crate::qt() {
            self.label = std::mem::take(&mut self.tip);
        }
        self.pictured(icon)
    }
    /// A menu opens under it.
    #[must_use]
    pub(crate) fn opens(mut self) -> Btn {
        self.opens = true;
        self
    }
    #[must_use]
    pub(crate) fn usual(mut self) -> Btn {
        self.usual = true;
        self
    }
    #[must_use]
    pub(crate) fn primary(mut self) -> Btn {
        self.kind = BtnKind::Primary;
        self
    }
    #[must_use]
    pub(crate) fn danger(mut self) -> Btn {
        self.kind = BtnKind::Danger;
        self
    }
}

/// A column of a table: its part of the width; 0: what its texts need, where the toolkit can tell.
#[derive(Clone, Debug, Default)]
pub struct Col {
    pub title: String,
    pub part: f32,
    pub right: bool,
    pub mono: bool,
    /// The picture of a line stands here and not in the first column.
    pub icon: bool,
}

#[must_use]
pub fn col(title: &str, part: f32) -> Col {
    Col { title: title.into(), part, ..Col::default() }
}

/// A field for a search: what it says when it is empty, and its text.
pub type Find = Option<(String, String)>;

#[derive(Default)]
pub struct View {
    pub title: String,
    /// Behind the sign beside the title; only for what nobody can guess.
    pub info: String,
    pub heading: String,
    pub side: Option<Vec<Side>>,
    /// In characters.
    pub side_width: f32,
    /// Low rows, with others below them.
    pub side_tree: bool,
    /// They are a row of tabs above the rest.
    pub tabs: bool,
    pub side_find: Find,
    pub side_buttons: Vec<Btn>,
    pub rows: Vec<Row>,
    /// Under a table.
    pub below: Vec<Row>,
    /// None: as rows.
    pub form: Option<Form>,
    pub halves: bool,
    /// The rows have a default to go back to.
    pub resets: bool,
    pub find: Find,
    pub columns: Vec<Col>,
    pub count: usize,
    /// Said in place of the lines when there are none, or of all else; with `icon` its first line is a name.
    pub empty: String,
    /// The lines are one text that grows.
    pub log: bool,
    /// Every other line has another colour.
    pub zebra: bool,
    /// The lines have details below them.
    pub tall: bool,
    pub text: Option<String>,
    pub mono: bool,
    pub icon: String,
    pub picture: Option<PathBuf>,
    pub status: String,
    pub bad: bool,
    pub busy: bool,
    pub left: Vec<Btn>,
    pub right: Vec<Btn>,
}

/// Where a menu opens: the place, and the other edge if there is no room.
pub type At = (f32, f32);

pub trait Sheet {
    /// Its size, see shellship-model's layout.rs.
    fn size(&self) -> &'static str;
    fn view(&self) -> View;
    /// What it is for, where its size does not say it.
    fn stand(&self) -> Option<Stand> {
        None
    }
    fn line(&self, _n: usize) -> Line {
        Line::blank()
    }
    /// It says something that goes by itself: in Qt, whose questions are windows, it does not hold up the others.
    fn passes(&self) -> bool {
        false
    }
    /// There can be more than one of it at a time. Else a new one comes in the place of the one before.
    fn several(&self) -> bool {
        false
    }
    /// More than one line can be selected.
    fn many(&self) -> bool {
        false
    }

    /// The value of a row was changed: chosen, switched, or typed and left.
    fn set(self: Rc<Self>, _id: &str, _value: &str) {}
    /// It is being typed.
    fn typed(self: Rc<Self>, _id: &str, _value: &str) {}
    fn reset(self: Rc<Self>, id: &str) {
        self.set(id, "");
    }
    /// A button of a row.
    fn press(self: Rc<Self>, _id: &str, _button: &str, _at: At) {}
    /// A row was dropped on another one, or behind it.
    fn moved(self: Rc<Self>, _row: &str, _to: &str, _behind: bool) {}
    fn side(self: Rc<Self>, _n: usize) {}
    fn side_open(self: Rc<Self>, _n: usize) {}
    fn side_menu(self: Rc<Self>, _n: usize) -> Vec<Item> {
        Vec::new()
    }
    fn side_find(self: Rc<Self>, _text: &str) {}
    fn find(self: Rc<Self>, _text: &str) {}
    /// These lines are selected now.
    fn selected(self: Rc<Self>, _lines: &[usize]) {}
    fn open(self: Rc<Self>, _n: usize) {}
    fn check(self: Rc<Self>, _lines: &[usize]) {}
    fn menu(self: Rc<Self>, _lines: &[usize]) -> Vec<Item> {
        Vec::new()
    }
    fn button(self: Rc<Self>, _id: &str, _at: At) {}
    /// Keys that nothing else has taken.
    fn key(self: Rc<Self>, _keys: &str) -> bool {
        false
    }
    /// The user wants to close it. False: not now (it asks first).
    fn may_close(self: Rc<Self>) -> bool {
        true
    }
    fn closed(&self) {}
}

/// One that is open, with what the interface adds to it.
pub struct Open {
    pub id: u64,
    pub sheet: Rc<dyn Sheet>,
    /// It is a window of its own, or inside of one, or (None) inside the main window.
    own: bool,
    over: Option<u64>,
    selected: Rc<RefCell<BTreeSet<usize>>>,
    current: Rc<Cell<usize>>,
    anchor: Cell<usize>,
    lines: Rc<Rows<Line>>,
    count: Cell<usize>,
    last: RefCell<Option<Rc<draw::Sheet>>>,
    /// The choices of the rows, as they are on the screen.
    choices: RefCell<HashMap<String, Vec<(String, String)>>>,
    /// A shortcut is being recorded for this row.
    pub recording: RefCell<Option<String>>,
    focus: RefCell<(i32, String)>,
    scroll: Cell<i32>,
}

impl Open {
    fn new(id: u64, sheet: Rc<dyn Sheet>, over: Option<u64>) -> Rc<Open> {
        let own = (stand(&*sheet, "").is_beside() || sheet.passes() && crate::qt()) && app().screen().has_windows();
        let (selected, current) = (Rc::new(RefCell::new(BTreeSet::new())), Rc::new(Cell::new(0)));
        let (s, sel, cur) = (Rc::downgrade(&sheet), selected.clone(), current.clone());
        let lines = Rows::new(move |n| {
            let line = s.upgrade()?.line(n);
            let selected = sel.borrow();
            Some(Line { selected: selected.contains(&n), current: cur.get() == n && selected.len() > 1, ..line })
        });
        Rc::new(Open { id, sheet, own, over: over.filter(|_| !own), selected, current, anchor: Cell::new(0), lines, count: Cell::new(0), last: RefCell::default(), choices: RefCell::default(), recording: RefCell::default(), focus: RefCell::default(), scroll: Cell::default() })
    }

    /// A window of its own.
    pub fn is_own(&self) -> bool {
        self.own
    }

    pub fn chosen(&self) -> Vec<usize> {
        self.selected.borrow().iter().copied().filter(|n| *n < self.count.get()).collect()
    }

    /// Give the keyboard to a row, to "find" or to "side".
    pub fn focus(&self, id: &str) {
        let tick = self.focus.borrow().0 + 1;
        *self.focus.borrow_mut() = (tick, id.into());
        app().change(SHEETS);
    }

    pub fn select(&self, lines: impl IntoIterator<Item = usize>) {
        *self.selected.borrow_mut() = lines.into_iter().collect();
        if let Some(first) = self.selected.borrow().first() {
            self.current.set(*first);
            self.anchor.set(*first);
            self.scroll.set(self.scroll.get() + 1);
        }
        // It may not have been drawn yet.
        self.count.set(self.sheet.view().count);
        self.told();
    }

    fn told(&self) {
        self.sheet.clone().selected(&self.chosen());
        app().change(SHEETS);
    }

    /// A line was pressed.
    pub fn pressed(&self, n: usize, ctrl: bool, shift: bool) {
        if self.sheet.line(n).header {
            return;
        }
        let many = self.sheet.many();
        {
            let mut s = self.selected.borrow_mut();
            if many && shift {
                let a = self.anchor.get();
                *s = (a.min(n)..=a.max(n)).collect();
            } else if many && ctrl {
                if !s.remove(&n) {
                    s.insert(n);
                }
                self.anchor.set(n);
            } else {
                *s = BTreeSet::from([n]);
                self.anchor.set(n);
            }
        }
        self.current.set(n);
        self.told();
    }

    /// With the arrow keys.
    pub fn step(&self, by: isize, shift: bool) {
        let count = self.count.get();
        if count == 0 {
            return;
        }
        let some = !self.selected.borrow().is_empty();
        let mut to = if some { self.current.get().saturating_add_signed(by).min(count - 1) } else { 0 };
        while self.sheet.line(to).header {
            let next = to.saturating_add_signed(by.signum());
            if next == to || next >= count {
                return;
            }
            to = next;
        }
        self.pressed(to, false, shift);
        self.scroll.set(self.scroll.get() + 1);
        app().change(SHEETS);
    }

    /// The menu of a line that is pressed with the right button (None: below them).
    pub fn menu(&self, n: Option<usize>) -> Vec<Item> {
        if let Some(n) = n
            && !self.selected.borrow().contains(&n)
        {
            self.pressed(n, false, false);
        }
        self.sheet.clone().menu(&self.chosen())
    }

    pub fn has_table(&self) -> bool {
        self.of_last(|s| s.table) == Some(true)
    }

    /// A search field above the lines: the arrow keys are for the lines.
    pub fn has_find(&self) -> bool {
        self.of_last(|s| s.find.is_some()) == Some(true)
    }

    pub fn is_title(&self, n: usize) -> bool {
        self.sheet.line(n).header
    }

    pub fn select_all(&self) {
        if self.sheet.many() {
            *self.selected.borrow_mut() = (0..self.count.get()).filter(|n| !self.is_title(*n)).collect();
            self.told();
        }
    }

    /// The labels of a row's choices, with the present one.
    pub fn choices_of(&self, row: &str) -> (Vec<(String, String)>, String) {
        let now = self.of_last(|s| s.rows.iter().find(|r| r.id == row).map(|r| if r.kind == RowKind::Choice { r.choice.clone() } else { r.value.clone() }));
        let all = self.choices.borrow().get(row).cloned().unwrap_or_default();
        (all, now.flatten().unwrap_or_default())
    }

    /// The button that Enter presses.
    pub fn default_button(&self) -> Option<String> {
        let strong = |b: &Btn| matches!(b.kind, BtnKind::Primary | BtnKind::Danger);
        self.of_last(|s| s.right.iter().find(|b| b.usual).or_else(|| s.right.iter().find(|b| strong(b))).filter(|b| b.enabled).map(|b| b.id.clone())).flatten()
    }

    /// As it has to be drawn.
    fn show(&self, room: (f32, f32)) -> Rc<draw::Sheet> {
        let room = if self.own { (f32::from(u16::MAX), f32::from(u16::MAX)) } else { room };
        let v = self.sheet.view();
        let m = app().screen().metrics();
        let size = shellship_model::layout::window(self.sheet.size(), m.character as i32, m.line as i32, (room.0 as i32, room.1 as i32));
        let width = (size.0 as f32).min(room.0 - 4.0 * m.unit);
        let side_width = if v.side.is_some() { (v.side_width * m.character).min(width * 0.4) } else { 0.0 };
        let inner = width - side_width - 6.0 * m.unit;
        let recording = self.recording.borrow().clone();
        self.choices.replace(v.rows.iter().filter(|r| !r.choices.is_empty()).map(|r| (r.id.clone(), r.choices.clone())).collect());

        let table = !v.columns.is_empty();
        let (all, there) = (v.columns.iter().map(|c| c.part).sum::<f32>().max(0.001), inner - 2.0 - m.bar);
        self.selected.borrow_mut().retain(|n| *n < v.count);
        if table || v.log {
            self.lines.refresh(v.count);
        }
        self.count.set(v.count);
        let find = |f: Find| f.map(|(hint, text)| draw::Find { hint, text });
        let focus = self.focus.borrow();
        let s = Rc::new(draw::Sheet {
            beside: self.own,
            over: self.over.map(|o| o.to_string()).unwrap_or_default(),
            log: v.log,
            tabs: v.tabs,
            id: self.id.to_string(),
            stand: stand(&*self.sheet, &v.icon),
            title: v.title,
            width,
            height: size.1 as f32,
            info: v.info,
            side: v.side,
            side_width,
            side_tree: v.side_tree,
            side_find: find(v.side_find),
            side_buttons: v.side_buttons,
            heading: v.heading,
            rows: v.rows.into_iter().map(|r| row(r, recording.as_deref())).collect(),
            below: v.below.into_iter().map(|r| row(r, None)).collect(),
            form: v.form.unwrap_or(Form::Rows),
            halves: v.halves,
            find: find(v.find),
            heads: v.columns.iter().any(|c| !c.title.is_empty()),
            columns: v.columns.into_iter().map(|c| Column { title: c.title, width: (there * c.part / all).floor(), right: c.right, mono: c.mono, icon: c.icon, ..Column::blank() }).collect(),
            empty: if v.count == 0 { v.empty } else { String::new() },
            lines: self.lines.clone(),
            line_height: if v.tall { 40.0 } else { 26.0 },
            zebra: v.zebra,
            table,
            resets: v.resets,
            text: v.text,
            mono: v.mono,
            icon: v.icon,
            picture: v.picture,
            status: v.status,
            bad: v.bad,
            busy: v.busy,
            left: v.left,
            right: v.right,
            scroll_tick: self.scroll.get(),
            scroll_line: self.current.get() as i32,
            focus_tick: focus.0,
            focus: focus.1.clone(),
        });
        self.last.replace(Some(s.clone()));
        s
    }

    /// Something of what is on the screen.
    fn of_last<T>(&self, f: impl FnOnce(&draw::Sheet) -> T) -> Option<T> {
        self.last.borrow().as_deref().map(f)
    }
}

/// The kind of a window. `icon`: of the question that is about the program.
fn stand(sheet: &dyn Sheet, icon: &str) -> Stand {
    if let Some(own) = sheet.stand() {
        return own;
    }
    match sheet.size() {
        "quick-open" => Stand::Palette,
        // GTK opens it at its button.
        "icons" => for_gtk(Stand::Popover, Stand::Choice),
        "answer" if icon == "shellship" => Stand::About,
        "answer" => Stand::Question,
        "form" => Stand::Form,
        // GTK: its groups are as wide as those of the settings.
        "command" => for_gtk(Stand::Form, Stand::Task),
        "tool-form" | "tool-list" | "sync" | "saved" => Stand::Task,
        "preview" | "errors" | "checksums" | "checksums-two" | "info" | "shortcuts" | "server" => Stand::Reader,
        _ => Stand::Page,
    }
}

fn row(r: Row, recording: Option<&str>) -> draw::Row {
    let colours = if r.kind == RowKind::Colour { r.choices.iter().map(|(v, _)| Colour::parse(v).unwrap_or(Colour { r: 0, g: 0, b: 0, a: 0 })).collect() } else { Vec::new() };
    // Command lines are long.
    let wide = r.kind == RowKind::Example || r.id.ends_with("command") || r.id == "editor" || r.id == "leave-out";
    let choice = match r.choices.iter().find(|(v, _)| *v == r.value) {
        Some((_, label)) => label.clone(),
        // Qt's list has one more line for it.
        None if r.kind == RowKind::Colour && crate::qt() => format!("Custom ({})", r.value),
        None => r.value.clone(),
    };
    draw::Row {
        choice,
        choices: r.choices.into_iter().map(|(_, l)| l).collect(),
        on: r.on || r.kind == RowKind::Keys && recording == Some(r.id.as_str()),
        colour: if r.kind == RowKind::Colour { Colour::parse(&r.value) } else { None },
        value: if r.kind == RowKind::Keys { crate::menu::keys(&r.value) } else { r.value },
        id: r.id,
        kind: r.kind,
        title: r.title,
        help: r.help,
        hint: r.hint,
        detail: r.detail,
        icon: r.icon,
        enabled: r.enabled,
        changed: r.changed,
        bad: r.bad,
        unit: r.unit,
        range: r.range,
        part: r.part,
        among: r.among,
        mono: r.mono,
        colours,
        wide,
        cells: r.cells,
        buttons: r.buttons,
        lines: r.lines,
        warns: r.warns,
        badges: r.badges,
        tip: r.tip,
        looks: r.looks,
        tools: r.tools,
    }
}

/// All that are open, the last one on top.
#[derive(Default)]
pub struct Stack {
    open: RefCell<Vec<Rc<Open>>>,
    next: Cell<u64>,
    /// The window of its own that has the keyboard. None: the main one.
    active: Cell<Option<u64>>,
}

impl Stack {
    pub fn open(&self, sheet: Rc<dyn Sheet>) -> Rc<Open> {
        if stand(&*sheet, "").is_beside() && !sheet.several() {
            let before = self.open.borrow().iter().find(|o| o.sheet.size() == sheet.size()).cloned();
            before.iter().for_each(|o| self.close(o));
        }
        self.next.set(self.next.get() + 1);
        // A question that stays beside the window goes by itself: nothing is inside it.
        let over = self.active.get().filter(|id| self.open.borrow().iter().any(|o| o.id == *id && o.sheet.size() != "answer"));
        let o = Open::new(self.next.get(), sheet, over);
        self.active.set(if o.own { Some(o.id) } else { o.over });
        self.open.borrow_mut().push(o.clone());
        app().screen().close_menus();
        app().change(SHEETS);
        o
    }

    /// The one that has the keyboard: the last one in the window that has it, or that window.
    pub fn top(&self) -> Option<Rc<Open>> {
        let (open, on) = (self.open.borrow(), self.active.get());
        open.iter().rev().find(|o| !o.own && o.over == on).or_else(|| open.iter().find(|o| Some(o.id) == on)).cloned()
    }

    /// Nothing is over the main window.
    pub fn is_empty(&self) -> bool {
        self.open.borrow().iter().all(|o| o.own || o.over.is_some())
    }

    pub fn is_any(&self) -> bool {
        !self.open.borrow().is_empty()
    }

    /// This one has the keyboard now ("": the main window).
    pub(crate) fn activate(&self, id: &str) {
        self.active.set(self.with_id(id).and_then(|o| if o.own { Some(o.id) } else { o.over }));
    }

    /// The window of its own with this size comes to the front, if there is one.
    pub fn raise(&self, size: &str) -> bool {
        let own = self.open.borrow().iter().find(|o| o.own && o.sheet.size() == size).cloned();
        own.inspect(|o| {
            self.active.set(Some(o.id));
            o.focus("");
        }).is_some()
    }

    /// The one that shows `sheet`.
    pub fn of(&self, sheet: &Rc<impl Sheet + 'static>) -> Option<Rc<Open>> {
        self.open.borrow().iter().find(|o| std::ptr::addr_eq(Rc::as_ptr(&o.sheet), Rc::as_ptr(sheet))).cloned()
    }

    /// By its number, as the interface knows it.
    pub fn with_id(&self, id: &str) -> Option<Rc<Open>> {
        self.open.borrow().iter().find(|o| o.id.to_string() == id).cloned()
    }

    /// Without a question.
    pub fn close(&self, o: &Open) {
        let gone = {
            let mut open = self.open.borrow_mut();
            let at = open.iter().position(|x| x.id == o.id);
            at.map(|at| open.remove(at))
        };
        if let Some(gone) = gone {
            if gone.own {
                self.active.set(None);
                let inside: Vec<_> = self.open.borrow().iter().filter(|o| o.over == Some(gone.id)).cloned().collect();
                inside.iter().for_each(|o| self.close(o));
            }
            gone.sheet.closed();
            app().screen().close_menus();
            if self.top().is_none() {
                app().focus();
            }
            app().change(SHEETS);
        }
    }

    pub fn close_this(&self, sheet: &Rc<impl Sheet + 'static>) {
        if let Some(o) = self.of(sheet) {
            self.close(&o);
        }
    }

    /// The program ends: one that has something to ask first comes to the front and does it. True: none has.
    pub fn may_all_close(&self) -> bool {
        let all = self.open.borrow().clone();
        all.iter().filter(|o| o.own).all(|o| {
            self.active.set(Some(o.id));
            let may = o.sheet.clone().may_close();
            if may {
                self.active.set(None);
            } else {
                o.focus("");
            }
            may
        })
    }

    /// The user pressed Escape or the button.
    pub fn close_top(&self) {
        if let Some(o) = self.top() {
            if o.recording.take().is_some() {
                app().change(SHEETS);
            } else if o.sheet.clone().may_close() {
                self.close(&o);
            }
        }
    }

    pub fn show(&self, room: (f32, f32)) -> Vec<Rc<draw::Sheet>> {
        let all = self.open.borrow().clone();
        all.iter().map(|o| o.show(room)).collect()
    }
}
