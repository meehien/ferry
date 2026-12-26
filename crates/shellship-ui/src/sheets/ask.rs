//! A question: a text, perhaps a field, and buttons. It is asked with
//! [`ask`], which gives the answer when the user has given it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use shellship_model::exec;
use tokio::sync::oneshot;

use crate::app::{SHEETS, app};
use crate::draw::BtnKind;
use crate::desktop;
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
    /// More of it, for those who want to see it.
    pub more: String,
    pub icon: &'static str,
    /// What its window is called where a question has one of its own; the title is said in it. None: the title is that name.
    window: Option<String>,
    /// There: the title is said like the rest.
    short: bool,
    /// It keeps nobody from what the text asks for, and goes by itself.
    passes: bool,
    pub field: Option<Field>,
    pub tick: Option<(String, bool)>,
    /// The one that Enter presses is "usual", "primary" or "danger".
    pub buttons: Vec<Btn>,
}

impl Ask {
    #[must_use]
    pub fn new(title: &str, text: &str, buttons: Vec<Btn>) -> Ask {
        Ask { title: title.into(), text: text.into(), code: String::new(), more: String::new(), icon: "", window: None, short: false, passes: false, field: None, tick: None, buttons }
    }

    /// Yes or no. A question that needs no more words is the text itself. GTK and Qt have it as the heading.
    #[must_use]
    pub fn sure(title: &str, text: &str, yes: Btn) -> Ask {
        let (title, text) = if text.is_empty() && desktop() { (yes.label.to_string(), title) } else { (title.to_string(), text) };
        Ask::new(&title, text, vec![btn("cancel", "Cancel"), yes])
    }

    /// Qt has questions in windows of their own, with a name and a picture.
    #[must_use]
    pub fn within(mut self, window: &str, icon: &'static str) -> Ask {
        if crate::qt() {
            (self.window, self.icon) = (Some(window.into()), icon);
        }
        self
    }

    #[must_use]
    pub fn short(mut self) -> Ask {
        self.short = self.window.is_some();
        self
    }
    #[must_use]
    pub fn passing(mut self) -> Ask {
        self.passes = true;
        self
    }
    /// Qt: Return gives the answer that changes nothing.
    #[must_use]
    pub fn calm(mut self) -> Ask {
        self.buttons[0].usual |= crate::qt();
        self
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

    fn beside(&self) -> bool {
        // In GTK it is a dialog as the others.
        self.ask.borrow().passes && crate::qt()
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
        if !q.code.is_empty() || !q.more.is_empty() {
            rows.push(Row { detail: q.more.clone(), ..Row::new(RowKind::Code, "code", &q.title).value(q.code.as_str()) });
        }
        if let Some((label, on)) = &q.tick {
            rows.push(Row::new(RowKind::Tick, "tick", label).on(*on));
        }
        let strong = |b: &Btn| matches!(b.kind, BtnKind::Primary | BtnKind::Danger);
        let (title, heading, text) = match &q.window {
            None => (q.title.clone(), String::new(), q.text.clone()),
            // The name of the window need not be said again.
            Some(w) if q.short => (w.clone(), String::new(), if *w == q.title { q.text.clone() } else { format!("{}\n\n{}", q.title, q.text).trim().to_string() }),
            Some(w) => (w.clone(), q.title.clone(), q.text.clone()),
        };
        View {
            title,
            heading,
            text: Some(text).filter(|t| !t.is_empty()),
            icon: q.icon.into(),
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
    let (focus, passes) = (q.field.is_some(), q.passes);
    let sheet = Rc::new(Question { ask: RefCell::new(q), tell: RefCell::new(Some(tell)) });
    if passes {
        let gone = Rc::downgrade(&sheet);
        exec::after(Duration::from_secs(20), move || if let Some(s) = gone.upgrade() { app().sheets.close_this(&s) });
    }
    let open = app().sheets.open(sheet);
    if focus {
        open.focus("text");
    }
    hear.await.ok()
}

/// Yes or no. `window` and `icon`: see [`Ask::within`].
pub async fn sure((window, icon): (&str, &'static str), title: &str, text: &str, yes: Btn) -> bool {
    let id = yes.id.to_string();
    ask(Ask::sure(title, text, yes).within(window, icon).short().calm()).await.is_some_and(|a| a.button == id)
}

impl Btn {
    /// Qt's version answers a short question with "Yes".
    #[must_use]
    pub(crate) fn or_yes(mut self) -> Btn {
        if crate::qt() {
            self.label = "Yes".into();
        }
        self
    }
}

/// Something did not work: Qt's version says it in a window, the others in passing.
pub fn failed(what: &str, why: &str) {
    if !crate::qt() {
        return app().toast(why);
    }
    let q = Ask::new(why, "", vec![btn("ok", "OK").primary()]).within(what, "warning").short();
    exec::spawn_local(async move {
        ask(q).await;
    });
}

/// A text to be read, with the way out.
#[cfg(feature = "shots")]
pub fn say(title: &str, text: &str) {
    let q = Ask::new(title, text, vec![btn("ok", "OK").primary()]);
    exec::spawn_local(async move {
        ask(q).await;
    });
}
