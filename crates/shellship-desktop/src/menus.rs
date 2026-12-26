//! Menus: the bar's, those of the right button and the lists of choices. The
//! interface draws panels; what is open and where is known here.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use shellship_ui::Screen;
use shellship_ui::menu::{self, GroupStyle, Item, MenuRequest, Source, What};
use slint::{Model, ModelRc, VecModel};

use crate::models::{model, reuse};
use crate::screen::{colour, window};
use crate::ui;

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

pub struct Menus {
    levels: RefCell<Vec<Level>>,
    /// The menu of the bar that is open, or -1.
    bar: Cell<i32>,
    /// Something else has to be shown.
    changed: Cell<bool>,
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

fn height(i: &Item) -> f32 {
    match i.what {
        What::Line => LINE,
        What::Gap => GAP,
        What::Do(_) | What::Sub(_) | What::Heading => ROW,
    }
}

/// Does the way from `a` over `b` lead to the menu that is there and so high?
fn is_ahead((x, y, width): (f32, f32, f32), height: f32, a: (f32, f32), b: (f32, f32)) -> bool {
    let edge = if a.0 < x { x } else { x + width };
    let part = (b.0 - a.0) / (edge - a.0);
    // Where that line meets the edge, with a little room above and below.
    part > 0.0 && (y - ROW..y + height + ROW).contains(&(a.1 + (b.1 - a.1) / part))
}

impl Level {
    fn above(&self, n: usize) -> f32 {
        self.items[..n].iter().map(height).sum()
    }

    /// Where the menu of entry `n` opens, and the other edges.
    fn beside(&self, n: usize) -> ((f32, f32), (f32, f32)) {
        let above = self.above(n);
        let (x, y, width) = self.place;
        ((x + width - 4.0, y + above), (x + 4.0, y + above + ROW + 2.0 * EDGE))
    }

    /// Does the way from `a` over `b` lead to this menu?
    fn is_ahead(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        is_ahead(self.place, 2.0 * EDGE + self.above(self.items.len()), a, b)
    }
}

impl Default for Menus {
    fn default() -> Menus {
        Menus {
            levels: RefCell::default(),
            bar: Cell::new(-1),
            changed: Cell::new(false),
            away: slint::Timer::default(),
            last_id: Cell::new(0),
            from: Cell::default(),
            towards: Cell::new(0),
            shown: Rc::default(),
        }
    }
}

impl Menus {
    fn change(&self) {
        self.changed.set(true);
        window().redraw();
    }

    pub fn open(&self, m: MenuRequest) {
        self.show_first((m.items)(), m.live.then_some(m.items), m.at, m.above, m.width);
    }

    /// The menu bar, from the keyboard.
    pub fn enter_bar(&self) {
        self.bar.set(0);
        self.change();
    }

    /// The title of menu `n` of the bar was pressed, or the pointer goes over it while one is open.
    pub fn title(&self, n: i32, x: f32, y: f32, click: bool) {
        if self.is_open() && self.bar.get() == n {
            if click {
                self.close();
            }
            return;
        }
        if let Some((_, items)) = usize::try_from(n).ok().and_then(|n| menu::bar().into_iter().nth(n)) {
            self.bar.set(n);
            self.show_first(items(), Some(items), (x, y), 0.0, 0.0);
        }
    }

    /// The interface opens the menu of the title beside this one.
    fn beside(&self, step: i32) {
        let n = (self.bar.get() + step).rem_euclid(menu::bar().len() as i32);
        self.close();
        self.bar.set(n);
    }

    fn show_first(&self, items: Vec<Item>, source: Option<Source>, at: (f32, f32), above: f32, width: f32) {
        if items.is_empty() {
            return self.close();
        }
        let current = if width > 0.0 { items.iter().position(|i| i.on == Some(true)) } else { None };
        self.away.stop();
        *self.levels.borrow_mut() = vec![Level { id: self.new_id(), items, source, old: Cell::new(false), at, other: (at.0 + width, at.1 - above), width, place: (at.0, at.1, width), current }];
        self.change();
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
        self.bar.set(-1);
        self.away.stop();
        if !self.levels.borrow().is_empty() {
            self.levels.borrow_mut().clear();
        }
        self.change();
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
            self.change();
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
            self.away.start(slint::TimerMode::SingleShot, ON_THE_WAY, move || window().menus.go(level, n));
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
        self.change();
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
        self.change();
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
            Some(What::Line | What::Gap | What::Heading) | None => {}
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
        self.change();
    }

    /// All keys are for the menu while one is open.
    pub fn key(&self, key: &str) {
        self.away.stop();
        let level = self.levels.borrow().len().saturating_sub(1);
        match key {
            "Down" => self.step(level, 1),
            "Up" => self.step(level, -1),
            "Right" => {
                if !self.unfold(level, true) && self.bar.get() >= 0 {
                    self.beside(1);
                }
            }
            "Left" if level > 0 => {
                self.levels.borrow_mut().pop();
                self.change();
            }
            "Left" if self.bar.get() >= 0 => self.beside(-1),
            "Return" | "Space" => {
                let current = self.levels.borrow().get(level).and_then(|l| l.current);
                if let Some(n) = current
                    && !self.unfold(level, true)
                {
                    self.pick(level, n);
                }
            }
            "F2" | "Del" => {
                let current = self.levels.borrow().get(level).and_then(|l| l.current);
                if let Some(n) = current {
                    self.press(level, n, if key == "F2" { "edit" } else { "remove" });
                }
            }
            "Escape" if level > 0 => {
                self.levels.borrow_mut().pop();
                self.change();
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
                    self.change();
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
        self.change();
    }

    /// What the interface has becomes what is open. A menu that stays keeps its panel, because to make a new one for each
    /// movement of the pointer takes longer than the time until the next one.
    /// False: nothing has changed.
    pub fn show(&self, ui: &ui::AppWindow) -> bool {
        if !self.changed.replace(false) {
            return false;
        }
        ui.set_menu_open(self.bar.get());
        let shown = &self.shown;
        let entry = |i: &Item, checkable: bool| ui::MenuEntry {
            label: i.label.as_str().into(),
            keys: i.keys.as_str().into(),
            line: matches!(i.what, What::Line | What::Gap),
            gap: matches!(i.what, What::Gap),
            group: i.group.map_or("", |g| match g.style { GroupStyle::Shaded => "shaded", GroupStyle::Tree => "tree", GroupStyle::Blocks => "blocks" }).into(),
            first: i.group.is_some_and(|g| g.first),
            last: i.group.is_some_and(|g| g.last),
            sub: matches!(i.what, What::Sub(_)),
            enabled: i.enabled,
            checkable,
            on: i.on == Some(true),
            radio: i.radio,
            dot: i.dot.is_some(),
            colour: colour(i.dot),
            heading: matches!(i.what, What::Heading),
            edits: i.edits.is_some(),
            pins: i.pin.is_some(),
            pinned: i.pin.as_ref().is_some_and(|p| p.0),
            icon: i.picture.as_ref().map_or("", |p| p.0.as_str()).into(),
            tinted: i.picture.as_ref().is_some_and(|p| p.1.is_some()),
            tint: colour(i.picture.as_ref().and_then(|p| p.1)),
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
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_to_the_menu_beside() {
        // Five entries, at the right and at the left.
        let height = 2.0 * EDGE + 5.0 * ROW;
        let (right, left) = ((200.0, 100.0, 150.0), (-150.0, 100.0, 150.0));
        assert!(is_ahead(right, height, (100.0, 110.0), (110.0, 116.0)) && is_ahead(left, height, (100.0, 110.0), (90.0, 116.0)));
        for to in [(100.0, 116.0), (90.0, 112.0), (101.0, 120.0), (104.0, 90.0)] {
            assert!(!is_ahead(right, height, (100.0, 110.0), to), "{to:?}");
        }
    }
}
