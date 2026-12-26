//! The sums of the selected files beside those of the files with the same names
//! in the other pane.

use std::cell::RefCell;
use std::rc::Rc;

use shellship_model::checksums::{Kind, Sheet as Sums};

use crate::app::{SHEETS, app};
use crate::draw::{Form, Mark};
use crate::{Front, front, qt};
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

/// GTK has the sums below the names, so that they are never cut; the others have columns for them.
fn below_names() -> bool {
    front() == Front::Gtk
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
        let places = self.sums.places();
        let mut columns = vec![col("Name", 1.0)];
        columns.extend(places.iter().flatten().map(|p| Col { title: p.clone(), part: 2.0, mono: true, ..Col::default() }));
        let kinds = Kind::ALL.iter().map(|k| (k.label().to_string(), k.label().to_string())).collect();
        let answer = self.sums.compare(&self.expected.borrow());
        // A form with the names of the fields beside them, what they say below the table, and a column for the result.
        if qt() {
            // As wide as 26 characters; the sums get the rest.
            let two = places.iter().all(Option::is_some);
            columns[0].part = if two { 0.65 } else { 0.7 };
            if two {
                columns.push(Col { icon: true, ..col("Result", 0.0) });
            }
            let mut below = vec![
                Row::new(RowKind::Note, "status", "").value(self.sums.status()),
                Row { mono: true, ..Row::new(RowKind::Line, "expected", "Sum to compare with").hint("Paste a sum to compare with").value(self.expected.borrow().as_str()) },
                Row::new(RowKind::Note, "answer", "").value(answer),
            ];
            below.retain(|r| r.kind != RowKind::Note || !r.value.is_empty());
            return View {
                title: self.sums.title(),
                form: Some(Form::Fields),
                rows: vec![Row::new(RowKind::Choice, "kind", "&Checksum").choices(kinds).value(self.sums.kind().label())],
                below,
                columns,
                count: self.sums.rows().len(),
                zebra: true,
                left: vec![btn("sum", "Copy Sum").pictured("edit-copy"), btn("copy", "Copy All").pictured("edit-copy")],
                right: vec![btn("close", "Close")],
                ..View::default()
            };
        }
        let v = View {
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
        };
        if !below_names() {
            return v;
        }
        let mut v = View { columns: vec![Col { mono: true, ..col("", 1.0) }], tall: true, right: v.left, left: Vec::new(), ..v };
        v.rows[0].title.clear();
        if let [Some(a), Some(b)] = &places {
            v.heading = format!("First: {a}\nSecond: {b}");
        }
        v
    }

    fn line(&self, n: usize) -> Line {
        let rows = self.sums.rows();
        let Some(r) = rows.get(n) else { return Line::blank() };
        let (icon, mark, tip) = match r.same() {
            Some(true) => ("check", Mark::Usual, "The same on both sides"),
            Some(false) => ("warning", Mark::Problem, "Different"),
            None => ("shellship-file", Mark::Usual, ""),
        };
        let places = self.sums.places();
        let sums = places.iter().zip(&r.sums).filter(|(p, _)| p.is_some()).map(|(_, s)| s.text().to_string());
        if below_names() {
            let sums = sums.filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
            let icon = if icon == "shellship-file" { "text-x-generic-symbolic" } else { icon };
            return Line { cells: vec![r.name.clone()], detail: sums, icon: icon.into(), mark, tip: tip.into(), ..Line::blank() };
        }
        let mut cells: Vec<_> = std::iter::once(r.name.clone()).chain(sums).collect();
        // It says it in words.
        if qt() {
            let (word, icon) = r.same().map_or(("", ""), |same| if same { ("Same", "emblem-ok-symbolic") } else { ("Different", "data-warning") });
            cells.push(word.into());
            return Line { cells, icon: icon.into(), ..Line::blank() };
        }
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
        let sums = line.cells.into_iter().skip(1).chain([line.detail]).filter(|c| !c.is_empty()).collect::<Vec<_>>().join("\n");
        vec![crate::menu::Item::new("Copy", move || crate::files::copy_text(&sums))]
    }

    fn button(self: Rc<Self>, id: &str, _at: At) {
        match id {
            "sum" => {
                let rows = self.sums.rows();
                let line = app().sheets.of(&self).and_then(|o| o.chosen().first().copied()).unwrap_or(0);
                if let Some(s) = rows.get(line).and_then(|r| r.sums.first()) {
                    crate::files::copy_text(s.text());
                }
            }
            "copy" => crate::files::copy_text(&self.sums.as_text()),
            _ => app().sheets.close_this(&self),
        }
    }
    fn closed(&self) {
        self.sums.stop();
    }
}
