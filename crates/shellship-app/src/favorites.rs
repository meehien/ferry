//! Places: favorite folders (home, XDG folders, GTK bookmarks and ShellShip's own
//! favorites, local or on servers), servers from ~/.ssh/config, and devices.
//! Shown in the sidebar and in the star button's popover; rows trigger
//! `win.open-location`, so neither needs to know the panes.
//! The lists themselves are shellship_model::places; this is their GTK side.

use adw::prelude::*;
use gtk::{gio, glib};

use crate::icons;
use crate::layout;
use crate::conn::{self, Status};
use crate::vfs::{Location, Server};

pub use shellship_model::places::*;

/// Mounted file systems: the root and every mount with a local path.
pub fn devices() -> Vec<Place> {
    let mut out = vec![Place { name: "File System".into(), detail: "/".into(), icon: "drive-harddisk-symbolic", sign: Default::default(), loc: Location::Local("/".into()), right: None, shellship: false }];
    for mount in gio::VolumeMonitor::get().mounts() {
        if let Some(path) = mount.root().path() {
            let removable = mount.can_eject() || mount.can_unmount();
            out.push(Place {
                name: mount.name().to_string(),
                detail: tilde(&path),
                icon: if removable { "drive-removable-media-symbolic" } else { "drive-harddisk-symbolic" },
                sign: Default::default(),
                loc: Location::Local(path),
                right: None,
                shellship: false,
            });
        }
    }
    out
}

pub fn status_class(s: Status) -> &'static str {
    match s {
        Status::Online => "online",
        Status::Connecting => "connecting",
        Status::Offline => "offline",
    }
}

/// A status dot that follows the server's connection state.
pub fn status_dot(server: &Server) -> gtk::Box {
    let dot = gtk::Box::builder().css_classes(["status-dot", status_class(conn::status(server))]).valign(gtk::Align::Center).build();
    let (weak, me) = (dot.downgrade(), server.clone());
    conn::watch(move |s, status| {
        let Some(dot) = weak.upgrade() else { return false };
        if *s == me {
            for c in ["online", "connecting", "offline"] {
                dot.remove_css_class(c);
            }
            dot.add_css_class(status_class(status));
        }
        true
    });
    dot
}

/// `id`: of a favorite, or an encoded location.
pub fn open_action(widget: &impl IsA<gtk::Widget>, id: &str) {
    let _ = widget.as_ref().activate_action("win.open-location", Some(&id.to_variant()));
}

// ---- star button ---------------------------------------------------------------------

fn fill_popover(list: &gtk::ListBox) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let row = |icon: gtk::Widget, name: &str, detail: &gtk::Label, suffix: Option<gtk::Widget>, target: String| {
        let b = layout::line(2);
        icon.add_css_class("item-icon");
        b.append(&icon);
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
        text.append(&gtk::Label::builder().label(name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
        detail.set_xalign(0.0);
        detail.add_css_class("detail");
        detail.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        text.append(detail);
        b.append(&text);
        if let Some(s) = suffix {
            b.append(&s);
        }
        let r = gtk::ListBoxRow::builder().child(&b).build();
        // SAFETY: the id is only read back as the same type in row-activated.
        unsafe { r.set_data("shellship-location", target) };
        list.append(&r);
    };
    for p in places() {
        let suffix = p.shellship.then(|| {
            let buttons = gtk::Box::builder().spacing(layout::half()).valign(gtk::Align::Center).css_classes(["at-end"]).build();
            let enc = p.id();
            let edit = gtk::Button::builder().icon_name("document-edit-symbolic").tooltip_text("Edit Favorite").css_classes(["flat", "circular"]).build();
            let e = enc.clone();
            edit.connect_clicked(move |b| {
                // The dialog belongs to the window: close the popover first.
                if let Some(p) = b.ancestor(gtk::Popover::static_type()) {
                    p.downcast::<gtk::Popover>().unwrap().popdown();
                }
                let _ = b.activate_action("win.edit-favorite", Some(&e.to_variant()));
            });
            let remove = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove from Favorites").css_classes(["flat", "circular"]).build();
            remove.connect_clicked(move |b| {
                let _ = b.activate_action("win.remove-favorite", Some(&enc.to_variant()));
                if let Some(row) = b.ancestor(gtk::ListBoxRow::static_type()) {
                    row.set_visible(false);
                }
            });
            buttons.append(&edit);
            buttons.append(&remove);
            buttons.upcast()
        });
        row(icons::sign(&p.sign, p.icon, 16), &p.name, &gtk::Label::new(Some(&p.detail)), suffix, p.id());
    }
}

/// The favorites, then Add to Favorites… (the star button).
fn popover() -> gtk::Popover {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    let footer = |icon: &str, label: &str, action: &str| {
        let b = gtk::Button::builder().action_name(action).css_classes(["flat", "shellship-favfoot"]).build();
        b.set_child(Some(&adw::ButtonContent::builder().icon_name(icon).label(label).build()));
        b
    };
    let add = footer("starred-symbolic", shellship_model::actions::label("add-favorite"), "win.add-favorite");
    add.add_css_class("shellship-favadd");

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).width_request(layout::chars(36)).css_classes(["shellship-favorites"]).build();
    content.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(layout::lines(26)).build());
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&add);
    let popover = gtk::Popover::builder().child(&content).build();
    // Fresh contents every time it opens.
    let l = list.clone();
    popover.connect_show(move |_| fill_popover(&l));
    let p = popover.clone();
    list.connect_row_activated(move |_, row| {
        // SAFETY: set in fill_popover with this type.
        if let Some(id) = unsafe { row.data::<String>("shellship-location") } {
            let id = unsafe { id.as_ref() }.clone();
            p.popdown();
            let _ = p.activate_action("win.open-location", Some(&id.to_variant()));
        }
    });
    // The dialog belongs to the window: close the popover first.
    add.connect_clicked(glib::clone!(#[weak] popover, move |_| popover.popdown()));
    popover
}

pub fn button() -> gtk::MenuButton {
    let b = gtk::MenuButton::builder().tooltip_text("Favorites").popover(&popover()).css_classes(["flat"]).build();
    layout::quiet(&b);
    b
}
