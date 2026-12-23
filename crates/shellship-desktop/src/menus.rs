//! Menus: the bar's, those of the right button and the lists of choices. The
//! interface draws panels; what is open and where is known here.

use std::cell::RefCell;
use std::rc::Rc;

use slint::Color;

use crate::app::{MENUS, app};
use crate::models::model;
use crate::ui;

#[derive(Clone)]
pub enum What {
    Do(Rc<dyn Fn()>),
    Sub(Rc<dyn Fn() -> Vec<Item>>),
    Line,
    Heading,
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    pub keys: String,
    pub enabled: bool,
    /// It is chosen or not; None: it is not for choosing.
    pub on: Option<bool>,
    pub radio: bool,
    pub dot: Option<Color>,
    pub what: What,
}

impl Item {
    pub fn new(label: impl Into<String>, f: impl Fn() + 'static) -> Item {
        Item::with(label, What::Do(Rc::new(f)))
    }
    fn with(label: impl Into<String>, what: What) -> Item {
        Item { label: label.into(), keys: String::new(), enabled: true, on: None, radio: false, dot: None, what }
    }
    pub fn sub(label: impl Into<String>, f: impl Fn() -> Vec<Item> + 'static) -> Item {
        Item::with(label, What::Sub(Rc::new(f)))
    }
    #[must_use]
    pub fn line() -> Item {
        Item::with("", What::Line)
    }
    pub fn heading(label: impl Into<String>) -> Item {
        Item { enabled: false, ..Item::with(label, What::Heading) }
    }
    #[must_use]
    pub fn on(mut self, on: bool) -> Item {
        self.on = Some(on);
        self
    }
    #[must_use]
    pub fn radio(mut self, on: bool) -> Item {
        (self.on, self.radio) = (Some(on), true);
        self
    }
    #[must_use]
    pub fn when(mut self, enabled: bool) -> Item {
        self.enabled = enabled;
        self
    }
    #[must_use]
    pub fn dot(mut self, colour: Color) -> Item {
        self.dot = Some(colour);
        self
    }
    #[must_use]
    pub fn keys(mut self, keys: &str) -> Item {
        self.keys = self::keys(keys);
        self
    }
    fn usable(&self) -> bool {
        self.enabled && matches!(self.what, What::Do(_) | What::Sub(_))
    }
}

/// Keys as this system writes them.
#[must_use]
pub fn keys(k: &str) -> String {
    if cfg!(target_os = "macos") { k.replace("Ctrl+", "⌘").replace("Alt+", "⌥").replace("Shift+", "⇧").replace("Meta+", "⌃") } else { k.to_string() }
}

struct Level {
    items: Vec<Item>,
    /// Where it was asked for, and the other edge of what it belongs to.
    at: (f32, f32),
    other: (f32, f32),
    width: f32,
    /// Where the interface put it: x, y and width.
    place: (f32, f32, f32),
    current: Option<usize>,
}

#[derive(Default)]
pub struct Menus {
    levels: RefCell<Vec<Level>>,
    /// The pointer is on another entry than the one whose menu is open.
    away: slint::Timer,
}

/// The way to a menu beside an entry leads over its neighbours: so long they do not take its place.
const ON_THE_WAY: std::time::Duration = std::time::Duration::from_millis(250);

const ROW: f32 = 26.0;
const LINE: f32 = 9.0;
const EDGE: f32 = 6.0;

impl Level {
    /// Where the menu of entry `n` opens, and the other edges.
    fn beside(&self, n: usize) -> ((f32, f32), (f32, f32)) {
        let above: f32 = self.items[..n].iter().map(|i| if matches!(i.what, What::Line) { LINE } else { ROW }).sum();
        let (x, y, width) = self.place;
        ((x + width - 4.0, y + above), (x + 4.0, y + above + ROW + 2.0 * EDGE))
    }
}

impl Menus {
    /// At a place: of the pointer, or below something that begins `above` it.
    pub fn open(&self, items: Vec<Item>, at: (f32, f32), above: f32, width: f32) {
        if items.is_empty() {
            return self.close();
        }
        let current = if width > 0.0 { items.iter().position(|i| i.on == Some(true)) } else { None };
        self.away.stop();
        *self.levels.borrow_mut() = vec![Level { items, at, other: (at.0 + width, at.1 - above), width, place: (at.0, at.1, width), current }];
        app().change(MENUS);
    }

    pub fn close(&self) {
        app().bar_menu.set(-1);
        self.away.stop();
        if !self.levels.borrow().is_empty() {
            self.levels.borrow_mut().clear();
        }
        app().change(MENUS);
    }

    pub fn is_open(&self) -> bool {
        !self.levels.borrow().is_empty()
    }

    pub fn placed(&self, level: usize, x: f32, y: f32, width: f32) {
        let mut all = self.levels.borrow_mut();
        let Some(l) = all.get_mut(level) else { return };
        if std::mem::replace(&mut l.place, (x, y, width)) == (x, y, width) {
            return;
        }
        // The one beside it goes along.
        let to = l.current.map(|n| l.beside(n));
        if let (Some((at, other)), Some(next)) = (to, all.get_mut(level + 1)) {
            (next.at, next.other) = (at, other);
            app().change(MENUS);
        }
    }

    /// The pointer is on an entry.
    pub fn hover(&self, level: usize, n: usize) {
        self.away.stop();
        let (open, here) = {
            let all = self.levels.borrow();
            (all.len() > level + 1, all.get(level).is_some_and(|l| l.current == Some(n)))
        };
        if open && !here {
            self.away.start(slint::TimerMode::SingleShot, ON_THE_WAY, move || app().menus.go(level, n));
        } else {
            self.go(level, n);
        }
    }

    fn go(&self, level: usize, n: usize) {
        {
            let mut all = self.levels.borrow_mut();
            let Some(l) = all.get_mut(level) else { return };
            if l.current == Some(n) {
                return;
            }
            l.current = Some(n).filter(|n| l.items.get(*n).is_some_and(Item::usable));
            all.truncate(level + 1);
        }
        self.unfold(level, false);
        app().change(MENUS);
    }

    /// Open the menu of the current entry beside it.
    fn unfold(&self, level: usize, first: bool) -> bool {
        let next = {
            let all = self.levels.borrow();
            let Some(l) = all.get(level) else { return false };
            let Some((n, What::Sub(f))) = l.current.and_then(|n| l.items.get(n).filter(|i| i.usable()).map(|i| (n, &i.what))) else { return false };
            (f.clone(), l.beside(n))
        };
        let (at, other) = next.1;
        let items = next.0();
        let current = first.then(|| items.iter().position(Item::usable)).flatten();
        self.levels.borrow_mut().push(Level { items, at, other, width: 0.0, place: (at.0, at.1, 0.0), current });
        app().change(MENUS);
        true
    }

    pub fn pick(&self, level: usize, n: usize) {
        let what = self.levels.borrow().get(level).and_then(|l| l.items.get(n)).filter(|i| i.usable()).map(|i| i.what.clone());
        match what {
            Some(What::Do(f)) => {
                self.close();
                f();
            }
            Some(What::Sub(_)) => {
                self.away.stop();
                self.go(level, n);
            }
            _ => {}
        }
    }

    /// All keys are for the menu while one is open.
    pub fn key(&self, key: &str) {
        self.away.stop();
        let level = self.levels.borrow().len().saturating_sub(1);
        match key {
            "Down" => self.step(level, 1),
            "Up" => self.step(level, -1),
            "Right" => {
                if !self.unfold(level, true) && app().bar_menu.get() >= 0 {
                    crate::bars::beside(1);
                }
            }
            "Left" if level > 0 => {
                self.levels.borrow_mut().pop();
                app().change(MENUS);
            }
            "Left" if app().bar_menu.get() >= 0 => crate::bars::beside(-1),
            "Return" | "Space" => {
                let current = self.levels.borrow().get(level).and_then(|l| l.current);
                if let Some(n) = current
                    && !self.unfold(level, true)
                {
                    self.pick(level, n);
                }
            }
            "Escape" if level > 0 => {
                self.levels.borrow_mut().pop();
                app().change(MENUS);
            }
            "Escape" => self.close(),
            // A letter goes to the next entry that begins with it.
            k if k.chars().count() == 1 => {
                let mut all = self.levels.borrow_mut();
                let Some(l) = all.get_mut(level) else { return };
                let from = l.current.map_or(0, |n| n + 1);
                let len = l.items.len();
                let hit = (0..len).map(|i| (from + i) % len).find(|n| l.items[*n].usable() && l.items[*n].label.to_lowercase().starts_with(&k.to_lowercase()));
                if hit.is_some() {
                    l.current = hit;
                    app().change(MENUS);
                }
            }
            _ => {}
        }
    }

    fn step(&self, level: usize, by: isize) {
        let mut all = self.levels.borrow_mut();
        let Some(l) = all.get_mut(level) else { return };
        let len = l.items.len() as isize;
        let from = l.current.map_or(if by > 0 { -1 } else { len }, |n| n as isize);
        l.current = (1..=len).map(|i| (from + by * i).rem_euclid(len) as usize).find(|n| l.items[*n].usable());
        app().change(MENUS);
    }

    pub fn show(&self) -> Vec<ui::Menu> {
        let entry = |i: &Item, checkable: bool| ui::MenuEntry {
            label: i.label.as_str().into(),
            keys: i.keys.as_str().into(),
            line: matches!(i.what, What::Line),
            sub: matches!(i.what, What::Sub(_)),
            enabled: i.enabled,
            checkable,
            on: i.on == Some(true),
            radio: i.radio,
            dot: i.dot.is_some(),
            colour: i.dot.unwrap_or_default(),
            heading: matches!(i.what, What::Heading),
        };
        let level = |l: &Level| {
            let signs = l.items.iter().any(|i| i.on.is_some() || i.dot.is_some());
            ui::Menu { x: l.at.0, y: l.at.1, other_x: l.other.0, other_y: l.other.1, width: l.width, entries: model(l.items.iter().map(|i| entry(i, signs)).collect()), current: l.current.map_or(-1, |n| n as i32) }
        };
        self.levels.borrow().iter().map(level).collect()
    }
}
