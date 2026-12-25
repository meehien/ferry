//! The connections in menus. Each has a button to pin it, so these entries are widgets of their own in the places that
//! actions.rs leaves for them.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gio, glib, prelude::*};
use shellship_model::actions::{self, Entry};
use shellship_model::settings::{self, Change};
use shellship_model::sites::Site;

use crate::layout;
use crate::vfs::Location;

/// The places: the pinned and the most used ones, and all of them.
pub const TOP: &str = "connections-top";
pub const ALL: &str = "connections-all";
/// The same as in the first, but each opens a new tab.
pub const NEW_TAB: &str = "connections-new-tab";

/// Fill the places of a menu, and of the menus in it.
pub fn fill(menu: &impl IsA<gtk::Widget>) {
    let w = menu.as_ref();
    if let Some(m) = w.downcast_ref::<gtk::PopoverMenu>() {
        for (place, which) in [(TOP, "top-connections"), (ALL, "connections"), (NEW_TAB, "new-tab-connections")] {
            // Each menu only knows its own places.
            if m.menu_model().is_some_and(|m| has(&m, place)) {
                m.add_child(&list(which), place);
            }
        }
    }
    let mut next = w.first_child();
    while let Some(c) = next {
        next = c.next_sibling();
        fill(&c);
    }
}

fn has(menu: &gio::MenuModel, place: &str) -> bool {
    (0..menu.n_items()).any(|n| {
        let own = menu.item_attribute_value(n, "custom", None).is_some_and(|v| v.str() == Some(place));
        own || menu.item_link(n, gio::MENU_LINK_SECTION).is_some_and(|s| has(&s, place))
    })
}

struct Shown {
    entries: Vec<Entry>,
    lines: Vec<(gtk::Box, gtk::Button)>,
}

fn list(which: &'static str) -> gtk::Widget {
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-sites"]).build();
    let shown = Rc::new(RefCell::new(Shown { entries: Vec::new(), lines: Vec::new() }));
    let weak = all.downgrade();
    let show = Rc::new(move || {
        if let Some(b) = weak.upgrade() {
            show(&b, which, &mut shown.borrow_mut());
        }
    });
    let s = show.clone();
    all.connect_map(move |_| s());
    let weak = all.downgrade();
    settings::listen(move |change| {
        let Some(b) = weak.upgrade() else { return false };
        if change == Change::Favorites && b.is_mapped() {
            // Later: this can come from one of its buttons.
            let show = show.clone();
            glib::idle_add_local_once(move || show());
        }
        true
    });
    if which != "connections" {
        return all.upcast();
    }
    // Room for the scroll bar beside the pins.
    all.set_margin_end(layout::units(2));
    gtk::ScrolledWindow::builder().child(&all).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).max_content_height(layout::lines(26)).build().upcast()
}

fn show(b: &gtk::Box, which: &str, shown: &mut Shown) {
    let new = actions::connections(which);
    for (id, _) in shellship_model::sites::GROUP_STYLES {
        b.remove_css_class(id);
    }
    if which == "connections" {
        b.add_css_class(shellship_model::sites::group_style());
    }
    let names = |all: &[Entry]| all.iter().map(|e| if let Entry::Site(s) = e { Entry::Site(Box::new(Site { pinned: false, ..(**s).clone() })) } else { e.clone() }).collect::<Vec<_>>();
    let pins = new.iter().filter_map(|e| if let Entry::Site(s) = e { Some(s.pinned) } else { None });
    // Only the pins are different: the lines stay, and so does the place that the user has scrolled to.
    if !new.is_empty() && names(&new) == names(&shown.entries) {
        for ((line, pin), on) in shown.lines.iter().zip(pins) {
            set_pin(line, pin, on);
        }
        shown.entries = new;
        return;
    }
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
    shown.lines.clear();
    let mut group = b.clone();
    for e in &new {
        match e {
            Entry::Heading(t) => {
                group = self::group(b, Some(t));
            }
            Entry::Site(s) => {
                let (line, pin) = site(s, which == "new-tab-connections");
                set_pin(&line, &pin, s.pinned);
                if which == "connections" && b.first_child().is_none() {
                    group = self::group(b, None);
                }
                group.append(&line);
                shown.lines.push((line, pin));
            }
            _ => {}
        }
    }
    if which == "top-connections" && !new.is_empty() {
        b.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
    if which == "connections" && new.is_empty() {
        b.append(&gtk::Label::builder().label("No connections yet").css_classes(["heading"]).build());
    }
    shown.entries = new;
}

/// A group of connections, with its name above them.
fn group(b: &gtk::Box, name: Option<&str>) -> gtk::Box {
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["group"]).build();
    let lines = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    if let Some(n) = name {
        all.append(&gtk::Label::builder().label(n).xalign(0.0).css_classes(["heading"]).build());
        lines.add_css_class("lines");
    }
    all.append(&lines);
    b.append(&all);
    lines
}

fn set_pin(line: &gtk::Box, pin: &gtk::Button, on: bool) {
    pin.set_tooltip_text(Some(if on { "Unpin" } else { "Pin" }));
    if on {
        line.add_css_class("pinned");
    } else {
        line.remove_css_class("pinned");
    }
}

fn site(s: &Site, new_tab: bool) -> (gtk::Box, gtk::Button) {
    let line = gtk::Box::builder().css_classes(["line"]).build();
    let open = gtk::Button::builder().css_classes(["flat"]).hexpand(true).build();
    let content = crate::layout::line(1);
    content.append(&crate::icons::sign(&s.sign, "", 16));
    content.append(&gtk::Label::builder().label(&s.title).xalign(0.0).build());
    open.set_child(Some(&content));
    let l = s.label.clone();
    open.connect_clicked(move |b| {
        let Some(s) = shellship_model::sites::all().into_iter().find(|s| s.label == l) else { return };
        let id = Location::Remote { server: s.server, path: String::new() }.encode();
        let window = b.root();
        // The menu, and those that it belongs to.
        let mut at = b.parent();
        while let Some(w) = at {
            if let Some(p) = w.downcast_ref::<gtk::Popover>() {
                p.popdown();
            }
            at = w.parent();
        }
        if let Some(w) = window {
            let _ = w.activate_action(if new_tab { "win.open-location-tab" } else { "win.open-location" }, Some(&id.to_variant()));
        }
    });
    let pin = gtk::Button::builder().child(&crate::icons::small("pin", 14)).valign(gtk::Align::Center).css_classes(["flat", "pin"]).build();
    let l = s.label.clone();
    pin.connect_clicked(move |_| {
        if let Some(s) = shellship_model::sites::all().into_iter().find(|s| s.label == l) {
            shellship_model::sites::pin(&s.server, !s.pinned);
        }
    });
    line.append(&open);
    if !new_tab {
        line.append(&pin);
    }
    (line, pin)
}
