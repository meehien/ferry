//! All transfers have ended: the notice, and what was chosen to happen then.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use shellship_model::afterwards::{self, Ended, SECONDS, Then};
use shellship_model::conn;
use shellship_model::exec::{every, spawn_local};

use crate::app::{SHEETS, app};
use crate::sheet::{At, Sheet, View, btn};

pub fn done(ended: &Ended) {
    if !ended.text.is_empty() {
        // Qt says it only in a notice of the desktop.
        if !crate::qt() {
            app().toast(&ended.text);
        }
        app().screen().attention(&ended.text);
    }
    if ended.then == Then::Disconnect {
        conn::online().iter().for_each(|s| app().disconnect(s));
    }
    if ended.then.waits() {
        let c = Rc::new(Countdown { then: ended.then, left: Cell::new(SECONDS) });
        app().sheets.open(c.clone());
        every(Duration::from_secs(1), move || c.tick());
    }
}

/// The user has some time to say no before the computer goes.
struct Countdown {
    then: Then,
    /// 0: it is decided.
    left: Cell<u32>,
}

impl Countdown {
    fn tick(self: &Rc<Self>) -> bool {
        match self.left.get() {
            0 => return false,
            1 => self.go(),
            n => self.left.set(n - 1),
        }
        app().change(SHEETS);
        self.left.get() > 0
    }

    fn go(self: &Rc<Self>) {
        let then = self.then;
        app().sheets.close_this(self);
        spawn_local(async move {
            if let Err(e) = afterwards::power(then).await {
                app().toast(&e);
            }
        });
    }
}

impl Sheet for Countdown {
    fn size(&self) -> &'static str {
        "answer"
    }
    fn view(&self) -> View {
        let (title, text, now) = self.then.question(self.left.get());
        let (cancel, now) = (btn("cancel", "Cancel"), btn("now", now));
        if crate::qt() {
            // As its other questions: in a window with a name, and Return changes nothing.
            return View { title: shellship_model::about::NAME.into(), heading: title, text: Some(text), icon: "question".into(), right: vec![cancel.primary(), now], ..View::default() };
        }
        View { title, text: Some(text), right: vec![cancel, now.danger()], ..View::default() }
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        if id == "now" { self.go() } else { app().sheets.close_this(&self) }
    }
    fn closed(&self) {
        self.left.set(0);
    }
}
