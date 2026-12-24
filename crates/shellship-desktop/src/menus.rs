//! Menus: the bar's, those of the right button and the lists of choices. The
//! interface draws panels; what is open and where is known here.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{Color, Model, ModelRc, VecModel};

use crate::app::{MENUS, app};
use crate::models::{model, reuse};
use crate::ui;

#[derive(Clone)]
pub enum What {
    Do(Rc<dyn Fn()>),
    Sub(Rc<dyn Fn() -> Vec<Item>>),
    Line,
    /// Room between two groups.
    Gap,
    Heading,
}

/// The place of an entry in its group, and how the group is shown (`sites::GROUP_STYLES`).
#[derive(Clone, Copy)]
pub struct Group {
    pub style: &'static str,
    pub first: bool,
    pub last: bool,
}

/// The entries with each heading and what follows it as a group.
#[must_use]
pub fn in_groups(items: Vec<Item>, style: &'static str) -> Vec<Item> {
    let mut all: Vec<Item> = Vec::new();
    let mut named = false;
    let ends: Vec<bool> = (0..items.len()).map(|n| items.get(n + 1).is_none_or(Item::is_heading)).collect();
    for (n, (mut i, last)) in items.into_iter().zip(ends).enumerate() {
        let first = n == 0 || i.is_heading();
        named |= i.is_heading();
        if first && n > 0 {
            all.push(Item::with("", What::Gap));
        }
        // Those without a group are only a block of their own.
        i.group = (named || style == "blocks").then_some(Group { style, first, last });
        all.push(i);
    }
    all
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
    /// A picture in front of it, and its colour if that is not the usual one.
    pub picture: Option<(String, Option<Color>)>,
    pub what: What,
    pub edits: Option<Edits>,
    pub pin: Option<Pin>,
    pub group: Option<Group>,
}

/// An entry that can be pinned: whether it is, and the way to change that.
#[derive(Clone)]
pub struct Pin(pub bool, pub Rc<dyn Fn()>);

/// The buttons of an entry that can be edited and removed.
#[derive(Clone)]
pub struct Edits {
    pub edit: Rc<dyn Fn()>,
    pub remove: Rc<dyn Fn()>,
}

impl Item {
    pub fn new(label: impl Into<String>, f: impl Fn() + 'static) -> Item {
        Item::with(label, What::Do(Rc::new(f)))
    }
    fn with(label: impl Into<String>, what: What) -> Item {
        Item { label: label.into(), keys: String::new(), enabled: true, on: None, radio: false, dot: None, picture: None, what, edits: None, pin: None, group: None }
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
    pub fn picture(mut self, icon: &str, colour: Option<Color>) -> Item {
        self.picture = Some((icon.into(), colour));
        self
    }
    #[must_use]
    pub fn edits(mut self, edit: impl Fn() + 'static, remove: impl Fn() + 'static) -> Item {
        self.edits = Some(Edits { edit: Rc::new(edit), remove: Rc::new(remove) });
        self
    }
    #[must_use]
    pub fn pin(mut self, on: bool, change: impl Fn() + 'static) -> Item {
        self.pin = Some(Pin(on, Rc::new(change)));
        self
    }
    #[must_use]
    pub fn keys(mut self, keys: &str) -> Item {
        self.keys = self::keys(keys);
        self
    }
    fn height(&self) -> f32 {
        match self.what {
            What::Line => LINE,
            What::Gap => GAP,
            _ => ROW,
        }
    }
    fn is_heading(&self) -> bool {
        matches!(self.what, What::Heading)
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

type Source = Rc<dyn Fn() -> Vec<Item>>;

struct Level {
    /// Another one for each menu that opens.
    id: i32,
    items: Vec<Item>,
    /// Gives the entries again after one was changed in the menu.
    source: Option<Source>,
    /// The interface has the entries from before.
    old: Cell<bool>,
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
    last_id: Cell<i32>,
    /// Where the pointer was before, and the entry on its way to the open menu.
    from: Cell<(f32, f32)>,
    towards: Cell<usize>,
    /// What the interface shows.
    shown: Rc<VecModel<ui::Menu>>,
}

/// The way to a menu beside an entry leads over its neighbours. They take its place when the pointer goes elsewhere, or
/// rests on one of them for so long.
const ON_THE_WAY: std::time::Duration = std::time::Duration::from_millis(250);

const ROW: f32 = 24.0;
const LINE: f32 = 9.0;
const GAP: f32 = 6.0;
const EDGE: f32 = 6.0;

impl Level {
    fn above(&self, n: usize) -> f32 {
        self.items[..n].iter().map(Item::height).sum()
    }

    /// Where the menu of entry `n` opens, and the other edges.
    fn beside(&self, n: usize) -> ((f32, f32), (f32, f32)) {
        let above = self.above(n);
        let (x, y, width) = self.place;
        ((x + width - 4.0, y + above), (x + 4.0, y + above + ROW + 2.0 * EDGE))
    }

    /// Does the way from `a` over `b` lead to this menu?
    fn is_ahead(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        let (x, y, width) = self.place;
        let height = 2.0 * EDGE + self.items.iter().map(Item::height).sum::<f32>();
        let edge = if a.0 < x { x } else { x + width };
        let part = (b.0 - a.0) / (edge - a.0);
        // Where that line meets the edge, with a little room above and below.
        part > 0.0 && (y - ROW..y + height + ROW).contains(&(a.1 + (b.1 - a.1) / part))
    }
}

impl Menus {
    /// At a place: of the pointer, or below something that begins `above` it.
    pub fn open(&self, items: Vec<Item>, at: (f32, f32), above: f32, width: f32) {
        self.show_first(items, None, at, above, width);
    }

    /// One whose entries can change while it is open.
    pub fn open_live(&self, source: impl Fn() -> Vec<Item> + 'static, at: (f32, f32), above: f32) {
        self.show_first(source(), Some(Rc::new(source)), at, above, 0.0);
    }

    fn show_first(&self, items: Vec<Item>, source: Option<Source>, at: (f32, f32), above: f32, width: f32) {
        if items.is_empty() {
            return self.close();
        }
        let current = if width > 0.0 { items.iter().position(|i| i.on == Some(true)) } else { None };
        self.away.stop();
        *self.levels.borrow_mut() = vec![Level { id: self.new_id(), items, source, old: Cell::new(false), at, other: (at.0 + width, at.1 - above), width, place: (at.0, at.1, width), current }];
        app().change(MENUS);
    }

    /// For the interface, once.
    pub fn model(&self) -> ModelRc<ui::Menu> {
        self.shown.clone().into()
    }

    fn new_id(&self) -> i32 {
        self.last_id.set(self.last_id.get().wrapping_add(1));
        self.last_id.get()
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

    /// Of the first menu: its place and width.
    pub fn place(&self) -> (f32, f32, f32) {
        self.levels.borrow().first().map_or((0.0, 0.0, 0.0), |l| l.place)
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

    /// The pointer is on an entry, or moves there.
    pub fn hover(&self, level: usize, n: usize, at: (f32, f32)) {
        let from = self.from.get();
        let far = (at.0 - from.0).hypot(at.1 - from.1) > 3.0;
        if far {
            self.from.set(at);
        }
        let on_the_way = {
            let all = self.levels.borrow();
            if all.get(level).is_none_or(|l| l.current == Some(n)) {
                self.away.stop();
                return;
            }
            all.get(level + 1).is_some_and(|next| if far { next.is_ahead(from, at) } else { self.away.running() })
        };
        if !on_the_way {
            self.away.stop();
            self.go(level, n);
        } else if far || !self.away.running() || self.towards.get() != n {
            // It does not rest while it moves, however slowly.
            self.towards.set(n);
            self.away.start(slint::TimerMode::SingleShot, ON_THE_WAY, move || app().menus.go(level, n));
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
        self.levels.borrow_mut().push(Level { id: self.new_id(), items, source: Some(next.0), old: Cell::new(false), at, other, width: 0.0, place: (at.0, at.1, 0.0), current });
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

    /// The button "edit", "remove" or "pin" of an entry. The last two leave the menu open.
    pub fn press(&self, level: usize, n: usize, what: &str) {
        let Some(i) = self.levels.borrow().get(level).and_then(|l| l.items.get(n)).cloned() else { return };
        match (what, i.edits, i.pin) {
            ("edit", Some(e), _) => {
                self.close();
                (e.edit)();
            }
            ("remove", Some(e), _) => {
                (e.remove)();
                self.again();
            }
            ("pin", _, Some(p)) => {
                (p.1)();
                self.again();
            }
            _ => {}
        }
    }

    /// The open menus with their entries as they are now.
    fn again(&self) {
        let sources: Vec<Option<Source>> = self.levels.borrow().iter().map(|l| l.source.clone()).collect();
        let items: Vec<Option<Vec<Item>>> = sources.into_iter().map(|s| s.map(|s| s())).collect();
        let mut all = self.levels.borrow_mut();
        let mut open = all.len();
        for (n, items) in items.into_iter().enumerate() {
            let next = {
                let l = &mut all[n];
                let Some(items) = items else { continue };
                // The current entry stays the same one. One that has gone leaves its place to the next.
                let was = l.current.map(|c| (c, l.items[c].label.clone()));
                l.items = items;
                l.old.set(true);
                l.current = was.and_then(|(c, label)| l.items.iter().position(|i| i.label == label && i.usable()).or((c < l.items.len() && l.items[c].usable()).then_some(c)));
                l.current.filter(|c| matches!(l.items[*c].what, What::Sub(_))).map(|c| l.beside(c))
            };
            match (next, all.get_mut(n + 1)) {
                (Some((at, other)), Some(l)) => (l.at, l.other) = (at, other),
                (None, Some(_)) => open = open.min(n + 1),
                _ => {}
            }
        }
        all.truncate(open);
        drop(all);
        app().change(MENUS);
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
            "F2" | "Delete" => {
                let current = self.levels.borrow().get(level).and_then(|l| l.current);
                if let Some(n) = current {
                    self.press(level, n, if key == "F2" { "edit" } else { "remove" });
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

    /// What the interface has becomes what is open. A menu that stays keeps its panel, because to make a new one for each
    /// movement of the pointer takes longer than the time until the next one.
    pub fn show(&self) {
        let shown = &self.shown;
        let entry = |i: &Item, checkable: bool| ui::MenuEntry {
            label: i.label.as_str().into(),
            keys: i.keys.as_str().into(),
            line: matches!(i.what, What::Line | What::Gap),
            gap: matches!(i.what, What::Gap),
            group: i.group.map_or("", |g| g.style).into(),
            first: i.group.is_some_and(|g| g.first),
            last: i.group.is_some_and(|g| g.last),
            sub: matches!(i.what, What::Sub(_)),
            enabled: i.enabled,
            checkable,
            on: i.on == Some(true),
            radio: i.radio,
            dot: i.dot.is_some(),
            colour: i.dot.unwrap_or_default(),
            heading: matches!(i.what, What::Heading),
            edits: i.edits.is_some(),
            pins: i.pin.is_some(),
            pinned: i.pin.as_ref().is_some_and(|p| p.0),
            icon: i.picture.as_ref().map_or("", |p| p.0.as_str()).into(),
            tinted: i.picture.as_ref().is_some_and(|p| p.1.is_some()),
            tint: i.picture.as_ref().and_then(|p| p.1).unwrap_or_default(),
        };
        let levels = self.levels.borrow();
        for n in (levels.len()..shown.row_count()).rev() {
            shown.remove(n);
        }
        for (n, l) in levels.iter().enumerate() {
            let old = shown.row_data(n);
            let stays = old.as_ref().is_some_and(|m| m.id == l.id);
            // Only the entries that differ are drawn again.
            let current = reuse(old.as_ref().filter(|_| stays).map(|m| &m.current), (0..l.items.len()).map(|n| l.current == Some(n)).collect());
            let seen = old.as_ref().filter(|_| stays).map_or_else(|| model(vec![-1.0]), |m| m.seen.clone());
            let entries = match old {
                Some(m) if stays => {
                    // In the same panel, so that it stays where it was scrolled to.
                    if l.old.take()
                        && let Some(rows) = m.entries.as_any().downcast_ref::<VecModel<ui::MenuEntry>>()
                    {
                        let signs = rows.row_data(0).is_some_and(|e| e.checkable);
                        let new: Vec<_> = l.items.iter().map(|i| entry(i, signs)).collect();
                        while rows.row_count() > new.len() {
                            rows.remove(rows.row_count() - 1);
                        }
                        for (n, e) in new.into_iter().enumerate() {
                            match rows.row_data(n) {
                                Some(old) if old == e => {}
                                Some(_) => rows.set_row_data(n, e),
                                None => rows.push(e),
                            }
                        }
                    }
                    m.entries
                }
                _ => {
                    let signs = l.items.iter().any(|i| i.on.is_some() || i.dot.is_some());
                    model(l.items.iter().map(|i| entry(i, signs)).collect())
                }
            };
            let y = l.current.map_or(-1.0, |n| l.above(n));
            if seen.row_data(0) != Some(y) {
                seen.set_row_data(0, y);
            }
            let new = ui::Menu { id: l.id, x: l.at.0, y: l.at.1, other_x: l.other.0, other_y: l.other.1, width: l.width, entries, current, seen };
            if stays {
                if shown.row_data(n).as_ref() != Some(&new) {
                    shown.set_row_data(n, new);
                }
            } else {
                if n < shown.row_count() {
                    shown.remove(n);
                }
                shown.insert(n, new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups() {
        let items = || vec![Item::new("a", || {}), Item::heading("Work"), Item::new("b", || {}), Item::new("c", || {}), Item::heading("Home"), Item::new("d", || {})];
        let text = |style| {
            let one = |i: Item| match i.what {
                What::Gap => "-".to_string(),
                _ => format!("{}{}", i.label, i.group.map_or("", |g| match (g.first, g.last) { (true, true) => "()", (true, _) => "(", (_, true) => ")", _ => "|" })),
            };
            in_groups(items(), style).into_iter().map(one).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(text("tree"), "a - Work( b| c) - Home( d)");
        assert_eq!(text("blocks"), "a() - Work( b| c) - Home( d)");
        assert!(in_groups(Vec::new(), "tree").is_empty());
    }

    #[test]
    fn the_way_to_the_menu_beside() {
        let items = vec![Item::new("a", || {}); 5];
        let l = |x: f32| Level { id: 1, items: items.clone(), source: None, old: Cell::new(false), at: (0.0, 0.0), other: (0.0, 0.0), width: 0.0, place: (x, 100.0, 150.0), current: None };
        let (right, left) = (l(200.0), l(-150.0));
        assert!(right.is_ahead((100.0, 110.0), (110.0, 116.0)) && left.is_ahead((100.0, 110.0), (90.0, 116.0)));
        for to in [(100.0, 116.0), (90.0, 112.0), (101.0, 120.0), (104.0, 90.0)] {
            assert!(!right.is_ahead((100.0, 110.0), to), "{to:?}");
        }
    }
}
