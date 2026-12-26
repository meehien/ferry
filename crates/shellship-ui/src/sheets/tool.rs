//! The window of any `shellship_model::tool::Tool`: its options, the table of what
//! they lead to, a line about it, and the button.

use std::cell::RefCell;
use std::rc::Rc;

use shellship_model::edit::With;
use shellship_model::exec::spawn_local;
use shellship_model::options::Shape;
use shellship_model::settings;
use shellship_model::tool::{Mark, News, Tell, Tool};

use crate::app::{JOBS, SHEETS, app};
use crate::{Front, front};
use crate::draw;
use crate::menu::Item;
use crate::sheet::{At, Line, Open, Row, Sheet, View, btn, col};
use crate::sheets::ask::{Ask, Field, ask};

struct Window {
    tool: Rc<dyn Tool>,
    tell: RefCell<Option<Tell>>,
}

pub fn open(tool: Rc<dyn Tool>) {
    let w = Rc::new(Window { tool: tool.clone(), tell: RefCell::default() });
    let weak = Rc::downgrade(&w);
    let tell: Tell = Rc::new(move |news| {
        if let Some(w) = weak.upgrade() {
            w.hear(news);
        }
    });
    w.tell.replace(Some(tell.clone()));
    let opened = app().sheets.open(w);
    match tool.rows().iter().find(|r| r.kind != Shape::Example) {
        Some(r) if matches!(r.kind, Shape::Text { .. } | Shape::File { .. }) => opened.focus(&r.id),
        Some(_) => {}
        // Only a table: the first line can be used at once.
        None => opened.select([0]),
    }
    tool.begin(tell);
    app().change(SHEETS);
}

impl Window {
    fn tell(&self) -> Tell {
        self.tell.borrow().clone().expect("set when it opens")
    }

    fn lines(self: &Rc<Self>) -> Vec<usize> {
        app().sheets.of(self).map(|o: Rc<Open>| o.chosen()).unwrap_or_default()
    }

    fn close(self: &Rc<Self>) {
        app().sheets.close_this(self);
    }

    fn hear(self: Rc<Self>, news: News) {
        let a = app();
        match news {
            News::Changed | News::Options => a.change(SHEETS),
            News::Close => self.close(),
            News::Started => {
                self.close();
                a.bottom.open(0);
                a.change(JOBS);
            }
            News::Replace(tool) => {
                self.close();
                open(tool);
            }
            News::Ask { title, value } => {
                let button = title.split(' ').next().unwrap_or("Save");
                let mut q = Ask::new(&title, "", vec![btn("cancel", "Cancel"), btn("ok", button).primary()]);
                q.field = Some(Field { value, check: Some(Box::new(|t| (None, !t.trim().is_empty()))), ..Field::default() });
                spawn_local(async move {
                    if let Some(a) = ask(q).await.filter(|a| a.button == "ok") {
                        let tell = self.tell();
                        self.tool.clone().answered(a.text.trim(), &tell);
                    }
                });
            }
            News::Transfer { items, dest, taken, is_move } => {
                self.close();
                crate::files::transfer(items, &dest, taken, is_move, None);
            }
            News::Open(files, with) => {
                self.close();
                open_files(files, with);
            }
            News::Done(dir, name) => {
                self.close();
                let active = a.tab();
                for t in a.tabs().into_iter().filter(|t| t.loc() == dir) {
                    match &name {
                        Some(n) if Rc::ptr_eq(&active, &t) => t.browser.reload_selecting(n),
                        _ => t.browser.reload(),
                    }
                }
            }
            News::Failed(errors) => crate::sheets::small::errors(&errors),
            News::Show(dir, name) => {
                self.close();
                a.tab().browser.navigate_selecting(dir, &name);
            }
        }
    }
}

fn open_files(files: Vec<shellship_model::vfs::Location>, with: With) {
    crate::files::open_with(files, with);
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        self.tool.window()
    }
    /// A search and a list of new names, for example.
    fn several(&self) -> bool {
        true
    }

    fn view(&self) -> View {
        let t = &self.tool;
        let (go, possible) = t.button();
        let mut right = vec![btn("close", "Close")];
        if !go.is_empty() {
            right.push(btn("go", &go).primary().when(possible));
        }
        View {
            title: t.title(),
            rows: t.rows().iter().map(Row::option).collect(),
            halves: t.halves(),
            // GTK: each form can go back to a default.
            resets: front() == Front::Gtk,
            columns: t.columns().into_iter().map(|c| col(c, 1.0)).collect(),
            count: t.count(),
            // The tables of KDE have the stripes that the lists of files have.
            zebra: crate::qt() && settings::peek(|s| s.zebra),
            status: t.status(),
            left: t.buttons().into_iter().map(|(id, label, on)| btn(&format!("act:{id}"), label).when(on)).collect(),
            right,
            ..View::default()
        }
    }

    fn line(&self, n: usize) -> Line {
        let l = self.tool.line(n);
        let mark = match l.mark {
            Mark::None => draw::Mark::Usual,
            Mark::Dim => draw::Mark::Dim,
            Mark::Problem => draw::Mark::Problem,
        };
        Line { cells: l.cells, mark, tip: l.hint, check: if self.tool.checks() { l.check } else { None }, ..Line::blank() }
    }

    fn many(&self) -> bool {
        true
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        self.tool.set(id, value);
        app().change(SHEETS);
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }
    fn press(self: Rc<Self>, id: &str, button: &str, at: At) {
        let (me, id) = (self.clone(), id.to_string());
        super::press(self.tool.row_of(&id), button, at, move |v| me.clone().set(&id, v));
    }

    fn open(self: Rc<Self>, n: usize) {
        self.tool.open(n, &self.tell());
    }
    fn check(self: Rc<Self>, lines: &[usize]) {
        if self.tool.checks() {
            self.tool.clone().act("check", lines, &self.tell());
        }
    }
    fn menu(self: Rc<Self>, lines: &[usize]) -> Vec<Item> {
        let lines = lines.to_vec();
        let all = self.tool.menu(&lines).into_iter();
        all.map(|(id, label)| {
            let (me, lines) = (self.clone(), lines.clone());
            Item::new(label, move || me.tool.clone().act(id, &lines, &me.tell()))
        })
        .collect()
    }

    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "close" => self.close(),
            "go" => self.tool.clone().press(self.tell()),
            _ => {
                let lines = self.lines();
                self.tool.clone().act(id.trim_start_matches("act:"), &lines, &self.tell());
            }
        }
    }

    fn closed(&self) {
        self.tool.close();
    }
}
