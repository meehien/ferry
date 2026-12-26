//! A few fields and a button: [`fill`] gives the values when it is pressed.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use tokio::sync::oneshot;

use crate::app::{SHEETS, app};
use crate::draw::Form;
use crate::sheet::{At, Btn, Row, Sheet, View, btn};

/// By the ids of the rows.
pub type Values = BTreeMap<&'static str, String>;

/// What is wrong ("": nothing that is to be said), if something is.
pub type Check = Box<dyn Fn(&Values) -> Option<String>>;

pub type MakeRows = Box<dyn Fn(&Values) -> Vec<Row>>;
pub type Follow = Box<dyn Fn(&str, &mut Values)>;

pub struct Fields {
    pub title: String,
    pub text: String,
    /// The rows for these values, which they get themselves.
    pub rows: MakeRows,
    pub check: Check,
    /// Further changes after one of these.
    pub changed: Follow,
    pub button: Btn,
    /// It has texts that need more room.
    pub wide: bool,
}

impl Fields {
    pub fn new(title: &str, button: &str, rows: impl Fn(&Values) -> Vec<Row> + 'static) -> Fields {
        Fields { title: title.into(), text: String::new(), rows: Box::new(rows), check: Box::new(|_| None), changed: Box::new(|_, _| {}), button: btn("ok", button).primary(), wide: false }
    }
}

struct Window {
    fields: Fields,
    values: RefCell<Values>,
    tell: RefCell<Option<oneshot::Sender<Values>>>,
}

#[must_use]
pub fn get<'a>(v: &'a Values, id: &str) -> &'a str {
    v.get(id).map_or("", String::as_str)
}

/// None: it was closed.
pub async fn fill(fields: Fields, first: Values, focus: &str) -> Option<Values> {
    let (tell, hear) = oneshot::channel();
    super::show(Rc::new(Window { fields, values: RefCell::new(first), tell: RefCell::new(Some(tell)) }), focus);
    hear.await.ok()
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        if self.fields.wide && crate::qt() { "form" } else { "answer" }
    }

    fn view(&self) -> View {
        let v = self.values.borrow();
        let rows = (self.fields.rows)(&v).into_iter().map(|mut r| {
            r.value = get(&v, &r.id).into();
            r
        });
        let problem = (self.fields.check)(&v);
        View {
            title: self.fields.title.clone(),
            text: Some(self.fields.text.clone()).filter(|t| !t.is_empty()),
            rows: rows.collect(),
            // Qt has the names of the fields beside them.
            form: crate::qt().then_some(Form::Fields),
            right: vec![btn("close", "Cancel"), self.fields.button.clone().when(problem.is_none())],
            bad: true,
            status: problem.unwrap_or_default(),
            ..View::default()
        }
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        {
            let mut v = self.values.borrow_mut();
            let Some(r) = (self.fields.rows)(&v).into_iter().find(|r| r.id == id) else { return };
            let Some((key, now)) = v.iter_mut().find(|(k, _)| **k == r.id) else { return };
            if now == value {
                return;
            }
            *now = value.into();
            let key = *key;
            (self.fields.changed)(key, &mut v);
        }
        app().change(SHEETS);
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }

    fn button(self: Rc<Self>, id: &str, _at: At) {
        let tell = self.tell.take();
        let values = self.values.borrow().clone();
        app().sheets.close_this(&self);
        if let Some(t) = tell.filter(|_| id == "ok") {
            let _ = t.send(values);
        }
    }
    fn closed(&self) {
        self.tell.take();
    }
}
