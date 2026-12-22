//! Files on the clipboard, in the forms that ShellShip and the file managers of
//! the desktops understand, and a path or URL to open.

use std::collections::HashSet;

use crate::fileops::{self, Start};
use crate::jobs::Item;
use crate::vfs::Location;

/// ShellShip's own form: "cut" or "copy", and the payload of a drag.
pub const OWN: &str = "application/x-shellship-items";
const URIS: &str = "text/uri-list";
const GNOME: &str = "x-special/gnome-copied-files";
const KDE_CUT: &str = "application/x-kde-cutselection";
const TEXT: &str = "text/plain;charset=utf-8";

/// The forms that [`paste`] reads, the best first.
pub const FORMS: [&str; 5] = [OWN, GNOME, URIS, KDE_CUT, "text/plain"];

/// What to put on the clipboard: type and content.
pub fn offer(items: &[Item], cut: bool) -> Vec<(&'static str, String)> {
    let word = if cut { "cut" } else { "copy" };
    let uris: Vec<String> = items.iter().map(|i| i.src.uri()).collect();
    vec![
        (OWN, format!("{word}\n{}", fileops::encode_drag(items))),
        (URIS, uris.iter().map(|u| format!("{u}\r\n")).collect()),
        (GNOME, format!("{word}\n{}", uris.join("\n"))),
        (KDE_CUT, if cut { "1" } else { "0" }.into()),
        (TEXT, items.iter().map(|i| i.src.path_string()).collect::<Vec<_>>().join("\n")),
    ]
}

pub enum Pasted {
    /// Copy these, or move them.
    Items(Vec<Item>, bool),
    /// Go there. The last part can be a file.
    Place(Location),
    Nothing,
}

/// `content`: what the clipboard has in one of the [`FORMS`]. `here`: a path
/// alone is one on this computer or server.
pub fn paste(content: impl Fn(&str) -> Option<String>, here: &Location) -> Pasted {
    if let Some((word, payload)) = content(OWN).as_deref().and_then(|t| t.split_once('\n'))
        && let Some(items) = fileops::decode_drag(payload)
    {
        return Pasted::Items(items, word == "cut");
    }
    let files = |lines: &mut dyn Iterator<Item = &str>| {
        let paths = lines.filter(|l| l.starts_with("file://")).filter_map(|l| match Location::from_uri(l.trim()) {
            Some(Location::Local(p)) => Some(p),
            _ => None,
        });
        fileops::items_from_files(&paths.collect::<Vec<_>>())
    };
    if let Some((word, uris)) = content(GNOME).as_deref().and_then(|t| t.split_once('\n')) {
        let items = files(&mut uris.lines());
        if !items.is_empty() {
            return Pasted::Items(items, word == "cut");
        }
    }
    if let Some(uris) = content(URIS) {
        let items = files(&mut uris.lines());
        if !items.is_empty() {
            return Pasted::Items(items, content(KDE_CUT).is_some_and(|c| c.starts_with('1')));
        }
    }
    let text = content("text/plain").unwrap_or_default();
    match text.trim() {
        t if t.is_empty() || t.contains('\n') => Pasted::Nothing,
        "~" => Pasted::Place(Location::home()),
        t if t.starts_with("~/") && here.server().is_none() => Pasted::Place(Location::Local(crate::places::expand_home(t))),
        t if t.starts_with('/') => Pasted::Place(here.at(t)),
        t => Location::from_uri(t).map_or(Pasted::Nothing, Pasted::Place),
    }
}

/// Copy or move pasted items into the folder `dest`. In their own folder a copy gets a new name.
pub fn insert(items: Vec<Item>, cut: bool, dest: &Location, taken: HashSet<String>) -> Start {
    match items.iter().all(|i| i.src.parent().as_ref() == Some(dest)) {
        true if cut => Start::Nothing,
        true => fileops::duplicate(items, dest, taken),
        false => fileops::transfer(items, dest, taken, cut, None),
    }
}

/// Where a pasted place leads: a folder is opened, and a file selected in its folder.
pub async fn resolve(place: Location) -> Result<(Location, Option<String>), String> {
    let is_dir = match &place {
        Location::Local(p) => std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?.is_dir(),
        Location::Remote { path, .. } if path.is_empty() => true,
        Location::Remote { server, path } => {
            let (conn, path) = (crate::conn::get(server).await?, path.clone());
            crate::rt::run(async move { conn.session.stat(&path).await }).await.map_err(|e| format!("{e:#}"))?.is_dir()
        }
    };
    Ok(match place.parent() {
        Some(dir) if !is_dir => (dir, Some(place.name())),
        _ => (place, None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::Server;

    #[test]
    fn there_and_back() {
        let here = Location::Local("/".into());
        let server = Server::parse("deploy@web:2222").unwrap();
        let item = Item { src: Location::Remote { server: server.clone(), path: "/srv/a b#.txt".into() }, is_dir: false, size: 3, target_name: "a b#.txt".into() };
        let all = offer(&[item], true);
        let get = |forms: &[&str]| {
            let (all, forms) = (all.clone(), forms.iter().map(|f| f.to_string()).collect::<Vec<_>>());
            move |t: &str| all.iter().find(|(f, _)| f.starts_with(t) && forms.iter().any(|x| x == t)).map(|(_, c)| c.clone())
        };
        let Pasted::Items(items, true) = paste(get(&[OWN]), &here) else { panic!() };
        assert_eq!((items[0].src.server(), items[0].target_name.as_str()), (Some(&server), "a b#.txt"));
        assert_eq!(get(&[URIS])(URIS).unwrap(), "sftp://deploy@web:2222/srv/a%20b%23.txt\r\n");
        // Another program's text: a path on the server that the pane shows.
        let there = Location::Remote { server, path: "/".into() };
        let Pasted::Place(p) = paste(get(&["text/plain"]), &there) else { panic!() };
        assert_eq!(p.path_string(), "/srv/a b#.txt");
        assert!(matches!(paste(|_| Some("hello there".into()), &here), Pasted::Nothing));
    }

    #[test]
    fn from_file_managers() {
        let dir = std::env::temp_dir().join(format!("shellship-clipboard-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("x y")).unwrap();
        let uri = Location::Local(dir.join("x y")).uri();
        assert!(uri.starts_with("file:///") && uri.ends_with("/x%20y"));
        let here = Location::Local("/".into());
        let of = |form: &'static str, text: String, cut: &'static str| move |t: &str| if t == form { Some(text.clone()) } else if t == KDE_CUT { Some(cut.into()) } else { None };
        assert!(matches!(paste(of(GNOME, format!("cut\n{uri}"), "0"), &here), Pasted::Items(i, true) if i.len() == 1 && i[0].is_dir));
        assert!(matches!(paste(of(URIS, format!("{uri}\r\n"), "0"), &here), Pasted::Items(i, false) if i[0].target_name == "x y"));
        assert!(matches!(paste(of(URIS, format!("{uri}\r\n"), "1"), &here), Pasted::Items(_, true)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
