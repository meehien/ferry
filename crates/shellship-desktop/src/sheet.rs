//! Windows inside the window. Each kind is a [`Sheet`]: it says what it shows as
//! plain values, and hears what the user does. Only the one on top is in use.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use shellship_model::options::{self, Shape};
use slint::{Image, Model, ModelRc, SharedString};

use crate::app::{SHEETS, app};
use crate::menus::Item;
use crate::models::{Lazy, colour, reuse, texts};
use crate::ui;

pub use crate::ui::{Btn, Side};

/// One row of a form. `kind` is what ui/sheet.slint draws.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub id: String,
    pub kind: &'static str,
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
    pub cells: Vec<ui::Cell>,
    pub buttons: Vec<Btn>,
    /// So many bytes of the value are selected at first (0: all).
    pub part: usize,
    /// The rows with the same word can be put into another order.
    pub among: String,
}

impl Row {
    #[must_use]
    pub fn new(kind: &'static str, id: &str, title: &str) -> Row {
        Row { id: id.into(), kind, title: title.into(), enabled: true, ..Row::default() }
    }
    #[must_use]
    pub fn heading(title: &str) -> Row {
        Row::new("heading", "", title)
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
        let mut row = Row { id: r.id.clone(), title: r.title.clone(), help: r.help.clone(), value: r.value.clone(), changed: r.changed, enabled: r.enabled, ..Row::default() };
        match &r.kind {
            Shape::Switch => (row.kind, row.on) = ("switch", r.value == "true"),
            Shape::Choice(all) => (row.kind, row.choices) = ("choice", all.clone()),
            Shape::Number { unit, zero, .. } => {
                (row.kind, row.unit) = ("number", unit.clone());
                if r.value == "0" && !zero.is_empty() {
                    (row.value, row.hint, row.unit) = (String::new(), zero.clone(), String::new());
                }
            }
            Shape::Text { hint, empty } => {
                (row.kind, row.hint) = ("text", hint.clone());
                if r.value == *empty {
                    row.value.clear();
                }
            }
            Shape::File { hint, .. } => (row.kind, row.hint) = ("file", hint.clone()),
            Shape::Colour => (row.kind, row.hint) = ("colour", "#rrggbb".into()),
            Shape::Icon { usual } => {
                let own = shellship_model::signs::label(&r.value);
                (row.kind, row.hint) = ("icon", own.unwrap_or("Default").into());
                row.icon = own.map_or(usual.clone(), |_| r.value.clone());
            }
            Shape::Keys => row.kind = "keys",
            Shape::Example => row.kind = "example",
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
    Btn { id: id.into(), label: label.into(), enabled: true, ..Btn::default() }
}
#[must_use]
pub fn sign(id: &str, icon: &str, tip: &str) -> Btn {
    Btn { id: id.into(), icon: icon.into(), tip: tip.into(), enabled: true, ..Btn::default() }
}

impl Btn {
    #[must_use]
    pub fn when(mut self, enabled: bool) -> Btn {
        self.enabled = enabled;
        self
    }
    #[must_use]
    pub fn icon(mut self, icon: &str) -> Btn {
        self.icon = icon.into();
        self
    }
    #[must_use]
    pub fn primary(mut self) -> Btn {
        self.kind = "primary".into();
        self
    }
    #[must_use]
    pub fn danger(mut self) -> Btn {
        self.kind = "danger".into();
        self
    }
    #[must_use]
    pub fn flat(mut self) -> Btn {
        self.kind = "flat".into();
        self
    }
}

/// A column of a table: its part of the width.
#[derive(Clone, Debug, Default)]
pub struct Col {
    pub title: String,
    pub part: f32,
    pub right: bool,
    pub mono: bool,
}

#[must_use]
pub fn col(title: &str, part: f32) -> Col {
    Col { title: title.into(), part, ..Col::default() }
}

/// A line of a table.
#[derive(Clone, Debug, Default)]
pub struct Line {
    pub cells: Vec<String>,
    pub detail: String,
    pub icon: &'static str,
    pub colour: Option<String>,
    pub mark: i32,
    pub check: Option<bool>,
    pub tip: String,
    pub header: bool,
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
    pub side_find: Find,
    pub side_buttons: Vec<Btn>,
    pub rows: Vec<Row>,
    pub halves: bool,
    /// The rows have a default to go back to.
    pub resets: bool,
    pub find: Find,
    pub columns: Vec<Col>,
    pub count: usize,
    /// The lines have details below them.
    pub tall: bool,
    pub text: Option<String>,
    pub mono: bool,
    pub icon: &'static str,
    pub picture: Option<Image>,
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
    fn line(&self, _n: usize) -> Line {
        Line::default()
    }
    /// More than one line can be selected.
    fn many(&self) -> bool {
        false
    }

    /// The value of a row was changed: chosen, switched, or typed and left.
    fn set(self: Rc<Self>, _id: &str, _value: &str) {}
    /// It is being typed.
    fn typed(self: Rc<Self>, _id: &str, _value: &str) {}
    fn reset(self: Rc<Self>, _id: &str) {}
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
    selected: Rc<RefCell<BTreeSet<usize>>>,
    current: Rc<Cell<usize>>,
    anchor: Cell<usize>,
    lines: Rc<Lazy<ui::Line>>,
    count: Cell<usize>,
    last: RefCell<ui::Sheet>,
    /// The choices of the rows, as they are on the screen.
    choices: RefCell<HashMap<String, Vec<(String, String)>>>,
    /// A shortcut is being recorded for this row.
    pub recording: RefCell<Option<String>>,
    focus: RefCell<(i32, String)>,
    scroll: Cell<(i32, i32)>,
}

/// Of a letter and a line of the font, for the sizes of windows.
pub const CHARACTER: f32 = 7.0;
const LINE: f32 = 18.0;
const UNIT: f32 = 6.0;
/// The bar of a list lies over its right side.
pub const BAR: f32 = 14.0;

impl Open {
    fn new(id: u64, sheet: Rc<dyn Sheet>) -> Rc<Open> {
        let (selected, current) = (Rc::new(RefCell::new(BTreeSet::new())), Rc::new(Cell::new(0)));
        let (s, sel, cur) = (Rc::downgrade(&sheet), selected.clone(), current.clone());
        let lines = Lazy::new(move |n| {
            let l = s.upgrade()?.line(n);
            let on = sel.borrow().contains(&n);
            Some(ui::Line {
                cells: texts(&l.cells),
                detail: l.detail.into(),
                icon: l.icon.into(),
                coloured: l.colour.is_some(),
                colour: l.colour.as_deref().map(colour).unwrap_or_default(),
                mark: l.mark,
                check: l.check.map_or(0, |c| 1 + i32::from(c)),
                tip: l.tip.into(),
                selected: on,
                current: cur.get() == n && sel.borrow().len() > 1,
                header: l.header,
            })
        });
        Rc::new(Open { id, sheet, selected, current, anchor: Cell::new(0), lines, count: Cell::new(0), last: RefCell::default(), choices: RefCell::default(), recording: RefCell::default(), focus: RefCell::default(), scroll: Cell::default() })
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
            self.scroll.set((self.scroll.get().0 + 1, *first as i32));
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
        self.scroll.set((self.scroll.get().0 + 1, to as i32));
        app().change(SHEETS);
    }

    /// The menu of a line that is pressed with the right button (-1: below them).
    pub fn menu(&self, n: i32) -> Vec<Item> {
        if let Ok(n) = usize::try_from(n)
            && !self.selected.borrow().contains(&n)
        {
            self.pressed(n, false, false);
        }
        self.sheet.clone().menu(&self.chosen())
    }

    pub fn has_table(&self) -> bool {
        self.last.borrow().table
    }

    /// A search field above the lines: the arrow keys are for the lines.
    pub fn has_find(&self) -> bool {
        self.last.borrow().find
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
        let now = self.last.borrow().rows.iter().find(|r| r.id == row).map(|r| (r.kind.to_string(), r.choice.to_string(), r.value.to_string()));
        let all = self.choices.borrow().get(row).cloned().unwrap_or_default();
        (all, now.map(|(kind, choice, value)| if kind == "choice" { choice } else { value }).unwrap_or_default())
    }

    /// The button that Enter presses.
    pub fn default_button(&self) -> Option<String> {
        self.last.borrow().right.iter().find(|b| (b.kind == "primary" || b.kind == "danger") && b.enabled).map(|b| b.id.to_string())
    }

    /// As the interface draws it.
    fn show(&self, room: (f32, f32)) -> ui::Sheet {
        let v = self.sheet.view();
        let old = self.last.take();
        let size = shellship_model::layout::window(self.sheet.size(), CHARACTER as i32, LINE as i32, (room.0 as i32, room.1 as i32));
        let width = (size.0 as f32).min(room.0 - 4.0 * UNIT);
        let side_width = if v.side.is_some() { (v.side_width * CHARACTER).min(width * 0.4) } else { 0.0 };
        let inner = width - side_width - 6.0 * UNIT;
        let recording = self.recording.borrow().clone();
        self.choices.replace(v.rows.iter().filter(|r| !r.choices.is_empty()).map(|r| (r.id.clone(), r.choices.clone())).collect());

        let rows = v.rows.into_iter().enumerate().map(|(i, r)| row(old.rows.row_data(i).filter(|o| o.id == r.id.as_str() && o.kind == r.kind).as_ref(), r, recording.as_deref())).collect();
        let table = !v.columns.is_empty();
        let heads = v.columns.iter().any(|c| !c.title.is_empty());
        let (all, there) = (v.columns.iter().map(|c| c.part).sum::<f32>().max(0.001), inner - 2.0 - BAR);
        let columns = v.columns.iter().map(|c| ui::Column { title: c.title.as_str().into(), width: (there * c.part / all).floor(), right: c.right, mono: c.mono, ..Default::default() }).collect();
        self.selected.borrow_mut().retain(|n| *n < v.count);
        if table {
            self.lines.refresh(v.count);
        }
        self.count.set(v.count);
        let find = |f: &Find| f.clone().map(|(hint, text)| (true, SharedString::from(hint), SharedString::from(text))).unwrap_or_default();
        let (side_find, side_hint, side_search) = find(&v.side_find);
        let (has_find, find_hint, find_text) = find(&v.find);
        let focus = self.focus.borrow();
        let s = ui::Sheet {
            id: self.id.to_string().into(),
            title: v.title.into(),
            width,
            height: size.1 as f32,
            info: v.info.into(),
            has_side: v.side.is_some(),
            side: reuse(Some(&old.side), v.side.unwrap_or_default()),
            side_width,
            side_tree: v.side_tree,
            side_search,
            side_buttons: reuse(Some(&old.side_buttons), v.side_buttons),
            side_find,
            side_hint,
            heading: v.heading.into(),
            rows: reuse(Some(&old.rows), rows),
            halves: v.halves,
            find: has_find,
            find_hint,
            find_text,
            columns: reuse(Some(&old.columns), columns),
            lines: ModelRc::from(self.lines.clone() as Rc<dyn Model<Data = ui::Line>>),
            line_height: if v.tall { 40.0 } else { 26.0 },
            table,
            heads,
            resets: v.resets,
            has_text: v.text.is_some(),
            text: v.text.unwrap_or_default().into(),
            mono: v.mono,
            icon: v.icon.into(),
            has_picture: v.picture.is_some(),
            picture: v.picture.unwrap_or_default(),
            status: v.status.into(),
            bad: v.bad,
            busy: v.busy,
            left: reuse(Some(&old.left), v.left),
            right: reuse(Some(&old.right), v.right),
            scroll_tick: self.scroll.get().0,
            scroll_line: self.scroll.get().1,
            focus_tick: focus.0,
            focus: focus.1.as_str().into(),
        };
        self.last.replace(s.clone());
        s
    }
}

fn row(old: Option<&ui::Row>, r: Row, recording: Option<&str>) -> ui::Row {
    let choice = r.choices.iter().find(|(v, _)| *v == r.value).map_or(r.value.as_str(), |(_, l)| l.as_str()).into();
    ui::Row {
        choice,
        choices: reuse(old.map(|o| &o.choices), r.choices.iter().map(|(_, l)| l.as_str().into()).collect()),
        on: r.on || r.kind == "keys" && recording == Some(r.id.as_str()),
        colour: if r.kind == "colour" { colour(&r.value) } else { slint::Color::default() },
        value: if r.kind == "keys" { crate::menus::keys(&r.value).into() } else { r.value.into() },
        id: r.id.into(),
        kind: r.kind.into(),
        title: r.title.into(),
        help: r.help.into(),
        hint: r.hint.into(),
        detail: r.detail.into(),
        icon: r.icon.as_str().into(),
        enabled: r.enabled,
        changed: r.changed,
        bad: r.bad,
        unit: r.unit.into(),
        part: r.part as i32,
        among: r.among.into(),
        cells: reuse(old.map(|o| &o.cells), r.cells),
        buttons: reuse(old.map(|o| &o.buttons), r.buttons),
    }
}

/// All that are open, the last one on top.
#[derive(Default)]
pub struct Stack {
    open: RefCell<Vec<Rc<Open>>>,
    next: Cell<u64>,
}

impl Stack {
    pub fn open(&self, sheet: Rc<dyn Sheet>) -> Rc<Open> {
        self.next.set(self.next.get() + 1);
        let o = Open::new(self.next.get(), sheet);
        self.open.borrow_mut().push(o.clone());
        app().menus.close();
        app().change(SHEETS);
        o
    }

    pub fn top(&self) -> Option<Rc<Open>> {
        self.open.borrow().last().cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.open.borrow().is_empty()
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
            gone.sheet.closed();
            app().menus.close();
            if self.is_empty() {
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

    pub fn show(&self, room: (f32, f32)) -> Vec<ui::Sheet> {
        let all = self.open.borrow().clone();
        all.iter().map(|o| o.show(room)).collect()
    }
}
