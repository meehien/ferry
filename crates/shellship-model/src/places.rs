//! Places: favorite folders (home, XDG folders, GTK bookmarks and ShellShip's own
//! favorites, local or on servers) and servers from ~/.ssh/config, as the
//! sidebar and the favorites popover list them. Mounted devices come from the
//! front end (GIO or Solid).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::settings::{self, Change};
use crate::signs::Sign;
use crate::sites;
use crate::vfs::{Location, Server};

/// One place. `icon` is a freedesktop icon name.
pub struct Place {
    pub name: String,
    pub detail: String,
    pub icon: &'static str,
    /// One that the user has chosen for it, or for its connection; the colour is that of the connection.
    pub sign: Sign,
    /// Its folder. Of a pair, the one in the left pane.
    pub loc: Location,
    /// Of a pair: the folder in the right pane.
    pub right: Option<Location>,
    /// A favorite, which can be edited and removed. Devices are none.
    pub shellship: bool,
}

pub fn home() -> PathBuf {
    shellship_core::os::home()
}

impl Place {
    /// As [`encode`] writes it.
    #[must_use]
    pub fn id(&self) -> String {
        encode(&self.loc, self.right.as_ref())
    }
}

/// A favorite as it is stored: a folder, or a pair for both panes, which has the length of the first one in front.
#[must_use]
pub fn encode(loc: &Location, right: Option<&Location>) -> String {
    let left = loc.encode();
    match right {
        Some(r) => format!("{PAIR}{}|{left}{}", left.len(), r.encode()),
        None => left,
    }
}

const PAIR: &str = "panes|";

/// What [`encode`] has written.
#[must_use]
pub fn decode(id: &str) -> Option<(Location, Option<Location>)> {
    let Some(rest) = id.strip_prefix(PAIR) else { return Some((Location::decode(id)?, None)) };
    let (len, both) = rest.split_once('|')?;
    let (left, right) = both.split_at_checked(len.parse().ok()?)?;
    Some((Location::decode(left)?, Some(Location::decode(right)?)))
}

/// A pair needs both panes.
pub fn show_both_panes() {
    if settings::peek(|s| s.panes == "one") {
        settings::update(Change::Layout, |s| s.panes = "side".into());
    }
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

fn detail(loc: &Location) -> String {
    match loc {
        Location::Local(p) => tilde(p),
        l => l.display(),
    }
}

fn add(name: String, icon: &'static str, loc: Location, out: &mut Vec<Place>) {
    if out.iter().any(|p: &Place| p.right.is_none() && p.loc == loc) {
        return;
    }
    let sign = loc.server().map(|s| Sign { icon: sites::value(&s.label(), "icon"), colour: sites::value(&s.label(), "colour") }).unwrap_or_default();
    out.push(Place { name, detail: detail(&loc), icon, sign, loc, right: None, shellship: true });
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

/// The favorites, in the order of the sidebar.
pub fn places() -> Vec<Place> {
    let s = settings::get();
    let mut out = of_the_system();
    out.retain(|p| !s.hidden_places.contains(&p.loc.encode()));
    for enc in &s.favorites {
        let Some((loc, right)) = decode(enc) else { continue };
        let name = s.favorite_names.get(enc).cloned().unwrap_or_else(|| default_name(&loc, right.as_ref()));
        if let Some(right) = right {
            let detail = format!("{} ↔ {}", detail(&loc), detail(&right));
            out.push(Place { name, detail, icon: "view-dual-symbolic", sign: Sign::default(), loc, right: Some(right), shellship: true });
        } else {
            let icon = if loc.server().is_some() { "folder-remote-symbolic" } else { "folder-symbolic" };
            add(name, icon, loc, &mut out);
        }
        if let (Some(own), Some(p)) = (s.favorite_icons.get(enc), out.iter_mut().find(|p| p.id() == *enc)) {
            p.sign.icon.clone_from(own);
        }
    }
    out
}

/// A favorite's name when it has not been given one.
pub fn default_name(loc: &Location, right: Option<&Location>) -> String {
    let one = |l: &Location| match l {
        Location::Remote { server, path } if !path.is_empty() => format!("{} · {}", crate::sites::title(server), l.name()),
        l => l.name(),
    };
    match right {
        Some(r) => format!("{} ↔ {}", one(loc), one(r)),
        None => one(loc),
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

/// Take a favorite out of the list.
pub fn remove(id: &str) {
    let of_the_system = is_of_the_system(id);
    settings::update(Change::Favorites, |s| {
        s.favorites.retain(|f| f != id);
        s.favorite_names.remove(id);
        s.favorite_icons.remove(id);
        s.hidden_places.retain(|f| f != id);
        if of_the_system {
            s.hidden_places.push(id.into());
        }
    });
}

fn is_of_the_system(id: &str) -> bool {
    of_the_system().iter().any(|p| p.id() == id)
}

#[must_use]
pub fn is_favorite(id: &str) -> bool {
    places().iter().any(|p| p.id() == id)
}

/// Store a favorite: a new one, or in the place of `old`. An empty name, or the default one, means that it follows the folders.
/// `icon`: one of its own, or "".
pub fn save(old: Option<&str>, new: &str, name: &str, icon: &str) {
    let Some((loc, right)) = decode(new) else { return };
    let name = name.trim();
    let usual = |id: &str| decode(id).is_some_and(|(l, r)| name == default_name(&l, r.as_ref()));
    let custom = !(name.is_empty() || name == default_name(&loc, right.as_ref()) || old.is_some_and(usual));
    let (was, is) = (old.is_some_and(is_of_the_system), is_of_the_system(new));
    settings::update(Change::Favorites, |s| {
        if let Some(old) = old {
            s.favorite_names.remove(old);
            s.favorite_icons.remove(old);
            // From now on it is one of ShellShip's own.
            if was && !s.hidden_places.iter().any(|p| p == old) {
                s.hidden_places.push(old.into());
            }
        } else if is && !custom && icon.is_empty() {
            // The folder comes back as it was.
            return s.hidden_places.retain(|p| p != new);
        }
        // With a name of its own it takes the place of the one that the system has.
        if is && !s.hidden_places.iter().any(|p| p == new) {
            s.hidden_places.push(new.into());
        }
        match s.favorites.iter().position(|f| Some(f.as_str()) == old) {
            Some(i) => s.favorites[i] = new.into(),
            None => s.favorites.push(new.into()),
        }
        // One that was there already stays the only one.
        let mut seen = false;
        s.favorites.retain(|f| f != new || !std::mem::replace(&mut seen, true));
        if custom {
            s.favorite_names.insert(new.into(), name.to_string());
        } else {
            s.favorite_names.remove(new);
        }
        if icon.is_empty() { s.favorite_icons.remove(new) } else { s.favorite_icons.insert(new.into(), icon.into()) };
    });
}

/// Where a favorite would be after a step up (-1) or down (1). Those of the system stay in front.
fn after(s: &settings::Settings, id: &str, step: isize) -> Option<(usize, usize)> {
    let from = s.favorites.iter().position(|f| f == id)?;
    Some((from, from.checked_add_signed(step).filter(|to| *to < s.favorites.len())?))
}

#[must_use]
pub fn can_move(id: &str, step: isize) -> bool {
    settings::peek(|s| after(s, id, step).is_some())
}

pub fn shift(id: &str, step: isize) {
    settings::update(Change::Favorites, |s| {
        if let Some((from, to)) = after(s, id, step) {
            s.favorites.swap(from, to);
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

/// A folder as it is written in a form: "~/projects", or "sftp://server/folder".
#[must_use]
pub fn written(loc: &Location) -> String {
    match loc {
        Location::Local(p) => tilde(p),
        l => l.uri(),
    }
}

/// What [`written`] means, or what is wrong with it.
pub fn read(text: &str) -> Result<Location, &'static str> {
    let text = text.trim();
    if text.contains("://") {
        let loc = Location::from_uri(text).ok_or("Enter a server folder like sftp://user@host/folder.")?;
        // The folder "/" stays.
        return Ok(match loc {
            Location::Remote { server, path } if path.len() > 1 => Location::Remote { server, path: path.trim_end_matches('/').into() },
            l => l,
        });
    }
    let p = expand_home(text);
    if p.is_absolute() { Ok(Location::Local(p)) } else { Err(FULL_PATH) }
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
    fn forms() {
        let home = home();
        assert_eq!(read(" ~/p "), Ok(Location::Local(home.join("p"))));
        let full = if cfg!(windows) { "D:/srv/x" } else { "/srv/x" };
        assert_eq!(read(full), Ok(Location::Local(full.into())));
        for l in ["sftp|deploy@web|2222|/var/www x", "sftp|web||/", "sftp|web||"] {
            let l = Location::decode(l).unwrap();
            assert_eq!(read(&written(&l)), Ok(l));
        }
        assert_eq!(read("sftp://web/srv/").unwrap().encode(), "sftp|web||/srv");
        for wrong in ["", "rel/x", "http://web/x", "sftp://", "sftp://h:70000/x"] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn pairs() {
        let at = |s: &str| Location::decode(s).unwrap();
        for (l, r) in [("local|/a|b", "sftp|me@web|22|/x|y"), ("sftp|web||", "local|/ä")] {
            let id = encode(&at(l), Some(&at(r)));
            assert_eq!(decode(&id), Some((at(l), Some(at(r)))));
            assert!(Location::decode(&id).is_none(), "no folder");
        }
        assert_eq!(decode("local|/a"), Some((at("local|/a"), None)));
        for wrong in ["", "panes|", "panes|x|local|/a", "panes|99|local|/a", "panes|8|local|/a", "panes|9|local|/ä"] {
            assert!(decode(wrong).is_none(), "{wrong}");
        }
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
    fn a_favorite_keeps_its_place_and_name() {
        crate::sites::tests::alone("", |_| {
            let id = |p: &str| Location::Local(p.into()).encode();
            let (a, b, c) = (id("/a"), id("/b"), id("/c"));
            for f in [&a, &b, &c] {
                save(None, f, "", "");
            }
            let web = Location::Remote { server: Server::new("web"), path: "/srv".into() };
            let both = encode(&Location::Local("/b".into()), Some(&web));
            save(Some(&b), &both, "Website", "");
            settings::forget();
            assert_eq!(settings::get().favorites, [a.clone(), both.clone(), c.clone()]);
            let p = places().into_iter().find(|p| p.right.is_some()).unwrap();
            assert_eq!((p.name.as_str(), p.detail.as_str(), p.id() == both), ("Website", "/b ↔ web:/srv", true));
            // The default name is not stored.
            save(Some(&both), &both, "b ↔ web · srv", "");
            assert!(settings::peek(|s| s.favorite_names.is_empty()));
            assert!(!can_move(&a, -1) && can_move(&a, 1) && !can_move(&c, 1));
            shift(&c, -1);
            shift(&c, -1);
            shift(&c, -1);
            assert_eq!(settings::get().favorites, [c.clone(), a.clone(), both.clone()]);
            // Onto one that is there.
            save(Some(&both), &a, "", "");
            assert_eq!(settings::get().favorites, [c.clone(), a.clone()]);
            save(None, &a, "Named", "");
            assert_eq!(settings::peek(|s| s.favorite_names[&a].clone()), "Named");
            remove(&a);
            assert_eq!(settings::get().favorites, [c]);
            assert!(settings::peek(|s| s.favorite_names.is_empty()));
        });
    }

    #[test]
    fn folders_of_the_system_can_go() {
        crate::sites::tests::alone("", |dir| {
            let home = Location::Local(dir.into()).encode();
            assert!(is_favorite(&home) && places()[0].id() == home);
            remove(&home);
            settings::forget();
            assert!(!is_favorite(&home) && settings::get().favorites.is_empty());
            save(None, &home, "", "");
            assert!(places()[0].id() == home && settings::peek(|s| s.favorites.is_empty() && s.hidden_places.is_empty()));
            save(Some(&home), &home, "Mine", "");
            assert_eq!(places().iter().filter(|p| p.id() == home).map(|p| p.name.clone()).collect::<Vec<_>>(), ["Mine"]);
            remove(&home);
            assert!(!is_favorite(&home));
            save(None, &home, "Again", "");
            assert_eq!(places().iter().filter(|p| p.id() == home).map(|p| p.name.clone()).collect::<Vec<_>>(), ["Again"]);
        });
    }
}
