//! The rows of a long list. They are made when they are asked for, and those that were are asked again when something
//! has changed: only a row that differs is drawn again.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

/// What has become of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    /// It is another one.
    Reset,
    /// From row `at` so many have gone, and then so many have come.
    Rows { at: usize, removed: usize, added: usize },
    /// This row is another one.
    Row(usize),
}

type Make<T> = Box<dyn Fn(usize) -> Option<T>>;

/// Rows that are kept to compare them. A list that was scrolled further says that all of them may differ.
const KEPT: usize = 400;

type Watcher = Rc<dyn Fn(Changed)>;

pub struct Rows<T> {
    count: Cell<usize>,
    make: Make<T>,
    /// Who draws them: one list in one window.
    watcher: RefCell<Option<Watcher>>,
    /// As they were given. None: another content was given to someone who only wanted to look, and this row is told again.
    given: RefCell<BTreeMap<usize, Option<T>>>,
    /// Some that were given are not kept.
    more: Cell<bool>,
}

impl<T: Clone + PartialEq + 'static> Rows<T> {
    pub(crate) fn new(make: impl Fn(usize) -> Option<T> + 'static) -> Rc<Rows<T>> {
        Rc::new(Rows { count: Cell::new(0), make: Box::new(make), watcher: RefCell::default(), given: RefCell::default(), more: Cell::new(false) })
    }

    pub fn len(&self) -> usize {
        self.count.get()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Row `n`, made now.
    pub fn get(&self, n: usize) -> Option<T> {
        let row = if n < self.count.get() { (self.make)(n)? } else { return None };
        let mut given = self.given.borrow_mut();
        if given.len() >= KEPT && !given.contains_key(&n) {
            given.clear();
            self.more.set(true);
        }
        given.entry(n).and_modify(|old| *old = old.take().filter(|old| *old == row)).or_insert_with(|| Some(row.clone()));
        Some(row)
    }

    /// Hear what changes. The last one who asks hears it.
    pub fn watch(&self, f: impl Fn(Changed) + 'static) {
        self.watcher.replace(Some(Rc::new(f)));
    }

    fn tell(&self, c: Changed) {
        let f = self.watcher.borrow().clone();
        if let Some(f) = f {
            f(c);
        }
    }

    /// There are other rows now.
    pub(crate) fn reset(&self, count: usize) {
        self.count.set(count);
        self.given.borrow_mut().clear();
        self.more.set(false);
        self.tell(Changed::Reset);
    }

    /// The rows may differ, and there can be more or fewer at the end.
    pub(crate) fn refresh(&self, count: usize) {
        let old = self.count.replace(count);
        if count < old {
            self.given.borrow_mut().split_off(&count);
        }
        if count != old {
            self.tell(Changed::Rows { at: old.min(count), removed: old.saturating_sub(count), added: count.saturating_sub(old) });
        }
        let kept: Vec<usize> = if self.more.replace(false) { (0..count.min(old)).collect() } else { self.given.borrow().keys().copied().collect() };
        kept.into_iter().for_each(|n| self.changed(n));
    }

    /// Row `n` may differ.
    pub(crate) fn changed(&self, n: usize) {
        if n >= self.count.get() {
            return;
        }
        let old = self.given.borrow().get(&n).cloned();
        let same = match old {
            Some(Some(old)) => (self.make)(n).is_some_and(|new| new == old),
            Some(None) => false,
            // Nobody has it, unless there were too many to keep.
            None => false,
        };
        if !same {
            self.given.borrow_mut().remove(&n);
            self.tell(Changed::Row(n));
        }
    }
}

/// The same list, whatever is in it: what changes there is told by [`Changed`].
impl<T> PartialEq for Rows<T> {
    fn eq(&self, other: &Rows<T>) -> bool {
        std::ptr::eq(self, other)
    }
}

impl<T> std::fmt::Debug for Rows<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} rows", self.count.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_is_told() {
        let all: Rc<RefCell<Vec<i32>>> = Rc::new(RefCell::new(vec![1, 2, 3]));
        let (a, told): (_, Rc<RefCell<Vec<Changed>>>) = (all.clone(), Rc::default());
        let rows = Rows::new(move |n| a.borrow().get(n).copied());
        let t = told.clone();
        rows.watch(move |c| t.borrow_mut().push(c));
        rows.reset(3);
        assert_eq!(told.take(), [Changed::Reset]);
        assert_eq!((0..4).filter_map(|n| rows.get(n)).collect::<Vec<_>>(), [1, 2, 3]);
        all.replace(vec![1, 5, 3, 4]);
        rows.refresh(4);
        assert_eq!(told.take(), [Changed::Rows { at: 3, removed: 0, added: 1 }, Changed::Row(1)]);
        // Row 1 is told once: whoever draws it has not asked for it again.
        rows.refresh(4);
        assert_eq!(told.take(), []);
        // Someone looked at a row before it was told.
        rows.get(1);
        all.borrow_mut()[1] = 6;
        rows.get(1);
        rows.refresh(2);
        assert_eq!(told.take(), [Changed::Rows { at: 2, removed: 2, added: 0 }, Changed::Row(1)]);
        rows.changed(7);
        assert_eq!(told.take(), []);
    }

    #[test]
    fn a_long_list() {
        let rows = Rows::new(Some);
        rows.reset(1000);
        (0..1000).for_each(|n| assert_eq!(rows.get(n), Some(n)));
        assert!(rows.given.borrow().len() <= KEPT);
        let told: Rc<Cell<usize>> = Rc::default();
        let t = told.clone();
        rows.watch(move |_| t.set(t.get() + 1));
        rows.refresh(1000);
        // Those that are still kept have not changed.
        assert_eq!(told.replace(0), 800);
        rows.refresh(1000);
        assert_eq!(told.get(), 0);
    }
}
