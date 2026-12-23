//! Places: favorite folders (home, XDG folders, GTK bookmarks and ShellShip's own
//! favorites, local or on servers) and servers from ~/.ssh/config, as the
//! sidebar and the favorites popover list them. Mounted devices come from the
//! front end (GIO or Solid).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::settings::{self, Change};
use crate::vfs::{Location, Server};

/// One place. `icon` is a freedesktop icon name.
pub struct Place {
    pub name: String,
    pub detail: String,
    pub icon: &'static str,
    pub loc: Location,
    /// A favorite, which can be edited and removed. Devices are none.
    pub shellship: bool,
}

pub fn home() -> PathBuf {
    shellship_core::os::home()
}

/// A local path with the home folder as "~".
pub fn tilde(p: &std::path::Path) -> String {
    match p.strip_prefix(home()) {
        // Windows doesn't know it.
        _ if cfg!(windows) => p.display().to_string(),
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// An XDG user folder (DESKTOP, DOCUMENTS, DOWNLOAD…) from user-dirs.dirs, as
/// GLib's g_get_user_special_dir reads it (the desktop defaults to ~/Desktop).
pub fn user_dir(name: &str) -> Option<PathBuf> {
    if let Some(p) = shellship_core::os::user_folder(name) {
        return Some(p);
    }
    let text = std::fs::read_to_string(crate::util::config_dir().join("user-dirs.dirs")).unwrap_or_default();
    let key = format!("XDG_{name}_DIR");
    let found = text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once('=')?;
        if k.trim() != key {
            return None;
        }
        let v = v.trim().strip_prefix('"')?.strip_suffix('"')?;
        let p = match v.strip_prefix("$HOME") {
            Some(rest) => home().join(rest.trim_start_matches('/')),
            None if v.starts_with('/') => PathBuf::from(v),
            None => return None,
        };
        Some(p)
    });
    found.or_else(|| (name == "DESKTOP").then(|| home().join("Desktop")))
}

fn add(name: String, icon: &'static str, loc: Location, out: &mut Vec<Place>) {
    if out.iter().any(|p: &Place| p.loc == loc) {
        return;
    }
    let detail = match &loc {
        Location::Local(p) => tilde(p),
        l => l.display(),
    };
    out.push(Place { name, detail, icon, loc, shellship: true });
}

/// The folders that every user has, and the bookmarks of the desktop.
fn of_the_system() -> Vec<Place> {
    let mut out = Vec::new();
    let user = shellship_core::os::user_name();
    add(user, "user-home-symbolic", Location::Local(home()), &mut out);
    for (dir, icon) in [
        ("DESKTOP", "user-desktop-symbolic"),
        ("DOCUMENTS", "folder-documents-symbolic"),
        ("DOWNLOAD", "folder-download-symbolic"),
    ] {
        if let Some(p) = user_dir(dir).filter(|p| p.is_dir() && *p != home()) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            add(name, icon, Location::Local(p), &mut out);
        }
    }
    // GTK bookmarks (shared with Files and Dolphin's GTK dialogs).
    if let Ok(text) = std::fs::read_to_string(crate::util::config_dir().join("gtk-3.0").join("bookmarks")) {
        for line in text.lines() {
            let (uri, label) = line.split_once(' ').unwrap_or((line, ""));
            if let Some(Location::Local(path)) = uri.starts_with("file://").then(|| Location::from_uri(uri)).flatten() {
                let name = if label.is_empty() { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { label.to_string() };
                add(name, "folder-symbolic", Location::Local(path), &mut out);
            }
        }
    }
    out
}

/// Favorite folders, in sidebar order.
pub fn places() -> Vec<Place> {
    let s = settings::get();
    let mut out = of_the_system();
    out.retain(|p| !s.hidden_places.contains(&p.loc.encode()));
    for enc in &s.favorites {
        if let Some(loc) = Location::decode(enc) {
            let name = s.favorite_names.get(enc).cloned().unwrap_or_else(|| default_name(&loc));
            let icon = if loc.server().is_some() { "folder-remote-symbolic" } else { "folder-symbolic" };
            add(name, icon, loc, &mut out);
        }
    }
    out
}

/// A favorite's name when it has not been given one.
pub fn default_name(loc: &Location) -> String {
    match loc {
        Location::Remote { server, .. } => format!("{} · {}", crate::sites::title(server), loc.name()),
        l => l.name(),
    }
}

/// Saved connections and the hosts of ~/.ssh/config.
pub fn servers() -> Vec<Server> {
    crate::sites::all().into_iter().map(|s| s.server).collect()
}

thread_local! {
    static SUMMARIES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// "user@address via jump" for a server, from `ssh -G` (cached).
pub async fn summary(server: &Server) -> Option<String> {
    let label = server.label();
    if let Some(s) = SUMMARIES.with(|m| m.borrow().get(&label).cloned()) {
        return Some(s);
    }
    let r = crate::rt::run(crate::sshconfig::resolve(crate::conn::target_for(server))).await?;
    let s = r.summary();
    SUMMARIES.with(|m| m.borrow_mut().insert(label, s.clone()));
    Some(s)
}

/// After the options of a connection changed.
pub(crate) fn forget_summaries() {
    SUMMARIES.with(|m| m.borrow_mut().clear());
}

/// Add or remove a ShellShip favorite.
pub fn set_favorite(loc: &Location, on: bool) {
    let enc = loc.encode();
    let of_the_system = of_the_system().iter().any(|p| p.loc == *loc);
    settings::update(Change::Favorites, |s| {
        s.favorites.retain(|f| *f != enc);
        s.hidden_places.retain(|f| *f != enc);
        if !on {
            s.favorite_names.remove(&enc);
        }
        match (of_the_system, on) {
            (true, false) => s.hidden_places.push(enc),
            (false, true) => s.favorites.push(enc),
            _ => {}
        }
    });
}

#[must_use]
pub fn is_favorite(loc: &Location) -> bool {
    places().iter().any(|p| p.loc == *loc)
}

/// Change a favorite's location and name in place (same position in the list).
/// An empty name, or the default one, means "use the folder's name".
pub fn replace_favorite(old: &Location, new: &Location, name: &str) {
    let (old_enc, new_enc) = (old.encode(), new.encode());
    let name = name.trim();
    let custom = !(name.is_empty() || name == default_name(new) || name == default_name(old));
    let of_the_system = of_the_system().iter().any(|p| p.loc == *old);
    settings::update(Change::Favorites, |s| {
        // From now on it is one of ShellShip's own.
        if of_the_system && !s.hidden_places.contains(&old_enc) {
            s.hidden_places.push(old_enc.clone());
        }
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

/// "~" and "~/…" as the home folder.
pub fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix('~') {
        Some("") => home(),
        Some(rest) if rest.starts_with(std::path::is_separator) => home().join(rest.trim_start_matches(std::path::is_separator)),
        _ => PathBuf::from(p),
    }
}

/// The folder where relative paths start: the one with the program when ShellShip is portable, otherwise that of its settings.
pub fn shellship_dir() -> PathBuf {
    settings::folder()
}

/// A path as the user types it: also "~/…", and relative to ShellShip's folder.
pub fn expand(p: &str) -> PathBuf {
    let path = expand_home(p.trim());
    if path.as_os_str().is_empty() || path.is_absolute() { path } else { shellship_dir().join(path) }
}

/// The shortest text for a path that [`expand`] reads: it still fits when ShellShip's folder goes to another place.
pub fn shorten(path: &std::path::Path) -> String {
    match path.strip_prefix(shellship_dir()) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
        _ => tilde(path),
    }
}

/// Why a text is no folder on this computer.
pub const FULL_PATH: &str = if cfg!(windows) { r"Enter a full folder path, like C:\Projects or ~\projects." } else { "Enter a full folder path, like /home/you/projects or ~/projects." };

/// Read the edit form into a location, or say what is wrong.
pub fn location_from_form(on_server: bool, server: &str, port: &str, folder: &str) -> Result<Location, &'static str> {
    let folder = folder.trim();
    if !on_server {
        let p = expand_home(folder);
        if !p.is_absolute() {
            return Err(FULL_PATH);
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

/// Remember a visited folder for Quick Open (most recent first, 40 kept).
pub fn remember_recent(loc: &Location) {
    let enc = loc.encode();
    if settings::get().recent.first() != Some(&enc) {
        settings::update(Change::Session, |s| {
            s.recent.retain(|r| *r != enc);
            s.recent.insert(0, enc);
            s.recent.truncate(40);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form() {
        let home = home();
        assert_eq!(location_from_form(false, "", "", "~/p"), Ok(Location::Local(home.join("p"))));
        let full = if cfg!(windows) { "D:/srv/x" } else { "/srv/x" };
        assert_eq!(location_from_form(false, "", "", full), Ok(Location::Local(full.into())));
        assert!(location_from_form(false, "", "", "rel/x").is_err());
        let r = location_from_form(true, "deploy@web", "2222", "/var/www/").unwrap();
        assert_eq!(r, Location::Remote { server: Server { host: "deploy@web".into(), port: Some(2222) }, path: "/var/www".into() });
        assert_eq!(location_from_form(true, "web", "", "/"), Ok(Location::Remote { server: Server::new("web"), path: "/".into() }));
        assert_eq!(location_from_form(true, "web", "", ""), Ok(Location::Remote { server: Server::new("web"), path: String::new() }));
        assert!(location_from_form(true, "", "", "/x").is_err());
        assert!(location_from_form(true, "h", "70000", "/x").is_err());
        assert!(location_from_form(true, "h", "0", "/x").is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_user_dirs() {
        let dir = std::env::temp_dir().join(format!("shellship-xdg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("user-dirs.dirs"), "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_DOCUMENTS_DIR=\"/data/docs\"\nXDG_MUSIC_DIR=\"relative\"\n").unwrap();
        let _env = settings::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let old = std::env::var_os("XDG_CONFIG_HOME");
        // SAFETY: tests that set environment variables hold TEST_ENV.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
        assert_eq!(user_dir("DOWNLOAD"), Some(home().join("Downloads")));
        assert_eq!(user_dir("DOCUMENTS"), Some(PathBuf::from("/data/docs")));
        assert_eq!(user_dir("MUSIC"), None);
        assert_eq!(user_dir("DESKTOP"), Some(home().join("Desktop")));
        match old {
            Some(v) => unsafe { std::env::set_var("XDG_CONFIG_HOME", v) },
            None => unsafe { std::env::remove_var("XDG_CONFIG_HOME") },
        }
        let _ = std::fs::remove_dir_all(dir);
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
        let b2 = Location::Remote { server: Server::new("web"), path: "/srv".into() };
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

    #[test]
    fn folders_of_the_system_can_go() {
        crate::sites::tests::alone("", |dir| {
            let home = Location::Local(dir.into());
            assert!(is_favorite(&home) && places()[0].loc == home);
            set_favorite(&home, false);
            settings::forget();
            assert!(!is_favorite(&home) && settings::get().favorites.is_empty());
            set_favorite(&home, true);
            assert!(places()[0].loc == home && settings::peek(|s| s.favorites.is_empty() && s.hidden_places.is_empty()));
            replace_favorite(&home, &home, "Mine");
            assert_eq!(places().iter().filter(|p| p.loc == home).map(|p| p.name.clone()).collect::<Vec<_>>(), ["Mine"]);
            set_favorite(&home, false);
            assert!(!is_favorite(&home));
        });
    }
}
