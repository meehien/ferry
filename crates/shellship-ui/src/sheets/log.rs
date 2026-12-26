//! The log, and what a command prints, as windows beside the main one. Only the version for Qt has them there; the
//! others show both in the panel at the bottom.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_model::log::{self, Kind};
use shellship_model::options;

use crate::app::{SHEETS, app};
use crate::host::Printed;
use crate::sheet::{At, Line, Row, Sheet, Side, View, btn};
use crate::sheets::ask::failed;

struct Log {
    page: Cell<usize>,
    lines: RefCell<Vec<(String, bool)>>,
    /// The last line of the log that is in `lines`.
    last: Cell<u64>,
}

const SIZE: &str = "log";

/// The one that is open comes to the front.
pub fn open() {
    if let Some(o) = app().sheets.sized(SIZE) {
        return o.focus("");
    }
    let l = Rc::new(Log { page: Cell::new(0), lines: RefCell::default(), last: Cell::new(0) });
    l.more();
    app().sheets.open(l);
}

/// There is something new in a log.
pub fn more() {
    if app().sheets.sized(SIZE).is_some() {
        app().change(SHEETS);
    }
}

impl Log {
    fn kind(&self) -> Kind {
        Kind::ALL[self.page.get()].0
    }

    fn more(&self) {
        let new = log::lines(self.kind(), self.last.get());
        if let Some(l) = new.last() {
            self.last.set(l.number);
        }
        self.lines.borrow_mut().extend(new.into_iter().map(|l| (l.text, l.error)));
    }

    fn again(&self) {
        self.lines.borrow_mut().clear();
        self.last.set(0);
    }

    fn text(&self) -> String {
        self.lines.borrow().iter().map(|(l, _)| format!("{l}\n")).collect()
    }
}

impl Sheet for Log {
    fn size(&self) -> &'static str {
        SIZE
    }
    fn beside(&self) -> bool {
        true
    }
    fn view(&self) -> View {
        self.more();
        let page = self.page.get();
        let rows = if self.kind() == Kind::Connections { options::row_of("log-level").iter().map(Row::option).collect() } else { Vec::new() };
        let count = self.lines.borrow().len();
        View {
            title: "Log".into(),
            tabs: true,
            side: Some(Kind::ALL.iter().enumerate().map(|(i, (_, label))| Side { title: (*label).into(), on: i == page, ..Side::blank() }).collect()),
            rows,
            log: true,
            count,
            text: (count == 0).then(|| self.kind().empty().into()),
            left: vec![btn("copy", "Copy All").icon("copy"), btn("save", "Save As…").icon("save"), btn("clear", "Clear").icon("clear-history")],
            right: vec![btn("close", "Close")],
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        line(self.lines.borrow().get(n))
    }
    fn side(self: Rc<Self>, n: usize) {
        self.page.set(n);
        self.again();
    }
    fn set(self: Rc<Self>, id: &str, value: &str) {
        if let Err(e) = options::set(id, value) {
            failed("The Log Was Not Saved", &e);
        }
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "copy" => crate::files::copy_text(&self.text()),
            "save" => crate::files::save_text("Save the Log", if self.kind() == Kind::Connections { "shellship-connections.log" } else { "shellship-transfers.log" }, self.text()),
            "clear" => {
                log::clear(self.kind());
                self.again();
            }
            _ => app().sheets.close_this(&self),
        }
    }
}

fn line(l: Option<&(String, bool)>) -> Line {
    let Some((text, bad)) = l else { return Line::blank() };
    Line { detail: text.clone(), mark: if *bad { crate::draw::Mark::Problem } else { crate::draw::Mark::Usual }, ..Line::blank() }
}

/// What a command prints.
struct Output(Rc<Printed>);

pub fn output(p: &Rc<Printed>) {
    app().sheets.open(Rc::new(Output(p.clone())));
}

impl Sheet for Output {
    fn size(&self) -> &'static str {
        "output"
    }
    fn beside(&self) -> bool {
        true
    }
    fn view(&self) -> View {
        let running = self.0.running.get();
        View {
            title: self.0.title.clone(),
            log: true,
            count: self.0.text.borrow().lines().count(),
            status: if running { "Running…" } else { "" }.into(),
            left: vec![btn("copy", "Copy All").icon("copy")],
            right: vec![if running { btn("stop", "Stop").icon("stop") } else { btn("close", "Close") }],
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        Line { detail: self.0.text.borrow().lines().nth(n).unwrap_or_default().into(), ..Line::blank() }
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "copy" => crate::files::copy_text(&self.0.text.borrow()),
            "stop" => (self.0.stop)(),
            _ => app().sheets.close_this(&self),
        }
    }
    fn closed(&self) {
        if self.0.running.get() {
            (self.0.stop)();
        }
    }
}
