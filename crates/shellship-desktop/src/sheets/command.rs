//! The form for one of the user's commands, or for the editor of a file type.

use std::cell::RefCell;
use std::rc::Rc;

use shellship_model::commands::{Draft, List};

use crate::app::{SHEETS, app};
use crate::sheet::{At, Row, Sheet, View, btn};

struct Window {
    draft: RefCell<Draft>,
    problem: RefCell<String>,
}

/// None: a new one.
pub fn open(list: List, id: Option<&str>) {
    let draft = Draft::load(list, id);
    let first = draft.rows().first().map(|r| r.id.clone()).unwrap_or_default();
    super::show(Rc::new(Window { draft: RefCell::new(draft), problem: RefCell::default() }), &first);
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "command"
    }
    fn view(&self) -> View {
        let d = self.draft.borrow();
        let problem = self.problem.borrow().clone();
        View { title: d.title().into(), rows: Row::options(&d.rows()), bad: true, status: problem, right: vec![btn("close", "Cancel"), btn("save", "Save").primary()], ..View::default() }
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        self.draft.borrow_mut().set(id, value);
        self.problem.borrow_mut().clear();
        app().change(SHEETS);
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        let (row, me, id) = (self.draft.borrow().row_of(id), self.clone(), id.to_string());
        super::press(row, button, at, move |v| me.clone().set(&id, v));
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        if id == "save" {
            let done = self.draft.borrow().save();
            if let Err(p) = done {
                self.problem.replace(p.text);
                if let Some(o) = app().sheets.of(&self) {
                    o.focus(p.id);
                }
                return;
            }
        }
        app().sheets.close_this(&self);
    }
}
