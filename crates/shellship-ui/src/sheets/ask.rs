//! A question: a text, perhaps a field, and buttons. It is asked with
//! [`ask`], which gives the answer when the user has given it.

use std::cell::RefCell;
use std::rc::Rc;

use tokio::sync::oneshot;

use crate::app::{SHEETS, app};
use crate::draw::BtnKind;
use crate::sheet::{At, Btn, Row, RowKind, Sheet, View, btn};

/// What is wrong with the text, if that is to be said, and whether it will do.
pub type Check = Box<dyn Fn(&str) -> (Option<String>, bool)>;

#[derive(Default)]
pub struct Field {
    pub value: String,
    /// So many bytes of it are selected (0: all).
    pub part: usize,
    pub secret: bool,
    pub check: Option<Check>,
}

pub struct Ask {
    pub title: String,
    pub text: String,
    /// To be read letter by letter and copied.
    pub code: String,
    pub icon: &'static str,
    pub field: Option<Field>,
    pub tick: Option<(String, bool)>,
    /// The one that Enter presses is "primary" or "danger".
    pub buttons: Vec<Btn>,
}

impl Ask {
    #[must_use]
    pub fn new(title: &str, text: &str, buttons: Vec<Btn>) -> Ask {
        Ask { title: title.into(), text: text.into(), code: String::new(), icon: "", field: None, tick: None, buttons }
    }
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub button: String,
    pub text: String,
    pub on: bool,
}

struct Question {
    ask: RefCell<Ask>,
    tell: RefCell<Option<oneshot::Sender<Answer>>>,
}

impl Sheet for Question {
    fn size(&self) -> &'static str {
        "answer"
    }

    fn view(&self) -> View {
        let q = self.ask.borrow();
        let mut rows = Vec::new();
        let (mut problem, mut good) = (None, true);
        if let Some(f) = &q.field {
            if let Some(c) = &f.check {
                (problem, good) = c(&f.value);
            }
            let mut r = Row::new(if f.secret { RowKind::Secret } else { RowKind::Line }, "text", &q.title).value(f.value.as_str());
            r.bad = problem.is_some();
            r.part = f.part;
            rows.push(r);
        }
        if !q.code.is_empty() {
            rows.push(Row::new(RowKind::Code, "code", &q.title).value(q.code.as_str()));
        }
        if let Some((label, on)) = &q.tick {
            rows.push(Row::new(RowKind::Tick, "tick", label).on(*on));
        }
        let strong = |b: &Btn| matches!(b.kind, BtnKind::Primary | BtnKind::Danger);
        View {
            title: q.title.clone(),
            text: Some(q.text.clone()).filter(|t| !t.is_empty()),
            icon: q.icon,
            rows,
            bad: problem.is_some(),
            status: problem.unwrap_or_default(),
            right: q.buttons.iter().map(|b| b.clone().when(b.enabled && (good || !strong(b)))).collect(),
            ..View::default()
        }
    }

    fn typed(self: Rc<Self>, _id: &str, value: &str) {
        if let Some(f) = &mut self.ask.borrow_mut().field {
            f.value = value.into();
            f.part = 0;
        }
        app().change(SHEETS);
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        if id == "text" {
            return self.typed(id, value);
        }
        if let Some(t) = &mut self.ask.borrow_mut().tick {
            t.1 = value == "true";
        }
        app().change(SHEETS);
    }

    fn button(self: Rc<Self>, id: &str, _at: At) {
        let answer = {
            let q = self.ask.borrow();
            Answer { button: id.into(), text: q.field.as_ref().map(|f| f.value.clone()).unwrap_or_default(), on: q.tick.as_ref().is_some_and(|t| t.1) }
        };
        let tell = self.tell.take();
        app().sheets.close_this(&self);
        if let Some(t) = tell {
            let _ = t.send(answer);
        }
    }

    fn closed(&self) {
        self.tell.take();
    }
}

/// None: it was closed.
pub async fn ask(q: Ask) -> Option<Answer> {
    let (tell, hear) = oneshot::channel();
    let focus = q.field.is_some();
    let sheet = Rc::new(Question { ask: RefCell::new(q), tell: RefCell::new(Some(tell)) });
    let open = app().sheets.open(sheet);
    if focus {
        open.focus("text");
    }
    drop(open);
    hear.await.ok()
}

/// Yes or no.
pub async fn sure(title: &str, text: &str, yes: Btn) -> bool {
    let id = yes.id.to_string();
    // A question that needs no more words is the text itself.
    let (title, text) = if text.is_empty() { (yes.label.to_string(), title) } else { (title.to_string(), text) };
    let title = title.as_str();
    ask(Ask::new(title, text, vec![btn("cancel", "Cancel"), yes])).await.is_some_and(|a| a.button == id)
}

/// A text to be read, with the way out.
#[cfg(feature = "shots")]
pub fn say(title: &str, text: &str) {
    let q = Ask::new(title, text, vec![btn("ok", "OK").primary()]);
    shellship_model::exec::spawn_local(async move {
        ask(q).await;
    });
}
