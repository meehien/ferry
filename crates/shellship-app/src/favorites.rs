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
    let s = settings::get();
    for enc in &s.favorites {
        if let Some(loc) = Location::decode(enc) {
            let name = s.favorite_names.get(enc).cloned().unwrap_or_else(|| default_name(&loc));
            let icon = if loc.server().is_some() { "folder-remote-symbolic" } else { "folder-symbolic" };
            add(name, icon, loc, true, &mut out);
        }
    }
    out
}

/// A favorite's name when it has not been given one.
pub fn default_name(loc: &Location) -> String {
    match loc {
        Location::Remote { server, .. } => format!("{} · {}", server.label(), loc.name()),
        l => l.name(),
    }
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
        list.append(&gtk::ListBoxRow::builder().child(&l).activatable(false).selectable(false).focusable(false).css_classes(["section"]).build());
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
            let buttons = gtk::Box::builder().spacing(2).valign(gtk::Align::Center).build();
            let enc = p.loc.encode();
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
            });
            buttons.append(&edit);
            buttons.append(&remove);
            buttons.upcast()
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

/// The favorites popover: places, servers, then New Connection… and Add
/// Current Folder. With `new_tab`, a pick opens a new tab of the active pane
/// (the tab bar's "+"); otherwise `win.open-location` decides (the star button).
pub fn popover(new_tab: bool) -> gtk::Popover {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    let footer = |icon: &str, label: &str, action: &str| {
        let b = gtk::Button::builder().action_name(action).css_classes(["flat", "shellship-favfoot"]).build();
        b.set_child(Some(&adw::ButtonContent::builder().icon_name(icon).label(label).build()));
        b
    };
    let connect = footer("network-server-symbolic", "New Connection…", "win.connect");
    let add = footer("starred-symbolic", "Add Current Folder to Favorites", "win.add-favorite");
    add.add_css_class("shellship-favadd");

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(320).css_classes(["shellship-favorites"]).build();
    content.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(480).build());
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&connect);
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
            let action = if new_tab { "win.open-location-tab" } else { "win.open-location" };
            let _ = p.activate_action(action, Some(&loc.encode().to_variant()));
        }
    });
    // The Connect dialog belongs to the window: close the popover first.
    for b in [&connect, &add] {
        b.connect_clicked(glib::clone!(#[weak] popover, move |_| popover.popdown()));
    }
    popover
}

pub fn button(labelled: bool) -> gtk::MenuButton {
    let b = gtk::MenuButton::builder().tooltip_text("Favorites").popover(&popover(false)).css_classes(["flat"]).build();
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
        } else {
            s.favorite_names.remove(&enc);
        }
    });
}

/// Change a favorite's location and name in place (same position in the list).
/// An empty name, or the default one, means "use the folder's name".
pub fn replace_favorite(old: &Location, new: &Location, name: &str) {
    let (old_enc, new_enc) = (old.encode(), new.encode());
    let name = name.trim();
    let custom = !(name.is_empty() || name == default_name(new) || name == default_name(old));
    settings::update(Change::Favorites, |s| {
        s.favorite_names.remove(&old_enc);
        match s.favorites.iter().position(|f| *f == old_enc) {
            Some(i) => s.favorites[i] = new_enc.clone(),
            None => s.favorites.push(new_enc.clone()),
        }
        // Editing onto a location that was already a favorite: keep one entry.
        let mut seen = false;
        s.favorites.retain(|f| f != &new_enc || !std::mem::replace(&mut seen, true));
        if custom {
            s.favorite_names.insert(new_enc, name.to_string());
        } else {
            s.favorite_names.remove(&new_enc);
        }
    });
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => home().join(rest.trim_start_matches('/')),
        _ => PathBuf::from(p),
    }
}

/// Read the edit form into a location, or say what is wrong.
pub fn location_from_form(on_server: bool, server: &str, port: &str, folder: &str) -> Result<Location, &'static str> {
    let folder = folder.trim();
    if !on_server {
        let p = expand_home(folder);
        if !p.is_absolute() {
            return Err("Enter a full folder path, like /home/you/projects or ~/projects.");
        }
        return Ok(Location::Local(p));
    }
    let mut s = Server::parse(server).ok_or("Enter a server: an alias from ~/.ssh/config, a host name, or user@host.")?;
    if !port.trim().is_empty() {
        s.port = Some(port.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or("The port must be a number from 1 to 65535.")?);
    }
    // Empty: the login folder.
    let path = folder.trim_end_matches('/');
    let path = if path.is_empty() && folder.starts_with('/') { "/" } else { path };
    Ok(Location::Remote { server: s, path: path.to_string() })
}

/// The Edit Favorite dialog: name, computer or server, folder.
pub fn edit_dialog(parent: &impl IsA<gtk::Widget>, loc: Location) {
    let dialog = adw::Dialog::builder().title("Edit Favorite").content_width(480).build();
    let page = adw::PreferencesPage::new();

    let names = settings::get().favorite_names;
    let name = adw::EntryRow::builder().title("Name").text(names.get(&loc.encode()).cloned().unwrap_or_else(|| default_name(&loc))).build();
    let g1 = adw::PreferencesGroup::new();
    g1.add(&name);
    page.add(&g1);

    let g2 = adw::PreferencesGroup::builder().title("Location").build();
    let kind = adw::ComboRow::builder().title("Where").model(&gtk::StringList::new(&["This computer", "Server"])).build();
    let server = adw::EntryRow::builder().title("Server (alias, host or user@host)").build();
    let port = adw::EntryRow::builder().title("Port (optional)").input_purpose(gtk::InputPurpose::Digits).build();
    let folder = adw::EntryRow::builder().title("Folder").build();
    match &loc {
        Location::Local(p) => folder.set_text(&tilde(p)),
        Location::Remote { server: s, path } => {
            kind.set_selected(1);
            server.set_text(&s.host);
            if let Some(p) = s.port {
                port.set_text(&p.to_string());
            }
            folder.set_text(path);
        }
    }
    let choose = gtk::Button::builder().icon_name("folder-open-symbolic").tooltip_text("Choose Folder…").valign(gtk::Align::Center).css_classes(["flat"]).build();
    folder.add_suffix(&choose);
    for r in [kind.upcast_ref::<gtk::Widget>(), server.upcast_ref(), port.upcast_ref(), folder.upcast_ref()] {
        g2.add(r);
    }
    let error = gtk::Label::builder().css_classes(["error", "caption"]).xalign(0.0).wrap(true).visible(false).margin_top(6).build();
    g2.add(&error);
    page.add(&g2);

    let sync_kind = {
        let (kind, server, port, folder, choose) = (kind.clone(), server.clone(), port.clone(), folder.clone(), choose.clone());
        move || {
            let remote = kind.selected() == 1;
            server.set_visible(remote);
            port.set_visible(remote);
            choose.set_visible(!remote);
            folder.set_title(if remote { "Folder (empty: login folder)" } else { "Folder" });
        }
    };
    sync_kind();
    kind.connect_selected_notify(move |_| sync_kind());

    let (d, f) = (dialog.clone(), folder.clone());
    choose.connect_clicked(move |_| {
        let fd = gtk::FileDialog::builder().title("Choose Folder").modal(true).build();
        let start = expand_home(&f.text());
        if start.is_dir() {
            fd.set_initial_folder(Some(&gio::File::for_path(start)));
        }
        let f = f.clone();
        let root = d.root().and_downcast::<gtk::Window>();
        fd.select_folder(root.as_ref(), gio::Cancellable::NONE, move |r| {
            if let Some(p) = r.ok().and_then(|file| file.path()) {
                f.set_text(&tilde(&p));
            }
        });
    });

    let remove = gtk::Button::builder().label("Remove from Favorites").css_classes(["destructive-action"]).halign(gtk::Align::Center).margin_top(12).build();
    let g3 = adw::PreferencesGroup::new();
    g3.add(&remove);
    page.add(&g3);
    let (d, l) = (dialog.clone(), loc.clone());
    remove.connect_clicked(move |_| {
        set_favorite(&l, false);
        d.close();
    });

    let save = gtk::Button::builder().label("Save").css_classes(["suggested-action"]).build();
    let submit = {
        let (dialog, name, kind, server, port, folder, error, loc) = (dialog.clone(), name.clone(), kind.clone(), server.clone(), port.clone(), folder.clone(), error.clone(), loc.clone());
        move || match location_from_form(kind.selected() == 1, &server.text(), &port.text(), &folder.text()) {
            Ok(new) => {
                replace_favorite(&loc, &new, &name.text());
                dialog.close();
            }
            Err(e) => {
                error.set_label(e);
                error.set_visible(true);
            }
        }
    };
    let submit = std::rc::Rc::new(submit);
    let s = submit.clone();
    save.connect_clicked(move |_| s());
    for row in [&name, &server, &port, &folder] {
        let s = submit.clone();
        row.connect_entry_activated(move |_| s());
    }

    let header = adw::HeaderBar::new();
    header.pack_end(&save);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&page));
    dialog.set_child(Some(&view));
    dialog.set_focus(Some(&name));
    dialog.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form() {
        let home = home();
        assert_eq!(location_from_form(false, "", "", "~/p"), Ok(Location::Local(home.join("p"))));
        assert_eq!(location_from_form(false, "", "", "/srv/x"), Ok(Location::Local("/srv/x".into())));
        assert!(location_from_form(false, "", "", "rel/x").is_err());
        let r = location_from_form(true, "deploy@ironbox", "2222", "/var/www/").unwrap();
        assert_eq!(r, Location::Remote { server: Server { host: "deploy@ironbox".into(), port: Some(2222) }, path: "/var/www".into() });
        assert_eq!(location_from_form(true, "ironbox", "", "/"), Ok(Location::Remote { server: Server::new("ironbox"), path: "/".into() }));
        assert_eq!(location_from_form(true, "ironbox", "", ""), Ok(Location::Remote { server: Server::new("ironbox"), path: String::new() }));
        assert!(location_from_form(true, "", "", "/x").is_err());
        assert!(location_from_form(true, "h", "70000", "/x").is_err());
        assert!(location_from_form(true, "h", "0", "/x").is_err());
    }

    #[test]
    fn replace_keeps_position_and_name() {
        let dir = std::env::temp_dir().join(format!("shellship-fav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _env = settings::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: tests that set this variable hold TEST_ENV.
        unsafe { std::env::set_var("SHELLSHIP_SETTINGS", dir.join("s.ini")) };
        let (a, b, c) = (Location::Local("/a".into()), Location::Local("/b".into()), Location::Local("/c".into()));
        for l in [&a, &b, &c] {
            set_favorite(l, true);
        }
        let b2 = Location::Remote { server: Server::new("ironbox"), path: "/srv".into() };
        replace_favorite(&b, &b2, "Server files");
        let s = settings::get();
        assert_eq!(s.favorites, [a.encode(), b2.encode(), c.encode()]);
        assert_eq!(s.favorite_names.get(&b2.encode()).map(String::as_str), Some("Server files"));
        // Back to the default name: nothing stored.
        replace_favorite(&b2, &b2, &default_name(&b2));
        assert!(settings::get().favorite_names.is_empty());
        // Editing onto an existing favorite keeps a single entry.
        replace_favorite(&b2, &a, "");
        assert_eq!(settings::get().favorites, [a.encode(), c.encode()]);
        set_favorite(&c, false);
        assert_eq!(settings::get().favorites, [a.encode()]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
