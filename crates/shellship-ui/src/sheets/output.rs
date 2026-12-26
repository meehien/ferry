//! What a command prints, in a window of its own beside the main one. The version for Windows and macOS shows it in the panel
//! at the bottom.

use std::cell::RefCell;
use std::rc::Rc;

use crate::app::app;
use crate::host::Printed;
use crate::sheet::{At, Line, Sheet, View, btn, sign};
use crate::{files, for_gtk};

struct Output {
    of: Rc<Printed>,
    lines: RefCell<Vec<String>>,
}

pub fn open(p: &Rc<Printed>) {
    super::show(Rc::new(Output { of: p.clone(), lines: RefCell::default() }), "");
}

impl Sheet for Output {
    fn size(&self) -> &'static str {
        "output"
    }
    /// Each command has its own.
    fn several(&self) -> bool {
        true
    }
    fn view(&self) -> View {
        let p = &self.of;
        let running = p.running.get();
        self.lines.replace(p.text.borrow().lines().map(String::from).collect());
        View {
            title: p.title.clone(),
            log: true,
            count: self.lines.borrow().len(),
            // Qt has the end in the text.
            status: if running { "Running…".into() } else { for_gtk(p.end.borrow().clone(), String::new()) },
            left: vec![sign("copy", "copy", "Copy All").worded("copy")],
            right: vec![if running { btn("stop", "Stop").pictured("stop").when(!p.stopped.get()) } else { btn("end", "Close") }],
            ..View::default()
        }
    }
    fn line(&self, n: usize) -> Line {
        self.lines.borrow().get(n).map_or_else(Line::blank, |l| Line { detail: l.clone(), ..Line::blank() })
    }
    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "copy" => files::copy_text(&self.of.text.borrow()),
            "stop" => self.of.end(),
            _ => app().sheets.close_this(&self),
        }
    }
    /// Nobody can stop it once the window is gone.
    fn closed(&self) {
        if self.of.running.get() {
            self.of.end();
        }
    }
}
