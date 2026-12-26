//! The window to choose an icon from: all of them below their groups, or those that fit a search.

use std::cell::RefCell;
use std::rc::Rc;

use shellship_model::signs;

use crate::app::{SHEETS, app};
use crate::for_gtk;
use crate::sheet::{At, Row, RowKind, Sheet, View, btn, sign};

struct Window {
    title: String,
    now: String,
    search: RefCell<String>,
    set: Box<dyn Fn(&str)>,
}

pub fn open(title: &str, now: &str, set: impl Fn(&str) + 'static) {
    super::show(Rc::new(Window { title: title.into(), now: now.into(), search: RefCell::default(), set: Box::new(set) }), "");
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        "icons"
    }

    fn view(&self) -> View {
        let search = self.search.borrow().clone();
        let mut rows = Vec::new();
        for (group, all) in signs::find(&search) {
            rows.push(Row::heading(group));
            let pictures = all.into_iter().map(|(id, label)| crate::draw::Btn { on: id == self.now, ..sign(id, id, label) }).collect();
            rows.push(Row { buttons: pictures, ..Row::new(RowKind::Signs, "icons", group) });
        }
        View {
            title: self.title.clone(),
            status: if rows.is_empty() { "Nothing found" } else { "" }.into(),
            rows,
            find: Some(("Search icons".into(), search)),
            left: vec![btn("default", "Use Default Icon").when(!self.now.is_empty())],
            // GTK: a click beside it closes it.
            right: for_gtk(Vec::new(), vec![btn("close", "Cancel")]),
            ..View::default()
        }
    }

    fn find(self: Rc<Self>, text: &str) {
        self.search.replace(text.into());
        app().change(SHEETS);
    }

    fn press(self: Rc<Self>, _row: &str, icon: &str, _at: At) {
        app().sheets.close_this(&self);
        (self.set)(icon);
    }

    fn button(self: Rc<Self>, id: &str, _at: At) {
        app().sheets.close_this(&self);
        if id == "default" {
            (self.set)("");
        }
    }
}
