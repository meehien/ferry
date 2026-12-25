//! The sums of the selected files beside those of the files with the same names
//! in the other pane.

use std::cell::RefCell;
use std::rc::Rc;

use shellship_model::checksums::{Kind, Sheet as Sums};

use crate::app::{SHEETS, app};
use crate::draw::Mark;
use crate::sheet::{At, Col, Line, Row, RowKind, Sheet, View, btn, col, sign};

struct Window {
    sums: Rc<Sums>,
    expected: RefCell<String>,
}

pub fn open() {
    let (t, o) = (app().tab(), app().other().tab());
    match Sums::new(&t.loc(), &t.chosen(), &o.loc(), &o.all_names()) {
        Ok(sums) => {
            let w = Rc::new(Window { sums, expected: RefCell::default() });
            w.start(w.sums.kind());
            super::show(w, "expected");
        }
        Err(why) => app().toast(why),
    }
}

impl Window {
    fn start(&self, kind: Kind) {
        self.sums.calculate(kind, || app().change(SHEETS));
    }
}

impl Sheet for Window {
    fn size(&self) -> &'static str {
        if self.sums.places().iter().all(Option::is_some) { "checksums-two" } else { "checksums" }
    }

    fn view(&self) -> View {
        let mut columns = vec![col("Name", 1.0)];
        columns.extend(self.sums.places().into_iter().flatten().map(|p| Col { title: p, part: 2.0, mono: true, right: false }));
        let kinds = Kind::ALL.iter().map(|k| (k.label().to_string(), k.label().to_string())).collect();
        let answer = self.sums.compare(&self.expected.borrow());
        View {
            title: self.sums.title(),
            rows: vec![
                Row::new(RowKind::Choice, "kind", "Kind").choices(kinds).value(self.sums.kind().label()),
                Row::new(RowKind::Line, "expected", "Sum to compare with").hint("Paste a sum to compare with").value(self.expected.borrow().as_str()),
            ],
            columns,
            count: self.sums.rows().len(),
            status: if answer.is_empty() { self.sums.status() } else { answer },
            busy: self.sums.busy(),
            left: vec![sign("copy", "copy", "Copy All")],
            right: vec![btn("close", "Close")],
            ..View::default()
        }
    }

    fn line(&self, n: usize) -> Line {
        let rows = self.sums.rows();
        let Some(r) = rows.get(n) else { return Line::blank() };
        let (icon, mark, tip) = match r.same() {
            Some(true) => ("check", Mark::Usual, "The same on both sides"),
            Some(false) => ("warning", Mark::Problem, "Different"),
            None => ("shellship-file", Mark::Usual, ""),
        };
        let mut cells = vec![r.name.clone()];
        cells.extend(self.sums.places().iter().zip(&r.sums).filter(|(p, _)| p.is_some()).map(|(_, s)| s.text().to_string()));
        Line { cells, icon: icon.into(), mark, tip: tip.into(), ..Line::blank() }
    }

    fn set(self: Rc<Self>, id: &str, value: &str) {
        match id {
            "kind" => {
                if let Some(k) = Kind::ALL.into_iter().find(|k| k.label() == value) {
                    self.start(k);
                }
            }
            _ => {
                self.expected.replace(value.into());
            }
        }
        app().change(SHEETS);
    }
    fn typed(self: Rc<Self>, id: &str, value: &str) {
        self.set(id, value);
    }

    fn menu(self: Rc<Self>, lines: &[usize]) -> Vec<crate::menu::Item> {
        let Some(line) = lines.first().map(|n| self.line(*n)) else { return Vec::new() };
        let sums = line.cells.into_iter().skip(1).filter(|c| !c.is_empty()).collect::<Vec<_>>().join("\n");
        vec![crate::menu::Item::new("Copy", move || crate::files::copy_text(&sums))]
    }

    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "copy" => crate::files::copy_text(&self.sums.as_text()),
            _ => app().sheets.close_this(&self),
        }
    }
    fn closed(&self) {
        self.sums.stop();
    }
}
