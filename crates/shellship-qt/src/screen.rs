//! `shellship_ui::Screen`: every part goes to C++ as it is.

use std::path::Path;
use std::rc::Rc;

use shellship_ui::draw::{Bars, Bottom, Drag, Layout, Pane, Place, Sheet, Spot, Summary, Theme};
use shellship_ui::menu::MenuRequest;
use shellship_ui::screen::{ListText, Metrics, Screen};

use crate::bridge::{self, Give, Hold, List, Text};
use crate::{host, menus};

pub struct Window;

impl Screen for Window {
    fn layout(&self, l: &Layout) {
        (host().layout)(&l.give(&Hold::default()));
    }
    fn pane(&self, n: usize, p: &Pane, s: &Spot) {
        let h = Hold::default();
        (host().pane)(n, &p.give(&h), &s.give(&h));
    }
    fn tools(&self, b: &Bars) {
        let h = Hold::default();
        (host().tools)(&b.give(&h));
        let all: Vec<_> = shellship_ui::actions().iter().map(|a| bridge::Action { id: Text::new(a.id.as_bytes()), label: Text::new(a.label.as_bytes()), enabled: a.enabled, on: a.on.give(&h) }).collect();
        (host().actions)(List::new(&all));
    }
    fn places(&self, all: &[Place]) {
        let h = Hold::default();
        let all: Vec<_> = all.iter().map(|p| p.give(&h)).collect();
        (host().places)(List::new(&all));
    }
    fn bottom(&self, b: &Bottom) {
        let h = Hold::default();
        (host().bottom)(&b.give(&h));
    }
    fn summary(&self, s: &Summary) {
        (host().summary)(&s.give(&Hold::default()));
    }
    fn sheets(&self, all: &[Rc<Sheet>]) {
        let h = Hold::default();
        let all: Vec<_> = all.iter().map(|s| s.give(&h)).collect();
        (host().sheets)(List::new(&all));
    }
    fn theme(&self, t: &Theme) {
        (host().theme)(&t.give(&Hold::default()));
    }
    fn caption(&self, text: &str) {
        (host().caption)(Text::new(text.as_bytes()));
    }
    fn toast(&self, text: &str) {
        (host().toast)(Text::new(text.as_bytes()));
    }
    fn focus(&self) {
        (host().focus)();
    }
    /// Qt drags by itself.
    fn drag(&self, _: Option<&Drag>) {}

    fn menu(&self, m: MenuRequest) {
        (host().menu)(bridge::MenuRequest { items: menus::source(&m.items), at: bridge::At { x: m.at.0, y: m.at.1 }, above: m.above, width: m.width });
    }
    fn close_menus(&self) {
        (host().close_menus)();
    }
    fn open_menu_bar(&self) {
        (host().open_menu_bar)();
    }

    fn redraw(&self) {
        (host().redraw)();
    }
    fn attention(&self, text: &str) {
        (host().attention)(Text::new(text.as_bytes()));
    }
    fn quit(&self) {
        (host().quit)();
    }

    fn metrics(&self) -> Metrics {
        let m = (host().metrics)();
        Metrics { character: m.character, line: m.line, letter: m.letter, unit: m.unit, bar: m.bar, head: m.head, cell: m.cell, name: m.name, dot: m.dot, tile: m.tile, title: m.title }
    }
    fn text_width(&self, text: &str, of: ListText) -> f32 {
        let of = match of { ListText::Cell => bridge::ListText::Cell, ListText::Mono => bridge::ListText::Mono, ListText::Title => bridge::ListText::Title };
        (host().text_width)(Text::new(text.as_bytes()), of)
    }
    fn room(&self) -> (f32, f32) {
        (host().room)().into()
    }
    fn sheet_room(&self) -> (f32, f32) {
        (host().sheet_room)().into()
    }
    fn area(&self) -> (f32, f32, f32, f32) {
        let a = (host().area)();
        (a.x, a.y, a.width, a.height)
    }
    fn is_maximized(&self) -> bool {
        (host().is_maximized)()
    }
    fn is_mac(&self) -> bool {
        false
    }
    fn can_draw(&self, file: &Path) -> bool {
        (host().can_draw)(Text::new(file.as_os_str().as_encoded_bytes()))
    }
}
