//! The sidebar (hidden by default, F9): favorites, servers and devices.

use adw::prelude::*;
use gtk::gio;

use crate::layout;
use crate::favorites::{self, Place};
use crate::settings::{self, Change};
use crate::vfs::Location;

fn fill(list: &gtk::ListBox) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let section = |title: &str| {
        let label = gtk::Label::builder().label(title).xalign(0.0).css_classes(["section-title"]).build();
        list.append(&gtk::ListBoxRow::builder().child(&label).activatable(false).selectable(false).focusable(false).css_classes(["section"]).build());
    };
    let item = |icon: &str, name: &str, tooltip: &str, suffix: Option<gtk::Widget>, loc: Location| {
        let b = layout::line(1);
        b.append(&gtk::Image::builder().icon_name(icon).css_classes(["item-icon"]).build());
        b.append(&gtk::Label::builder().label(name).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build());
        if let Some(s) = suffix {
            b.append(&s);
        }
        let row = gtk::ListBoxRow::builder().child(&b).tooltip_text(tooltip).build();
        // SAFETY: read back with the same type in row-activated.
        unsafe { row.set_data("shellship-location", loc) };
        list.append(&row);
    };
    let place = |p: Place| {
        let shellship = p.shellship.then(|| p.loc.encode());
        item(p.icon, &p.name, &p.detail, None, p.loc);
        if let (Some(enc), Some(row)) = (shellship, list.last_child()) {
            // SAFETY: read back with the same type in the right-click handler.
            unsafe { row.set_data("shellship-favorite", enc) };
        }
    };

    section("FAVORITES");
    favorites::places().into_iter().for_each(place);
    let servers = favorites::servers();
    if !servers.is_empty() {
        section("SERVERS");
        for s in servers {
            let (dot, label) = (favorites::status_dot(&s).upcast(), s.label());
            item("network-server-symbolic", &shellship_model::sites::title(&s), &label, Some(dot), Location::Remote { server: s, path: String::new() });
            if let Some(row) = list.last_child() {
                // SAFETY: read back with the same type in the right-click handler.
                unsafe { row.set_data("shellship-server", label) };
            }
        }
    }
    section("DEVICES");
    for d in favorites::devices() {
        let detail = gtk::Label::builder().label(&d.detail).css_classes(["detail"]).build();
        item(d.icon, &d.name, &d.detail, Some(detail.upcast()), d.loc);
    }
    section("TAGS");
    for (id, label) in crate::tags::COLOURS {
        let b = layout::line(1);
        b.append(&gtk::Box::builder().css_classes(["tag-dot", id]).valign(gtk::Align::Center).margin_start(layout::half()).margin_end(layout::half()).build());
        b.append(&gtk::Label::builder().label(*label).xalign(0.0).hexpand(true).build());
        let row = gtk::ListBoxRow::builder().child(&b).tooltip_text(format!("Show only items tagged {label}")).build();
        // SAFETY: read back with the same type in row-activated.
        unsafe { row.set_data("shellship-tag", id.to_string()) };
        list.append(&row);
    }
}

pub fn build() -> gtk::Box {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    fill(&list);
    list.connect_row_activated(|list, row| {
        // SAFETY: set in fill with this type.
        if let Some(tag) = unsafe { row.data::<String>("shellship-tag") } {
            let tag = unsafe { tag.as_ref() }.clone();
            let _ = list.activate_action("win.filter-tag", Some(&tag.to_variant()));
        } else if let Some(loc) = unsafe { row.data::<Location>("shellship-location") } {
            let loc = unsafe { loc.as_ref() }.clone();
            favorites::open_action(list, &loc);
        }
    });
    // Right-click: Edit and Remove for ShellShip's favorites, the settings of a server's connection.
    let click = gtk::GestureClick::builder().button(3).build();
    let l = list.clone();
    click.connect_pressed(move |g, _, x, y| {
        let Some(row) = l.row_at_y(y as i32) else { return };
        // SAFETY: set in fill with this type.
        let data = |key: &str| unsafe { row.data::<String>(key) }.map(|e| unsafe { e.as_ref() }.clone());
        let menu = gio::Menu::new();
        let add = |label: &str, action: &str, of: &str| menu.append(Some(label), Some(&gio::Action::print_detailed_name(action, Some(&of.to_variant()))));
        if let Some(enc) = data("shellship-favorite") {
            add("Edit Favorite…", "win.edit-favorite", &enc);
            add("Remove from Favorites", "win.remove-favorite", &enc);
        } else if let Some(label) = data("shellship-server") {
            add("Edit Connection…", "win.edit-connection", &label);
        } else {
            return;
        }
        g.set_state(gtk::EventSequenceState::Claimed);
        crate::menus::popup_at(&l, &menu, x, y);
    });
    list.add_controller(click);
    let weak = list.downgrade();
    settings::listen(move |change| {
        let Some(list) = weak.upgrade() else { return false };
        if change == Change::Favorites {
            fill(&list);
        }
        true
    });
    let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(layout::chars(25)).css_classes(["shellship-sidebar"]).build();
    b.append(&scroll);
    b
}
