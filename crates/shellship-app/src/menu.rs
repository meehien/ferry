//! The menus of shellship-ui as those of the desktop: GtkPopoverMenu, with lines of their own only for what it cannot draw
//! (a picture in a colour, buttons at the end of an entry, groups).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use shellship_ui::menu::{GroupStyle, Item, MenuRequest, Source, What};
use shellship_ui::draw::Btn;
use shellship_ui::words;

use crate::{icons, layout};

/// Every popover, including the ones GTK and libadwaita create themselves
/// (menu buttons, drop-downs, column-header and text field menus):
/// - no pointing arrow;
/// - always as large as its content, so a menu never scrolls when it fits.
///
/// The second works around GTK sizing a popover menu before its last
/// sections exist: the popup surface keeps that first, too-small size and
/// the menu scrolls (e.g. the file menu hid its Tags section). For a few
/// frames after a popover is mapped we compare its natural size with its
/// surface and present it again if the content has outgrown it.
///
/// Both are GObject emission hooks on GtkWidget (realize, before the
/// popover is sized; map, each time it opens). glib-rs does not wrap
/// emission hooks, hence the FFI.
pub fn install_popover_fixes() {
    use glib::gobject_ffi as g;

    unsafe fn popover_of(n: u32, params: *const g::GValue) -> Option<*mut gtk::ffi::GtkPopover> {
        // SAFETY: GObject passes the emitting instance as the first value.
        unsafe {
            if n == 0 {
                return None;
            }
            let obj = g::g_value_get_object(params) as *mut g::GTypeInstance;
            (!obj.is_null() && g::g_type_check_instance_is_a(obj, gtk::ffi::gtk_popover_get_type()) != 0)
                .then_some(obj as *mut gtk::ffi::GtkPopover)
        }
    }

    unsafe extern "C" fn on_realize(_: *mut g::GSignalInvocationHint, n: u32, params: *const g::GValue, _: glib::ffi::gpointer) -> glib::ffi::gboolean {
        // SAFETY: see popover_of.
        unsafe {
            if let Some(p) = popover_of(n, params) {
                gtk::ffi::gtk_popover_set_has_arrow(p, glib::ffi::GFALSE);
            }
        }
        glib::ffi::GTRUE // keep the hook installed
    }

    unsafe extern "C" fn on_map(_: *mut g::GSignalInvocationHint, n: u32, params: *const g::GValue, _: glib::ffi::gpointer) -> glib::ffi::gboolean {
        // SAFETY: see popover_of; the pointer is a live GtkPopover.
        unsafe {
            if let Some(p) = popover_of(n, params) {
                let popover: gtk::Popover = glib::translate::from_glib_none(p);
                fit_to_content(&popover);
                keep_arrows_inside(&popover);
            }
        }
        glib::ffi::GTRUE
    }

    // SAFETY: plain GObject calls; the widget class is referenced so its
    // signals exist, and the hooks live for the whole process.
    unsafe {
        let widget = gtk::ffi::gtk_widget_get_type();
        g::g_type_class_ref(widget);
        for (name, hook) in [
            (c"realize", on_realize as unsafe extern "C" fn(_, _, _, _) -> _),
            (c"map", on_map as unsafe extern "C" fn(_, _, _, _) -> _),
        ] {
            let id = g::g_signal_lookup(name.as_ptr(), widget);
            if id != 0 {
                g::g_signal_add_emission_hook(id, 0, Some(hook), std::ptr::null_mut(), None);
            }
        }
    }
}

/// GTK moves the focus in a menu by way of the window, and the tab bar of
/// libadwaita does not lead it back into the menu of a tab: the arrow keys
/// went to buttons of the window instead.
fn keep_arrows_inside(popover: &gtk::Popover) {
    const NAME: &str = "shellship-arrows";
    let controllers = popover.observe_controllers();
    let has = controllers.iter::<glib::Object>().flatten().filter_map(|o| o.downcast::<gtk::EventController>().ok()).any(|c| c.name().as_deref() == Some(NAME));
    if has || popover.ancestor(adw::TabBar::static_type()).is_none() {
        return;
    }
    let keys = gtk::EventControllerKey::builder().name(NAME).propagation_phase(gtk::PropagationPhase::Capture).build();
    let weak = popover.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        let to = match key {
            gdk::Key::Down | gdk::Key::KP_Down => gtk::DirectionType::Down,
            gdk::Key::Up | gdk::Key::KP_Up => gtk::DirectionType::Up,
            gdk::Key::Tab => gtk::DirectionType::TabForward,
            gdk::Key::ISO_Left_Tab => gtk::DirectionType::TabBackward,
            _ => return glib::Propagation::Proceed,
        };
        let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
        p.child_focus(to);
        glib::Propagation::Stop
    });
    popover.add_controller(keys);
}

/// For the first frames after opening, grow the popup to its content.
fn fit_to_content(popover: &gtk::Popover) {
    let frames = std::cell::Cell::new(0u32);
    popover.add_tick_callback(move |p, _| {
        frames.set(frames.get() + 1);
        if let Some(surface) = p.surface() {
            let (_, nat_w, _, _) = p.measure(gtk::Orientation::Horizontal, -1);
            let (_, nat_h, _, _) = p.measure(gtk::Orientation::Vertical, nat_w);
            if nat_h > surface.height() || nat_w > surface.width() {
                p.present();
            }
        }
        if frames.get() < 20 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
    });
}

const ACTIONS: &str = "menu";

/// One menu while it is made: its model, what its entries do, and the lines of its own.
#[derive(Default)]
struct Made {
    actions: gio::SimpleActionGroup,
    own: RefCell<Vec<(String, gtk::Widget)>>,
}

impl Made {
    fn model(self: &Rc<Self>, source: &Source) -> gio::Menu {
        let menu = gio::Menu::new();
        let mut section = gio::Menu::new();
        let mut name: Option<String> = None;
        let items = source();
        let mut n = 0;
        let end = |section: &mut gio::Menu, name: &mut Option<String>| {
            if section.n_items() > 0 || name.is_some() {
                menu.append_section(name.take().as_deref(), section);
                *section = gio::Menu::new();
            }
        };
        while let Some(i) = items.get(n) {
            if is_own(i) {
                let count = items[n..].iter().take_while(|i| is_own(i)).count();
                let id = format!("own-{}", self.own.borrow().len());
                let entry = gio::MenuItem::new(None, None);
                entry.set_attribute_value("custom", Some(&id.to_variant()));
                section.append_item(&entry);
                self.own.borrow_mut().push((id, lines(source, n, count)));
                n += count;
                continue;
            }
            match &i.what {
                What::Do(f) => section.append_item(&self.entry(i, f)),
                What::Sub(inside) => section.append_submenu(Some(&plain(&i.label)), &self.model(inside)),
                What::Line | What::Gap => end(&mut section, &mut name),
                What::Heading => {
                    end(&mut section, &mut name);
                    name = Some(i.label.clone());
                }
            }
            n += 1;
        }
        end(&mut section, &mut name);
        menu
    }

    fn entry(&self, i: &Item, f: &Rc<dyn Fn()>) -> gio::MenuItem {
        let id = format!("do-{}", self.actions.list_actions().len());
        let entry = gio::MenuItem::new(Some(&plain(&i.label)), None);
        let (action, target) = match (i.on, i.radio) {
            (Some(on), true) => {
                let (yes, no) = ("on".to_variant(), "".to_variant());
                (gio::SimpleAction::new_stateful(&id, Some(glib::VariantTy::STRING), if on { &yes } else { &no }), Some(yes))
            }
            (Some(on), false) => (gio::SimpleAction::new_stateful(&id, None, &on.to_variant()), None),
            (None, _) => (gio::SimpleAction::new(&id, None), None),
        };
        action.set_enabled(i.enabled);
        let f = f.clone();
        action.connect_activate(move |_, _| f());
        self.actions.add_action(&action);
        entry.set_action_and_target_value(Some(&format!("{ACTIONS}.{id}")), target.as_ref());
        if let Some(keys) = accelerator(&i.keys) {
            entry.set_attribute_value("accel", Some(&keys.to_variant()));
        }
        entry
    }
}

/// GTK draws only text and a tick.
fn is_own(i: &Item) -> bool {
    i.picture.is_some() || i.dot.is_some() || i.pin.is_some() || i.group.is_some()
}

/// A line under a letter is not meant.
fn plain(label: &str) -> String {
    label.replace('_', "__")
}

/// GTK's name of the key that writes `c`.
fn name_of(c: char) -> Option<glib::GString> {
    // SAFETY: any number is a key; one without a name gives None.
    let key: gdk::Key = unsafe { glib::translate::from_glib(gdk::unicode_to_keyval(c as u32)) };
    key.name()
}

/// "Ctrl+Shift+Y" as GTK writes it.
pub fn accelerator(keys: &str) -> Option<String> {
    let (held, key) = match keys.strip_suffix('+') {
        Some(held) if !keys.is_empty() => (held.trim_end_matches('+'), "plus"),
        _ => keys.rsplit_once('+').unwrap_or(("", keys)),
    };
    let key = match key {
        "Del" => "Delete".into(),
        "Backspace" => "BackSpace".into(),
        "PgUp" => "Page_Up".into(),
        "PgDown" => "Page_Down".into(),
        "Space" => "space".into(),
        "Ins" => "Insert".into(),
        k if k.chars().count() == 1 => k.chars().next().and_then(name_of).map_or(k.to_lowercase(), |n| n.to_lowercase()),
        k => k.to_string(),
    };
    let held: String = held.split('+').filter(|h| !h.is_empty()).map(|h| if h == "Ctrl" { "<Control>".into() } else { format!("<{h}>") }).collect();
    (!key.is_empty()).then(|| held + &key).filter(|k| gtk::accelerator_parse(k).is_some())
}

/// Entries `from` to `from + count` of a menu as lines, which stay while a button in them changes what they say.
fn lines(source: &Source, from: usize, count: usize) -> gtk::Widget {
    let all = layout::column(0);
    all.add_css_class("shellship-sites");
    fill(&all, source, from, count);
    if count < source().len() {
        return all.upcast();
    }
    // Only a menu of nothing else can be long. Room for the scroll bar beside the buttons.
    all.set_margin_end(layout::units(2));
    gtk::ScrolledWindow::builder().child(&all).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).max_content_height(layout::lines(26)).build().upcast()
}

fn fill(all: &gtk::Box, source: &Source, from: usize, count: usize) {
    while let Some(c) = all.first_child() {
        all.remove(&c);
    }
    let mut group = all.clone();
    for i in source().iter().skip(from).take(count) {
        if let Some(g) = i.group.filter(|g| g.first) {
            all.add_css_class(match g.style {
                GroupStyle::Shaded => "shaded",
                GroupStyle::Tree => "tree",
                GroupStyle::Blocks => "blocks",
            });
            let whole = layout::column(0);
            whole.add_css_class("group");
            group = layout::column(0);
            if i.is_heading() {
                whole.append(&gtk::Label::builder().label(&i.label).xalign(0.0).css_classes(["heading"]).build());
                group.add_css_class("lines");
            }
            whole.append(&group);
            all.append(&whole);
        }
        if let What::Do(f) = &i.what {
            let again = {
                let (all, source) = (all.downgrade(), source.clone());
                // Later: the button that asks for it is in there.
                move || {
                    let (all, source) = (all.clone(), source.clone());
                    glib::idle_add_local_once(move || {
                        if let Some(all) = all.upgrade() {
                            fill(&all, &source, from, source().len().saturating_sub(from).min(count));
                        }
                    });
                }
            };
            group.append(&line(i, f, Rc::new(again)));
        }
    }
}

fn line(i: &Item, f: &Rc<dyn Fn()>, again: Rc<dyn Fn()>) -> gtk::Box {
    let line = gtk::Box::builder().css_classes(["line"]).build();
    let open = gtk::Button::builder().css_classes(["flat"]).hexpand(true).sensitive(i.enabled).build();
    let content = layout::line(1);
    if let Some((name, colour)) = &i.picture {
        content.append(&icons::image(name, *colour, 16));
    }
    if let Some(c) = i.dot {
        content.append(&dot(c));
    }
    content.append(&gtk::Label::builder().label(&i.label).xalign(0.0).hexpand(true).build());
    if i.on == Some(true) {
        content.append(&gtk::Image::from_icon_name("object-select-symbolic"));
    }
    open.set_child(Some(&content));
    let f = f.clone();
    open.connect_clicked(move |b| {
        close_around(b.upcast_ref());
        f();
    });
    line.append(&open);
    if let Some(p) = &i.pin {
        if p.0 {
            line.add_css_class("pinned");
        }
        let b = gtk::Button::builder().child(&icons::small("pin", 14)).tooltip_text(if p.0 { words::UNPIN } else { words::PIN }).valign(gtk::Align::Center).css_classes(["flat", "pin"]).build();
        let pin = p.1.clone();
        b.connect_clicked(move |_| {
            pin();
            again();
        });
        line.append(&b);
    }
    line
}

/// The favorites, then the button that adds one.
fn places(source: &Source) -> gtk::Popover {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).width_request(layout::chars(36)).css_classes(["shellship-favorites"]).build();
    content.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(layout::lines(26)).build());
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let items = source();
    let end = items.iter().position(|i| matches!(i.what, What::Line)).unwrap_or(items.len());
    for i in &items[..end] {
        list.append(&place(i));
    }
    for i in items.iter().skip(end + 1) {
        let add = gtk::Button::builder().css_classes(["flat", "shellship-favadd"]).sensitive(i.enabled).build();
        add.set_child(Some(&adw::ButtonContent::builder().icon_name("starred-symbolic").label(&i.label).build()));
        chosen(i, |f| {
            add.connect_clicked(move |b| {
                close_around(b.upcast_ref());
                f();
            });
        });
        content.append(&add);
    }
    list.connect_row_activated(move |list, row| {
        close_around(list.upcast_ref());
        if let Some(i) = items.get(row.index() as usize) {
            chosen(i, |f| f());
        }
    });
    gtk::Popover::builder().child(&content).build()
}

fn chosen(i: &Item, with: impl FnOnce(Rc<dyn Fn()>)) {
    if let What::Do(f) = &i.what {
        with(f.clone());
    }
}

fn place(i: &Item) -> gtk::ListBoxRow {
    let line = layout::line(2);
    if let Some((name, colour)) = &i.picture {
        let picture = icons::image(name, *colour, 16);
        picture.add_css_class("item-icon");
        line.append(&picture);
    }
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
    text.append(&gtk::Label::builder().label(&i.label).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
    text.append(&gtk::Label::builder().label(&i.detail).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["detail"]).build());
    line.append(&text);
    let row = gtk::ListBoxRow::builder().child(&line).build();
    if let Some(e) = &i.edits {
        let button = |picture: &str, tip: &str| gtk::Button::builder().icon_name(picture).tooltip_text(tip).css_classes(["flat", "circular"]).build();
        let (change, remove) = (button("document-edit-symbolic", words::EDIT_FAVORITE), button("window-close-symbolic", words::REMOVE_FAVORITE));
        let (edit, gone) = (e.edit.clone(), e.remove.clone());
        change.connect_clicked(move |b| {
            close_around(b.upcast_ref());
            edit();
        });
        let weak = row.downgrade();
        remove.connect_clicked(move |_| {
            gone();
            if let Some(row) = weak.upgrade() {
                row.set_visible(false);
            }
        });
        let both = gtk::Box::builder().spacing(layout::half()).valign(gtk::Align::Center).css_classes(["at-end"]).build();
        both.append(&change);
        both.append(&remove);
        line.append(&both);
    }
    row
}

/// A spot in a colour.
pub fn dot(c: shellship_ui::draw::Colour) -> gtk::Box {
    gtk::Box::builder().css_classes(["tag-dot", &crate::theme::tint(c)]).valign(gtk::Align::Center).build()
}

/// The menu that `w` is in, and those that it belongs to.
fn close_around(w: &gtk::Widget) {
    std::iter::successors(w.parent(), gtk::Widget::parent).filter_map(|w| w.downcast::<gtk::Popover>().ok()).for_each(|p| p.popdown());
}

/// The text of a button that opens a menu is not above its menu.
pub fn quiet(b: &gtk::MenuButton) {
    b.connect_active_notify(|b| b.set_has_tooltip(!b.is_active() && b.tooltip_text().is_some()));
}

/// The menus of the window.
#[derive(Default)]
pub struct Menus {
    /// The button that asks for a menu now: it is its own.
    asking: RefCell<Option<gtk::MenuButton>>,
    /// The last one that asked: a window at a button is its own as well.
    asked: glib::WeakRef<gtk::MenuButton>,
    open: RefCell<Option<glib::WeakRef<gtk::Popover>>>,
}

impl Menus {
    /// `ask` tells shellship-ui to open the menu of this button.
    pub fn button(self: &Rc<Self>, b: &gtk::MenuButton, ask: impl Fn((f32, f32)) + 'static) {
        let me: Weak<Self> = Rc::downgrade(self);
        b.set_create_popup_func(move |b| {
            let Some(me) = me.upgrade() else { return };
            me.asking.replace(Some(b.clone()));
            me.asked.set(Some(b));
            ask(layout::below(b));
            me.asking.take();
        });
        quiet(b);
    }

    /// A button with words that opens a menu.
    pub fn worded(self: &Rc<Self>, b: &Btn, ask: impl Fn(&str, (f32, f32)) + 'static) -> gtk::MenuButton {
        let w = gtk::MenuButton::builder().label(&b.label).build();
        let id = b.id.clone();
        self.button(&w, move |at| ask(&id, at));
        w
    }

    pub fn asked(&self) -> Option<gtk::MenuButton> {
        self.asked.upgrade()
    }

    /// A menu at a place of the window: its corner is there, and it moves up or to the left to stay on the screen. GTK's own
    /// place is below or above, and it scrolls where neither is enough.
    pub fn open(&self, m: &MenuRequest, parent: &gtk::Widget) {
        let popover: gtk::Popover = if m.places {
            places(&m.items)
        } else {
            let made = Rc::new(Made::default());
            let menu = gtk::PopoverMenu::from_model_full(&made.model(&m.items), gtk::PopoverMenuFlags::NESTED);
            adopt(&menu, &made);
            menu.insert_action_group(ACTIONS, Some(&made.actions));
            menu.upcast()
        };
        self.open.replace(Some(popover.downgrade()));
        if let Some(b) = self.asking.take() {
            return b.set_popover(Some(&popover));
        }
        popover.set_parent(parent);
        popover.set_has_arrow(false);
        let at = parent.root().and_then(|r| r.compute_point(parent, &gtk::graphene::Point::new(m.at.0, m.at.1))).unwrap_or(gtk::graphene::Point::new(m.at.0, m.at.1));
        if m.above > 0.0 {
            popover.set_position(gtk::PositionType::Bottom);
            popover.set_halign(gtk::Align::Start);
            popover.set_width_request(m.width as i32);
        } else {
            popover.set_position(gtk::PositionType::Right);
            popover.set_valign(gtk::Align::Start);
        }
        popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as i32, (at.y() - m.above) as i32, 1, m.above.max(1.0) as i32)));
        // The keyboard goes back to where it was, before an entry is done that moves it.
        let last = parent.root().and_then(|r| r.focus()).map(|w| w.downgrade());
        popover.connect_closed(move |p| {
            if let Some((root, last)) = p.root().zip(last.as_ref().and_then(glib::WeakRef::upgrade)).filter(|(_, w)| w.is_mapped()) {
                root.set_focus(Some(&last));
            }
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }

    pub fn close(&self) {
        if let Some(p) = self.open.take().and_then(|p| p.upgrade()) {
            p.popdown();
        }
    }
}

/// The lines of its own go where they belong: each menu only knows its places.
fn adopt(menu: &impl IsA<gtk::Widget>, made: &Rc<Made>) {
    let w = menu.as_ref();
    if let Some(m) = w.downcast_ref::<gtk::PopoverMenu>() {
        made.own.borrow_mut().retain(|(id, line)| !m.add_child(line, id));
    }
    let mut next = w.first_child();
    while let Some(c) = next {
        next = c.next_sibling();
        adopt(&c, made);
    }
}

/// The menu bar. Its menus are made anew when it is about to be used: they say what can be done now.
pub fn bar() -> gtk::PopoverMenuBar {
    let bar = gtk::PopoverMenuBar::builder().valign(gtk::Align::Center).build();
    refresh(&bar);
    let enter = gtk::EventControllerMotion::new();
    enter.connect_enter(|c, _, _| {
        if let Some(b) = c.widget().and_downcast::<gtk::PopoverMenuBar>()
            && !is_open(&b)
        {
            refresh(&b);
        }
    });
    bar.add_controller(enter);
    bar
}

fn is_open(bar: &gtk::PopoverMenuBar) -> bool {
    let popovers = |w: gtk::Widget| w.observe_children().iter::<gtk::Widget>().flatten().any(|c| c.is::<gtk::Popover>() && c.is_mapped());
    bar.observe_children().iter::<gtk::Widget>().flatten().any(popovers)
}

pub fn refresh(bar: &gtk::PopoverMenuBar) {
    let made = Rc::new(Made::default());
    let all = gio::Menu::new();
    for (title, source) in shellship_ui::menu::bar() {
        all.append_submenu(Some(title), &made.model(&source));
    }
    bar.insert_action_group(ACTIONS, Some(&made.actions));
    bar.set_menu_model(Some(&all));
    adopt(bar, &made);
}
