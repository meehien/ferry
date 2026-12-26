//! A window for one task: some options, a table that shows what they lead to,
//! a line about it and a button. The front ends draw any of them in the same
//! way; what each does is in its own module.

use std::collections::HashSet;
use std::rc::Rc;

use crate::edit::With;
use crate::jobs::Item;
use crate::options::{Row, Shape};
use crate::vfs::Location;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    None,
    /// Nothing happens to this one.
    Dim,
    Problem,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub cells: Vec<String>,
    pub mark: Mark,
    /// More about it, for a tooltip.
    pub hint: String,
    /// Is it ticked? None: it has no box. See [`Tool::checks`].
    pub check: Option<bool>,
}

/// What a tool tells its window.
pub enum News {
    /// The table, the line or the button is different.
    Changed,
    /// It has done its work: close, and show this one in the folder.
    Done(Location, Option<String>),
    /// What did not work.
    Failed(Vec<String>),
    /// Go to this folder, and select the name in it.
    Show(Location, String),
    /// Values of the options are different, too.
    Options,
    /// Copy or move these into the folder `dest`, which has the names `taken`.
    Transfer { items: Vec<Item>, dest: Location, taken: HashSet<String>, is_move: bool },
    /// Open these files.
    Open(Vec<Location>, With),
    /// Nothing more to do: close.
    Close,
    /// Transfers have begun: close, and show them.
    Started,
    /// Close, and open the window of this one.
    Replace(Rc<dyn Tool>),
    /// Ask for a name, and call [`Tool::answered`] with it.
    Ask { title: String, value: String },
}

pub type Tell = Rc<dyn Fn(News)>;

pub trait Tool {
    fn title(&self) -> String;

    /// Its size, see layout.rs.
    fn window(&self) -> &'static str {
        if self.columns().is_empty() { "tool-form" } else { "tool-list" }
    }

    /// The window is there.
    fn begin(self: Rc<Self>, _tell: Tell) {}

    fn rows(&self) -> Vec<Row>;

    /// Two options side by side.
    fn halves(&self) -> bool {
        false
    }

    fn row_of(&self, id: &str) -> Option<Row> {
        self.rows().into_iter().find(|r| r.id == id)
    }

    fn set(&self, id: &str, value: &str);

    /// The heads of the table; without any there is no table.
    fn columns(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// So many of the first columns are names; the others are details about them.
    fn names(&self) -> usize {
        1
    }

    fn count(&self) -> usize {
        0
    }

    fn line(&self, _n: usize) -> Line {
        Line::default()
    }

    /// The first column has boxes to tick; one that is clicked is `act("check", …)`.
    fn checks(&self) -> bool {
        false
    }

    /// What can be done with these lines of the table: an id and a label.
    fn menu(&self, _lines: &[usize]) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }

    /// Further buttons: an id, the text, and whether it can be pressed.
    fn buttons(&self) -> Vec<(&'static str, &'static str, bool)> {
        Vec::new()
    }

    /// One of `buttons`, or one of `menu` for these lines.
    fn act(self: Rc<Self>, _id: &str, _lines: &[usize], _tell: &Tell) {}

    /// The name that [`News::Ask`] asked for.
    fn answered(self: Rc<Self>, _text: &str, _tell: &Tell) {}

    /// A line of the table was double-clicked.
    fn open(&self, _n: usize, _tell: &Tell) {}

    fn status(&self) -> String {
        String::new()
    }

    /// Its text, and whether it can be pressed. Without a text there is no button.
    fn button(&self) -> (String, bool);

    fn press(self: Rc<Self>, tell: Tell);

    /// The window is closed.
    fn close(&self) {}
}

/// A row of a tool's form.
pub(crate) fn row(id: &str, title: &str, help: &str, kind: Shape, value: impl Into<String>) -> Row {
    Row { id: id.into(), page: String::new(), section: String::new(), title: title.into(), help: help.into(), kind, value: value.into(), changed: false, enabled: true }
}

pub(crate) fn switch(id: &str, title: &str, help: &str, on: bool) -> Row {
    row(id, title, help, Shape::Switch, on.to_string())
}

pub(crate) fn text(id: &str, title: &str, help: &str, hint: &str, value: &str) -> Row {
    row(id, title, help, Shape::Text { hint: hint.into(), empty: String::new() }, value)
}

pub(crate) fn choice<T: Copy + PartialEq>(id: &str, title: &str, help: &str, all: &[(T, &str, &str)], now: T) -> Row {
    let value = all.iter().find(|a| a.0 == now).map_or("", |a| a.1);
    row(id, title, help, Shape::Choice(all.iter().map(|(_, v, l)| (v.to_string(), l.to_string())).collect()), value)
}

/// The one of `all` with this value.
pub(crate) fn chosen<T: Copy>(all: &[(T, &str, &str)], value: &str, now: T) -> T {
    all.iter().find(|a| a.1 == value).map_or(now, |a| a.0)
}
