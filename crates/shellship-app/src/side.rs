//! The sidebar: favorites, servers, devices and tags.

use std::cell::RefCell;

use adw::prelude::*;
use gtk::gdk;
use shellship_ui::draw::Place;
use shellship_ui::user;

use crate::{icons, layout, menu};

pub struct Side {
    pub widget: gtk::Box,
    list: gtk::ListBox,
    shown: RefCell<Vec<Place>>,
}

impl Side {
    pub fn new() -> Side {
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        list.connect_row_activated(|_, row| user::place(row.index() as usize, false));
        let click = gtk::GestureClick::builder().button(0).build();
        click.connect_pressed(|g, _, x, y| {
            let Some(list) = g.widget().and_downcast::<gtk::ListBox>() else { return };
            let Some(row) = list.row_at_y(y as i32) else { return };
            match g.current_button() {
                gdk::BUTTON_SECONDARY => user::place_menu(row.index() as usize, layout::at(&list, x, y)),
                gdk::BUTTON_MIDDLE => user::place(row.index() as usize, true),
                _ => return,
            }
            g.set_state(gtk::EventSequenceState::Claimed);
        });
        list.add_controller(click);
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
        let widget = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(layout::chars(25)).visible(false).css_classes(["shellship-sidebar"]).build();
        widget.append(&scroll);
        Side { widget, list, shown: RefCell::default() }
    }

    /// The rows that are the same stay.
    pub fn show(&self, all: &[Place]) {
        let was = self.shown.replace(all.to_vec());
        for (n, p) in all.iter().enumerate() {
            if was.get(n) == Some(p) {
                continue;
            }
            if let Some(old) = self.list.row_at_index(n as i32) {
                self.list.remove(&old);
            }
            self.list.insert(&row(p), n as i32);
        }
        while let Some(more) = self.list.row_at_index(all.len() as i32) {
            self.list.remove(&more);
        }
    }
}

fn row(p: &Place) -> gtk::ListBoxRow {
    if p.header {
        let title = gtk::Label::builder().label(&p.title).xalign(0.0).css_classes(["section-title"]).build();
        return gtk::ListBoxRow::builder().child(&title).activatable(false).selectable(false).focusable(false).css_classes(["section"]).build();
    }
    let b = layout::line(1);
    match p.colour {
        Some(c) => {
            let dot = menu::dot(c);
            dot.set_margin_start(layout::half());
            dot.set_margin_end(layout::half());
            b.append(&dot);
        }
        None => {
            let icon = icons::image(&p.icon, p.tint, 16);
            icon.add_css_class("item-icon");
            b.append(&icon);
        }
    }
    b.append(&gtk::Label::builder().label(&p.title).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build());
    if !p.aside.is_empty() {
        b.append(&gtk::Label::builder().label(&p.aside).css_classes(["detail"]).build());
    }
    if p.server {
        let state = if p.connected { "online" } else if p.connecting { "connecting" } else { "offline" };
        b.append(&gtk::Box::builder().css_classes(["status-dot", state]).valign(gtk::Align::Center).build());
    }
    let row = gtk::ListBoxRow::builder().child(&b).tooltip_text(&p.detail).build();
    if p.on {
        row.add_css_class("chosen");
    }
    row
}
