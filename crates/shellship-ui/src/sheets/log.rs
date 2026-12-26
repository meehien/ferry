//! The log in a window of its own beside the main one: the transfers and the connections, see shellship_model::log. The
//! version for Windows and macOS shows it in the panel at the bottom.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_model::log::{self, Kind};
use shellship_model::options;

use crate::app::{SHEETS, app};
use crate::draw::Mark;
use crate::sheet::{At, Line, Row, Sheet, Side, View, btn, sign};
use crate::sheets::ask::{self, Ask, ask};
use crate::{files, for_gtk, qt};

struct Log {
    kind: Cell<Kind>,
    lines: RefCell<Vec<log::Line>>,
}

const FAILED: &str = "The Log Was Not Saved";

pub fn open() {
    if app().sheets.raise("log") {
        return;
    }
    let me = Rc::new(Log { kind: Cell::new(Kind::Transfers), lines: RefCell::default() });
    for (kind, _) in Kind::ALL {
        let weak = Rc::downgrade(&me);
        log::follow(kind, move || {
            app().change(SHEETS);
            weak.strong_count() > 0
        });
    }
    super::show(me, "");
}

/// GTK's window has no line for messages.
fn failed(e: String) {
    if qt() {
        return ask::failed("Save the Log", &e);
    }
    shellship_model::exec::spawn_local(async move {
        ask(Ask::new(FAILED, &e, vec![btn("close", "Close")])).await;
    });
}

impl Sheet for Log {
    fn size(&self) -> &'static str {
        "log"
    }
    fn beside(&self) -> bool {
        true
    }
    fn view(&self) -> View {
        let kind = self.kind.get();
        let mut lines = self.lines.borrow_mut();
        let last = lines.last().map_or(0, |l| l.number);
        lines.extend(log::lines(kind, last));
        View {
            title: "Log".into(),
            tabs: true,
            // GTK's list at the side has pictures.
            side: Some(Kind::ALL.iter().map(|(k, title)| Side { title: (*title).into(), icon: for_gtk(if *k == Kind::Transfers { "transfers" } else { "server" }, "").into(), on: *k == kind, ..Side::blank() }).collect()),
            rows: options::row_of("log-level").filter(|_| kind == Kind::Connections).iter().map(Row::option).collect(),
            log: true,
            count: lines.len(),
            empty: kind.empty().into(),
            // GTK has it in a tip, where the others have it in words, too.
            left: vec![sign("copy", "copy", "Copy All").worded("copy"), sign("save", "save", for_gtk("Save…", "Save As…")).worded("save"), sign("clear", "edit-clear-all-symbolic", "Clear").worded("clear-history")],
            right: vec![btn("close", "Close")],
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        self.lines.borrow().get(n).map_or_else(Line::blank, |l| Line { detail: l.text.clone(), mark: if l.error { Mark::Problem } else { Mark::Usual }, ..Line::blank() })
    }
    fn side(self: Rc<Self>, n: usize) {
        self.kind.set(Kind::ALL[n.min(1)].0);
        self.lines.take();
        app().change(SHEETS);
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        if let Err(e) = options::set(id, value) {
            ask::failed(FAILED, &e);
        }
        app().change(SHEETS);
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        let kind = self.kind.get();
        match id {
            "copy" => files::copy_text(&log::text(kind)),
            "save" => {
                let name = if kind == Kind::Transfers { "shellship-transfers.log" } else { "shellship-connections.log" };
                files::save_in(crate::system::system().save("Save the Log", name), move |f| log::save(kind, f), failed);
            }
            "clear" => {
                log::clear(kind);
                self.lines.take();
            }
            _ => app().sheets.close_this(&self),
        }
        app().change(SHEETS);
    }
}
