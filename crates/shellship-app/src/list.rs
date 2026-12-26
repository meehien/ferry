//! The rows of shellship-ui as GTK wants a list: only what is visible is asked for, and a row that has changed is drawn again
//! in its place. Which rows are selected is said there too: GTK's own ways to select only ask for it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib};
use shellship_ui::draw::{Changed, Rows};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Model {
        pub count: Cell<u32>,
        pub selected: RefCell<Option<Box<dyn Fn(usize) -> bool>>>,
        pub choose: RefCell<Option<Rc<dyn Fn(Vec<usize>)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Model {
        const NAME: &'static str = "ShellShipRows";
        type Type = super::Model;
        type Interfaces = (gio::ListModel, gtk::SelectionModel);
    }

    impl ObjectImpl for Model {}

    impl ListModelImpl for Model {
        fn item_type(&self) -> glib::Type {
            glib::Object::static_type()
        }
        fn n_items(&self) -> u32 {
            self.count.get()
        }
        /// What is in a row is asked for by its place.
        fn item(&self, n: u32) -> Option<glib::Object> {
            (n < self.count.get()).then(glib::Object::new::<glib::Object>)
        }
    }

    impl SelectionModelImpl for Model {
        fn is_selected(&self, n: u32) -> bool {
            self.selected.borrow().as_ref().is_some_and(|f| f(n as usize))
        }
        fn selection_in_range(&self, from: u32, count: u32) -> gtk::Bitset {
            let set = gtk::Bitset::new_empty();
            (from..from.saturating_add(count).min(self.count.get())).filter(|n| self.is_selected(*n)).for_each(|n| {
                set.add(n);
            });
            set
        }
        /// The frame that is drawn around icons.
        fn set_selection(&self, selected: &gtk::Bitset, mask: &gtk::Bitset) -> bool {
            let Some(choose) = self.choose.borrow().clone() else { return false };
            let on = |n: &u32| if mask.contains(*n) { selected.contains(*n) } else { self.is_selected(*n) };
            choose((0..self.count.get()).filter(on).map(|n| n as usize).collect());
            true
        }
        fn select_item(&self, n: u32, only: bool) -> bool {
            let one = gtk::Bitset::new_range(n, 1);
            self.set_selection(&one, &if only { gtk::Bitset::new_range(0, self.count.get()) } else { one.clone() })
        }
        fn unselect_item(&self, n: u32) -> bool {
            self.set_selection(&gtk::Bitset::new_empty(), &gtk::Bitset::new_range(n, 1))
        }
    }
}

glib::wrapper! {
    pub struct Model(ObjectSubclass<imp::Model>) @implements gio::ListModel, gtk::SelectionModel;
}

type Fill = Rc<dyn Fn(&gtk::ListItem)>;

/// Rows that are made when they are asked for, or a few that are there.
enum Source<T> {
    Asked(Rc<Rows<T>>),
    These(Vec<T>),
}

/// The rows of a list with the cells that show them now.
pub struct List<T> {
    pub model: Model,
    rows: RefCell<Source<T>>,
    /// The last one that was asked for: every cell of a row wants the same.
    last: RefCell<Option<(usize, T)>>,
    /// By the row they show, so that a row that has changed costs its own cells only.
    cells: RefCell<BTreeMap<u32, Vec<(gtk::ListItem, Fill)>>>,
}

impl<T: Clone + PartialEq + 'static> List<T> {
    pub fn new(selected: impl Fn(&T) -> bool + 'static) -> Rc<List<T>> {
        let list = Rc::new(List { model: glib::Object::new(), rows: RefCell::new(Source::These(Vec::new())), last: RefCell::default(), cells: RefCell::default() });
        let weak = Rc::downgrade(&list);
        list.model.imp().selected.replace(Some(Box::new(move |n| weak.upgrade().and_then(|l| l.get(n)).is_some_and(|e| selected(&e)))));
        list
    }

    /// What is selected by GTK's own ways: a frame, a screen reader.
    pub fn chosen(&self, choose: impl Fn(Vec<usize>) + 'static) {
        self.model.imp().choose.replace(Some(Rc::new(choose)));
    }

    /// Show these from now on.
    pub fn show(self: &Rc<Self>, rows: &Rc<Rows<T>>) {
        if matches!(&*self.rows.borrow(), Source::Asked(now) if Rc::ptr_eq(now, rows)) {
            return;
        }
        self.rows.replace(Source::Asked(rows.clone()));
        let (weak, whose) = (Rc::downgrade(self), Rc::downgrade(rows));
        rows.watch(move |c| {
            // Those of another tab are not on the screen any more.
            if let Some(l) = weak.upgrade().filter(|l| matches!(&*l.rows.borrow(), Source::Asked(now) if Rc::downgrade(now).ptr_eq(&whose))) {
                l.changed(c);
            }
        });
        self.changed(Changed::Reset);
    }

    pub fn show_these(&self, rows: Vec<T>) {
        self.rows.replace(Source::These(rows));
        self.changed(Changed::Reset);
    }

    pub fn len(&self) -> usize {
        match &*self.rows.borrow() {
            Source::Asked(r) => r.len(),
            Source::These(r) => r.len(),
        }
    }

    pub fn get(&self, n: usize) -> Option<T> {
        if let Some((at, row)) = &*self.last.borrow()
            && *at == n
        {
            return Some(row.clone());
        }
        let row = match &*self.rows.borrow() {
            Source::Asked(r) => r.get(n),
            Source::These(r) => r.get(n).cloned(),
        }?;
        self.last.replace(Some((n, row.clone())));
        Some(row)
    }

    fn changed(&self, c: Changed) {
        self.last.take();
        let len = self.len() as u32;
        let was = self.model.imp().count.replace(len);
        match c {
            Changed::Reset => self.model.items_changed(0, was, len),
            Changed::Rows { at, removed, added } => {
                self.model.items_changed(at as u32, removed as u32, added as u32);
                self.placed();
                if len > 0 {
                    self.model.selection_changed(0, len);
                }
            }
            // One that no cell shows is read when a cell comes to show it.
            Changed::Row(n) => {
                let n = n as u32;
                let cells = self.cells.borrow().get(&n).cloned();
                if let Some(cells) = cells {
                    cells.iter().for_each(|(c, f)| f(c));
                    self.model.selection_changed(n, 1);
                }
            }
        }
    }

    /// Draw all that are visible again.
    pub fn again(&self) {
        self.last.take();
        let cells: Vec<_> = self.cells.borrow().values().flatten().cloned().collect();
        cells.iter().for_each(|(c, f)| f(c));
    }

    /// Rows that came or went have moved the cells below them.
    fn placed(&self) {
        let cells = self.cells.take();
        let mut now = self.cells.borrow_mut();
        cells.into_values().flatten().filter(|(c, _)| c.position() != gtk::INVALID_LIST_POSITION).for_each(|cell| now.entry(cell.0.position()).or_default().push(cell));
    }

    /// The cell shows no row any more, or another one.
    fn free(&self, item: &gtk::ListItem) {
        let mut cells = self.cells.borrow_mut();
        let has = |of: &Vec<(gtk::ListItem, Fill)>| of.iter().position(|(c, _)| c == item);
        let n = item.position();
        let found = cells.get(&n).and_then(has).map(|i| (n, i)).or_else(|| cells.iter().find_map(|(n, of)| Some((*n, has(of)?))));
        if let Some((n, i)) = found
            && let Some(of) = cells.get_mut(&n)
        {
            of.swap_remove(i);
            if of.is_empty() {
                cells.remove(&n);
            }
        }
    }

    /// The cells of a list, or of one of its columns.
    pub fn factory<W: IsA<gtk::Widget>>(self: &Rc<Self>, make: impl Fn() -> W + 'static, fill: impl Fn(&W, &T, usize) + 'static) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        let (bound, freed, drawn) = (Rc::downgrade(self), Rc::downgrade(self), Rc::downgrade(self));
        let fill: Fill = Rc::new(move |item| {
            let n = item.position() as usize;
            if let Some(row) = drawn.upgrade().and_then(|l| l.get(n))
                && let Some(w) = item.child().and_downcast::<W>()
            {
                fill(&w, &row, n);
            }
        });
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            item.set_child(Some(&make()));
            item.set_activatable(false);
        });
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            fill(item);
            if let Some(l) = bound.upgrade() {
                l.cells.borrow_mut().entry(item.position()).or_default().push((item.clone(), fill.clone()));
            }
        });
        factory.connect_unbind(move |_, item| {
            if let Some(l) = freed.upgrade() {
                l.free(item.downcast_ref::<gtk::ListItem>().expect("a list item"));
            }
        });
        factory
    }

    /// The line of `view` that shows this row, if it is on the screen.
    pub fn line(&self, view: &gtk::Widget, n: usize) -> Option<gtk::Widget> {
        let cells = self.cells.borrow();
        let mut shown = cells.get(&(n as u32)).into_iter().flatten().filter_map(|(c, _)| c.child()).filter(|w| w.is_ancestor(view));
        shown.find_map(|w| line_of(&w, view))
    }

    /// The row at this place of `view`.
    pub fn at(&self, view: &gtk::Widget, x: f64, y: f64) -> Option<usize> {
        let hit = view.pick(x, y, gtk::PickFlags::DEFAULT)?;
        let line = line_of(&hit, view)?;
        let cells = self.cells.borrow();
        let mut items = cells.values().flatten().map(|(c, _)| c);
        items.find(|c| c.child().is_some_and(|w| w.is_ancestor(&line))).map(|c| c.position() as usize)
    }

    /// Tell what the pointer does with the rows of `view`.
    pub fn hits(self: &Rc<Self>, view: &gtk::Widget, on: Hits) {
        let drags = on.drag.is_some();
        let on = Rc::new(on);
        let click = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        let (l, v, h) = (self.clone(), view.downgrade(), on.clone());
        click.connect_pressed(move |g, times, x, y| {
            let Some(v) = v.upgrade() else { return };
            // A tick in a row is its own.
            let own = v.pick(x, y, gtk::PickFlags::DEFAULT).is_some_and(|w| w.is::<gtk::CheckButton>() || w.ancestor(gtk::CheckButton::static_type()).is_some());
            if own {
                return;
            }
            let (n, held) = (l.at(&v, x, y), g.current_event_state());
            let (ctrl, shift) = keys(held);
            match g.current_button() {
                // GTK can draw a frame from there.
                gtk::gdk::BUTTON_PRIMARY if n.is_none() => return (h.press)(n, ctrl, shift),
                gtk::gdk::BUTTON_PRIMARY if times == 2 && !ctrl && !shift => n.into_iter().for_each(|n| (h.open)(n)),
                gtk::gdk::BUTTON_PRIMARY => (h.press)(n, ctrl, shift),
                gtk::gdk::BUTTON_SECONDARY => (h.menu)(n, crate::layout::at(&v, x, y)),
                _ => return,
            }
            g.set_state(gtk::EventSequenceState::Claimed);
        });
        let (l, v) = (self.clone(), view.downgrade());
        let o = on.clone();
        click.connect_released(move |g, _, x, y| {
            let Some(v) = v.upgrade().filter(|_| g.current_button() == gtk::gdk::BUTTON_PRIMARY) else { return };
            if let (Some(n), (ctrl, shift)) = (l.at(&v, x, y), keys(g.current_event_state())) {
                (o.release)(n, ctrl, shift);
            }
        });
        if drags {
            view.add_controller(self.dragged(view, &click, on));
        }
        view.add_controller(click);
    }

    /// Part of the same press: what one of them takes the other has too.
    fn dragged(self: &Rc<Self>, view: &gtk::Widget, click: &gtk::GestureClick, on: Rc<Hits>) -> gtk::GestureDrag {
        let drag = gtk::GestureDrag::builder().button(gtk::gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        drag.group_with(click);
        let from = Rc::new(Cell::new(None));
        let (l, v) = (self.clone(), view.downgrade());
        let tell = Rc::new(move |g: &gtk::GestureDrag, by: (f64, f64), end: bool| {
            let (Some(v), Some((x, y)), Some(tell)) = (v.upgrade(), g.start_point(), &on.drag) else { return };
            if from.get().is_none() {
                if end || !v.drag_check_threshold(x as i32, y as i32, (x + by.0) as i32, (y + by.1) as i32) {
                    return;
                }
                from.set(l.at(&v, x, y));
            }
            let row = from.get();
            if end {
                from.set(None);
            }
            if row.is_none() {
                return;
            }
            tell(row, crate::layout::at(&v, x + by.0, y + by.1), keys(g.current_event_state()).1, end);
        });
        let t = tell.clone();
        drag.connect_drag_update(move |g, x, y| t(g, (x, y), false));
        drag.connect_drag_end(move |g, x, y| tell(g, (x, y), true));
        drag
    }
}

/// The line of a list, with all cells of the row in it.
fn line_of(w: &gtk::Widget, view: &gtk::Widget) -> Option<gtk::Widget> {
    std::iter::successors(Some(w.clone()), gtk::Widget::parent).take_while(|w| w != view).find(|w| ["row", "child"].contains(&w.css_name().as_str()))
}

/// The keyboard in a list: it is on the row that shellship-ui says, so that GTK draws its frame there and a screen reader says
/// what it is. While the rows change, and while there are none, `holder` has it.
pub struct Keeper {
    holder: gtk::Widget,
    model: Model,
    /// The list that is on the screen.
    view: Box<dyn Fn() -> Option<gtk::Widget>>,
    go: Box<dyn Fn(u32, gtk::ListScrollFlags)>,
    /// Where it has to be, and where it is.
    current: Cell<u32>,
    on: Cell<Option<u32>>,
}

impl Keeper {
    /// Before the views get the model: it hears of a change first.
    pub fn new(holder: &impl IsA<gtk::Widget>, model: &Model, view: impl Fn() -> Option<gtk::Widget> + 'static, go: impl Fn(u32, gtk::ListScrollFlags) + 'static) -> Rc<Keeper> {
        let k = Rc::new(Keeper { holder: holder.clone().upcast(), model: model.clone(), view: Box::new(view), go: Box::new(go), current: Cell::default(), on: Cell::default() });
        let weak = Rc::downgrade(&k);
        model.connect_items_changed(move |_, _, removed, _| {
            if let Some(k) = weak.upgrade().filter(|_| removed > 0) {
                k.hold();
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(&k);
        focus.connect_is_focus_notify(move |f| {
            let weak = weak.clone();
            if f.is_focus() {
                // The rows may be changing still.
                glib::idle_add_local_once(move || weak.upgrade().filter(|k| k.holder.is_focus()).into_iter().for_each(|k| k.take()));
            }
        });
        k.holder.add_controller(focus);
        let keys = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Rc::downgrade(&k);
        keys.connect_key_pressed(move |_, key, _, held| {
            let taken = weak.upgrade().is_some_and(|k| (k.view)().is_some()) && crate::window::key(key, held);
            if taken { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        k.holder.add_controller(keys);
        k
    }

    /// The list that is on the screen, and the row where the keyboard has to be.
    pub fn view(&self) -> Option<gtk::Widget> {
        (self.view)()
    }
    pub fn current(&self) -> usize {
        self.current.get() as usize
    }

    fn within(&self, w: &gtk::Widget) -> bool {
        w.root().and_then(|r| r.focus()).is_some_and(|f| f != *w && f.is_ancestor(w))
    }

    /// The rows go: it waits outside of them.
    pub fn hold(&self) {
        self.on.take();
        if self.within(&self.holder) {
            self.holder.grab_focus();
        }
    }

    /// The keyboard comes to the list.
    pub fn take(&self) {
        let Some((view, last)) = (self.view)().zip(self.model.n_items().checked_sub(1)) else {
            self.holder.grab_focus();
            return;
        };
        let at = self.current.get().min(last);
        // GTK moves it to a row only in a list that has it.
        if !self.within(&view) {
            view.grab_focus();
        }
        (self.go)(at, gtk::ListScrollFlags::FOCUS);
        self.on.set(Some(self.current.get()));
    }

    /// The row of the keyboard is this one now, and in sight if `scroll`.
    pub fn follow(&self, current: u32, scroll: bool) {
        self.current.set(current);
        let Some((view, last)) = (self.view)().zip(self.model.n_items().checked_sub(1)) else { return };
        if self.holder.is_focus() || self.within(&view) && self.on.get() != Some(current) {
            self.take();
        } else if scroll {
            (self.go)(current.min(last), gtk::ListScrollFlags::NONE);
        }
    }
}

/// Control and Shift.
pub fn keys(held: gtk::gdk::ModifierType) -> (bool, bool) {
    (held.contains(gtk::gdk::ModifierType::CONTROL_MASK), held.contains(gtk::gdk::ModifierType::SHIFT_MASK))
}

/// What is done when a row is pressed (None: below them), let go, pressed twice, or pressed with the other button.
pub struct Hits {
    pub press: Box<dyn Fn(Option<usize>, bool, bool)>,
    pub release: Box<dyn Fn(usize, bool, bool)>,
    pub open: Box<dyn Fn(usize)>,
    pub menu: Box<dyn Fn(Option<usize>, (f32, f32))>,
    /// The row where it began, where the pointer is, Shift, and whether it is let go.
    pub drag: Option<Box<dyn Fn(Option<usize>, (f32, f32), bool, bool)>>,
}
