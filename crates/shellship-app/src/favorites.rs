//! Places: favorite folders (home, XDG folders, GTK bookmarks and ShellShip's own
//! favorites, local or on servers), servers from ~/.ssh/config, and devices.
//! Shown in the sidebar and in the star button's popover; rows trigger
//! `win.open-location`, so neither needs to know the panes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::conn::{self, Status};
use crate::settings::{self, Change};
use crate::vfs::{Location, Server};

pub struct Place {
    pub name: String,
    pub detail: String,
    pub icon: &'static str,
    pub loc: Location,
    /// One of ShellShip's own favorites (can be removed here).
    pub shellship: bool,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn tilde(p: &std::path::Path) -> String {
    match p.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Favorite folders, in sidebar order.
pub fn places() -> Vec<Place> {
    let mut out = Vec::new();
    let add = |name: String, icon: &'static str, loc: Location, shellship: bool, out: &mut Vec<Place>| {
        if out.iter().any(|p: &Place| p.loc == loc) {
            return;
        }
        let detail = match &loc {
            Location::Local(p) => tilde(p),
            l => l.display(),
        };
        out.push(Place { name, detail, icon, loc, shellship });
    };
    let user = std::env::var("USER").unwrap_or_else(|_| "Home".into());
    add(user, "user-home-symbolic", Location::Local(home()), false, &mut out);
    for (dir, icon) in [
        (glib::UserDirectory::Desktop, "user-desktop-symbolic"),
        (glib::UserDirectory::Documents, "folder-documents-symbolic"),
        (glib::UserDirectory::Downloads, "folder-download-symbolic"),
    ] {
        if let Some(p) = glib::user_special_dir(dir).filter(|p| p.is_dir() && *p != home()) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            add(name, icon, Location::Local(p), false, &mut out);
        }
    }
    // GTK bookmarks (shared with Files and Dolphin's GTK dialogs).
    if let Ok(text) = std::fs::read_to_string(glib::user_config_dir().join("gtk-3.0").join("bookmarks")) {
        for line in text.lines() {
            let (uri, label) = line.split_once(' ').unwrap_or((line, ""));
            if let Ok((path, _)) = glib::filename_from_uri(uri) {
                let name = if label.is_empty() { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { label.to_string() };
                add(name, "folder-symbolic", Location::Local(path), false, &mut out);
            }
        }
    }
    for enc in settings::get().favorites {
        if let Some(loc) = Location::decode(&enc) {
            let name = match &loc {
                Location::Remote { server, .. } => format!("{} · {}", server.label(), loc.name()),
                l => l.name(),
            };
            let icon = if loc.server().is_some() { "folder-remote-symbolic" } else { "folder-symbolic" };
            add(name, icon, loc, true, &mut out);
        }
    }
    out
}

/// Servers from ~/.ssh/config.
pub fn servers() -> Vec<Server> {
    crate::sshconfig::hosts().iter().map(|h| Server::new(h)).collect()
}

/// Mounted file systems: the root and every mount with a local path.
pub fn devices() -> Vec<Place> {
    let mut out = vec![Place { name: "File System".into(), detail: "/".into(), icon: "drive-harddisk-symbolic", loc: Location::Local("/".into()), shellship: false }];
    for mount in gio::VolumeMonitor::get().mounts() {
        if let Some(path) = mount.root().path() {
            let removable = mount.can_eject() || mount.can_unmount();
            out.push(Place {
                name: mount.name().to_string(),
                detail: tilde(&path),
                icon: if removable { "drive-removable-media-symbolic" } else { "drive-harddisk-symbolic" },
                loc: Location::Local(path),
                shellship: false,
            });
        }
    }
    out
}

thread_local! {
    static SUMMARIES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// "user@address via jump" for an alias, from `ssh -G` (cached), set on `label` when known.
pub fn fill_summary(alias: &str, label: &gtk::Label) {
    if let Some(s) = SUMMARIES.with(|m| m.borrow().get(alias).cloned()) {
        label.set_label(&s);
        return;
    }
    let (alias, weak) = (alias.to_string(), label.downgrade());
    glib::spawn_future_local(async move {
        let a = alias.clone();
        let Some(r) = crate::rt::run(crate::sshconfig::resolve(a)).await else { return };
        let s = r.summary();
        SUMMARIES.with(|m| m.borrow_mut().insert(alias, s.clone()));
        if let Some(l) = weak.upgrade() {
            l.set_label(&s);
        }
    });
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

pub fn open_action(widget: &impl IsA<gtk::Widget>, loc: &Location) {
    let _ = widget.as_ref().activate_action("win.open-location", Some(&loc.encode().to_variant()));
}

// ---- star button ---------------------------------------------------------------------

fn fill_popover(list: &gtk::ListBox) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let heading = |title: &str| {
        let l = gtk::Label::builder().label(title).xalign(0.0).css_classes(["section-title"]).build();
        list.append(&gtk::ListBoxRow::builder().child(&l).activatable(false).selectable(false).css_classes(["section"]).build());
    };
    let row = |icon: &str, name: &str, detail: &gtk::Label, suffix: Option<gtk::Widget>, target: Location| {
        let b = gtk::Box::builder().spacing(10).build();
        b.append(&gtk::Image::builder().icon_name(icon).css_classes(["item-icon"]).build());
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
        // SAFETY: the location is only read back as the same type in row-activated.
        unsafe { r.set_data("shellship-location", target) };
        list.append(&r);
    };
    heading("FOLDERS");
    for p in places() {
        let suffix = p.shellship.then(|| {
            let b = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove from Favorites").valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
            let enc = p.loc.encode();
            b.connect_clicked(move |b| {
                let _ = b.activate_action("win.remove-favorite", Some(&enc.to_variant()));
            });
            b.upcast()
        });
        row(p.icon, &p.name, &gtk::Label::new(Some(&p.detail)), suffix, p.loc);
    }
    let servers = servers();
    if !servers.is_empty() {
        heading("SERVERS");
        for s in servers {
            let detail = gtk::Label::new(Some(""));
            fill_summary(&s.host, &detail);
            row("network-server-symbolic", &s.label(), &detail, Some(status_dot(&s).upcast()), Location::Remote { server: s, path: String::new() });
        }
    }
}

pub fn button(labelled: bool) -> gtk::MenuButton {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    let add = gtk::Button::builder().action_name("win.add-favorite").css_classes(["flat", "shellship-favadd"]).build();
    add.set_child(Some(&adw::ButtonContent::builder().icon_name("starred-symbolic").label("Add Current Folder to Favorites").build()));

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(320).css_classes(["shellship-favorites"]).build();
    content.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(480).build());
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&add);
    let popover = gtk::Popover::builder().child(&content).build();
    // Fresh contents every time it opens.
    let l = list.clone();
    popover.connect_show(move |_| fill_popover(&l));
    let p = popover.clone();
    list.connect_row_activated(move |_, row| {
        // SAFETY: set in fill_popover with this type.
        if let Some(loc) = unsafe { row.data::<Location>("shellship-location") } {
            let loc = unsafe { loc.as_ref() }.clone();
            p.popdown();
            open_action(&p, &loc);
        }
    });
    add.connect_clicked(glib::clone!(#[weak] popover, move |_| popover.popdown()));

    let b = gtk::MenuButton::builder().tooltip_text("Favorites").popover(&popover).css_classes(["flat"]).build();
    if labelled {
        b.set_child(Some(&adw::ButtonContent::builder().icon_name("starred-symbolic").label("Favorites").build()));
        b.add_css_class("shellship-action");
    } else {
        b.set_icon_name("starred-symbolic");
    }
    b
}

/// Add or remove a ShellShip favorite.
pub fn set_favorite(loc: &Location, on: bool) {
    let enc = loc.encode();
    settings::update(Change::Favorites, |s| {
        s.favorites.retain(|f| *f != enc);
        if on {
            s.favorites.push(enc);
        }
    });
}
