//! Menus and popovers that look and behave like the desktop's own.

use gtk::{gdk, gio, glib, prelude::*};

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

/// Opens a context menu at the pointer as desktop menus do: its top-left
/// corner at the click, sliding up (or flipping left) to stay on screen.
/// Submenus open beside it, as separate menus.
///
/// GTK's default places a popover below the point and flips it above; when
/// it fits in neither half of the screen it is shrunk and scrolls. Placed to
/// the right with the top aligned, GTK asks the compositor to slide it
/// vertically instead, so a menu shorter than the screen is always whole.
/// The menu of a status bar.
pub fn on_status_bar(bar: &impl IsA<gtk::Widget>) {
    let right = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
    let b = bar.as_ref().downgrade();
    right.connect_pressed(move |_, _, x, y| {
        let Some(b) = b.upgrade() else { return };
        let menu = gio::Menu::new();
        menu.append(Some(shellship_model::actions::label("show-status-bar")), Some("win.show-status-bar"));
        popup_at(&b, &menu, x, y);
    });
    bar.add_controller(right);
}

pub fn popup_at(parent: &impl IsA<gtk::Widget>, menu: &impl IsA<gio::MenuModel>, x: f64, y: f64) {
    let popover = gtk::PopoverMenu::from_model_full(menu, gtk::PopoverMenuFlags::NESTED);
    crate::sites::fill(&popover);
    popover.set_parent(parent);
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Right);
    popover.set_valign(gtk::Align::Start);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

/// Without the rows: `remove_all` never ends while the list has a menu open.
pub fn remove_rows(list: &gtk::ListBox) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
}
