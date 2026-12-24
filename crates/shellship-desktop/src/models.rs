//! Models that are changed in place, so that what the user is in the middle of (a field, a scrolled list) stays.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{Color, Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};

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

pub fn texts<S: AsRef<str>>(v: &[S]) -> ModelRc<SharedString> {
    model(v.iter().map(|s| s.as_ref().into()).collect())
}

/// "#rrggbb"; anything else is transparent.
#[must_use]
pub fn colour(s: &str) -> Color {
    match shellship_model::theme::Rgb::parse(s) {
        Some(c) => Color::from_rgb_f32(c.0, c.1, c.2),
        None => css(s).unwrap_or_default(),
    }
}

/// "rgb(r g b / a%)", as the theme gives colours that let through.
fn css(s: &str) -> Option<Color> {
    let inside = s.strip_prefix("rgb(")?.strip_suffix(')')?;
    let (rgb, alpha) = inside.split_once('/')?;
    let mut c = rgb.split_whitespace().map(|v| v.parse::<u8>());
    let alpha: f32 = alpha.trim().strip_suffix('%')?.parse().ok()?;
    Some(Color::from_argb_u8((alpha * 2.55).round() as u8, c.next()?.ok()?, c.next()?.ok()?, c.next()?.ok()?))
}

type Read<T> = Rc<dyn Fn(usize) -> Option<T>>;

/// Rows that are made when they are shown: lists can be long.
pub struct Lazy<T> {
    count: Cell<usize>,
    read: RefCell<Read<T>>,
    notify: ModelNotify,
}

impl<T: 'static> Lazy<T> {
    pub fn new(read: impl Fn(usize) -> Option<T> + 'static) -> Rc<Lazy<T>> {
        Rc::new(Lazy { count: Cell::new(0), read: RefCell::new(Rc::new(read)), notify: ModelNotify::default() })
    }

    /// There are other rows now.
    pub fn reset(&self, count: usize) {
        self.count.set(count);
        self.notify.reset();
    }

    /// The rows may differ, and there can be more or fewer at the end.
    pub fn refresh(&self, count: usize) {
        let old = self.count.replace(count);
        if count > old {
            self.notify.row_added(old, count - old);
        } else if count < old {
            self.notify.row_removed(count, old - count);
        }
        for i in 0..count.min(old) {
            self.notify.row_changed(i);
        }
    }

    pub fn changed(&self, row: usize) {
        if row < self.count.get() {
            self.notify.row_changed(row);
        }
    }
}

impl<T: 'static> Model for Lazy<T> {
    type Data = T;
    fn row_count(&self) -> usize {
        self.count.get()
    }
    fn row_data(&self, row: usize) -> Option<T> {
        let read = self.read.borrow().clone();
        if row < self.count.get() { read(row) } else { None }
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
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

    #[test]
    fn colours() {
        assert_eq!(colour("#102030"), Color::from_rgb_u8(16, 32, 48));
        assert_eq!(colour("rgb(222 222 222 / 10%)"), Color::from_argb_u8(26, 222, 222, 222));
        assert_eq!(colour("").alpha(), 0);
    }
}
