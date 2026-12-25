//! Models that are changed in place, so that what the user is in the middle of (a field, a scrolled list) stays.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use shellship_ui::draw::{Changed, Rows};
use slint::{Model, ModelNotify, ModelRc, ModelTracker, VecModel};

/// Make `model` equal to `new`.
pub fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: Vec<T>) {
    let old = model.row_count();
    let count = new.len();
    for (i, v) in new.into_iter().enumerate() {
        if i >= old {
            model.push(v);
        } else if model.row_data(i).as_ref() != Some(&v) {
            model.set_row_data(i, v);
        }
    }
    for i in (count..old).rev() {
        model.remove(i);
    }
}

/// A model for a list inside a row: the old one with the new content.
pub fn reuse<T: Clone + PartialEq + 'static>(old: Option<&ModelRc<T>>, new: Vec<T>) -> ModelRc<T> {
    if let Some(m) = old
        && let Some(v) = m.as_any().downcast_ref::<VecModel<T>>()
    {
        sync(v, new);
        return m.clone();
    }
    model(new)
}

/// The old model if it has just this content: what shows it is then not drawn again.
pub fn keep<T: Clone + PartialEq + 'static>(old: Option<&ModelRc<T>>, new: Vec<T>) -> ModelRc<T> {
    match old {
        Some(m) if m.row_count() == new.len() && m.iter().zip(&new).all(|(a, b)| a == *b) => m.clone(),
        _ => model(new),
    }
}

pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// So many rows are kept for their models. A list can be long.
const KEPT: usize = 400;

/// A long list: each row is made when it is shown.
pub struct List<T, U> {
    rows: Rc<Rows<T>>,
    /// A row of the interface, from the one before in its place: what is in both is not drawn again.
    make: fn(&T, Option<&U>) -> U,
    made: RefCell<BTreeMap<usize, U>>,
    notify: ModelNotify,
}

impl<T: Clone + PartialEq + 'static, U: Clone + 'static> List<T, U> {
    /// The model of these rows, which is `old` if that shows them already.
    pub fn of(old: &ModelRc<U>, rows: &Rc<Rows<T>>, make: fn(&T, Option<&U>) -> U) -> ModelRc<U> {
        if old.as_any().downcast_ref::<List<T, U>>().is_some_and(|l| Rc::ptr_eq(&l.rows, rows)) {
            return old.clone();
        }
        let list = Rc::new(List { rows: rows.clone(), make, made: RefCell::default(), notify: ModelNotify::default() });
        let weak = Rc::downgrade(&list);
        rows.watch(move |c| {
            let Some(l) = weak.upgrade() else { return };
            match c {
                Changed::Reset => l.notify.reset(),
                Changed::Rows { at, removed, added } => {
                    if removed > 0 {
                        l.notify.row_removed(at, removed);
                    }
                    if added > 0 {
                        l.notify.row_added(at, added);
                    }
                }
                Changed::Row(n) => l.notify.row_changed(n),
            }
        });
        ModelRc::from(list as Rc<dyn Model<Data = U>>)
    }
}

impl<T: Clone + PartialEq + 'static, U: Clone + 'static> Model for List<T, U> {
    type Data = U;
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn row_data(&self, n: usize) -> Option<U> {
        let row = self.rows.get(n)?;
        let mut made = self.made.borrow_mut();
        let new = (self.make)(&row, made.get(&n));
        if made.len() >= KEPT && !made.contains_key(&n) {
            made.clear();
        }
        made.insert(n, new.clone());
        Some(new)
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_in_place() {
        let m = VecModel::from(vec![1, 2, 3]);
        for new in [vec![1, 5, 3, 4], vec![5], vec![], vec![7, 8]] {
            sync(&m, new.clone());
            assert_eq!(m.iter().collect::<Vec<_>>(), new);
        }
        let first = model(vec![1]);
        let second = reuse(Some(&first), vec![2, 3]);
        assert!(first == second && first.row_count() == 2);
    }

    #[test]
    fn the_same_model() {
        let first = model(vec![1, 2]);
        assert!(keep(Some(&first), vec![1, 2]) == first);
        for new in [vec![1, 3], vec![1], vec![1, 2, 3], vec![]] {
            let other = keep(Some(&first), new.clone());
            assert!(other != first && other.iter().collect::<Vec<_>>() == new);
        }
        assert_eq!(keep(None, vec![5]).row_data(0), Some(5));
    }
}
