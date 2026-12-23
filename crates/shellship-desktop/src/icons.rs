//! The pictures: lines on a grid of 16 x 16 that take the colour of the text
//! beside them, and those of files, which have colours of their own.

use std::cell::RefCell;
use std::collections::HashMap;

use slint::{Color, Image};

const LINES: &[(&str, &str)] = &[
    ("add", "M8 3v10M3 8h10"),
    ("minus", "M3 8h10"),
    ("close", "M4 4l8 8M12 4l-8 8"),
    ("check", "M3 8.5l3.3 3.3L13 4.5"),
    ("dot", "M8 6.6a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8z"),
    ("up", "M4 10l4-4 4 4"),
    ("down", "M4 6l4 4 4-4"),
    ("right", "M6 4l4 4-4 4"),
    ("back", "M7.5 3L2.5 8l5 5M2.8 8H14"),
    ("forward", "M8.5 3l5 5-5 5M13.2 8H2"),
    ("folder-up", "M8 13.5V3M3.5 7.3L8 2.8l4.5 4.5"),
    ("menu", "M2.5 4.5h11M2.5 8h11M2.5 11.5h11"),
    ("more", "M3.5 7.5h1v1h-1zM7.5 7.5h1v1h-1zM11.5 7.5h1v1h-1z"),
    ("info", "M8 1.8a6.2 6.2 0 1 0 0 12.4A6.2 6.2 0 0 0 8 1.8zM8 7.3v4M8 4.6v1"),
    ("warning", "M8 2.2L14.5 13.6H1.5zM8 6.5v3.4M8 11.2v1"),
    ("question", "M8 1.8a6.2 6.2 0 1 0 0 12.4A6.2 6.2 0 0 0 8 1.8zM6.1 6.3A1.9 1.9 0 0 1 8 4.6c1.1 0 1.9.7 1.9 1.7C9.9 7.6 8 7.7 8 9.2M8 10.8v1"),
    ("error", "M8 1.8a6.2 6.2 0 1 0 0 12.4A6.2 6.2 0 0 0 8 1.8zM5.7 5.7l4.6 4.6M10.3 5.7l-4.6 4.6"),
    ("reset", "M3 3v3.5h3.5M3.2 6.3A5.3 5.3 0 1 1 2.8 9.3"),
    ("reload", "M13 3v3.5H9.5M12.8 6.3A5.3 5.3 0 1 0 13.2 9.3"),
    ("edit", "M3 13l.7-3L11 2.7l2.3 2.3L6 12.3zM9.6 4.1l2.3 2.3"),
    ("pin", "M5 2.5h6M6 2.5v4.5L4 9.5h8L10 7V2.5M8 9.5v4.5"),
    ("search", "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM10.3 10.3L14 14"),
    ("filter", "M2.5 3h11L9.3 8.2V13l-2.6-1.6V8.2z"),
    ("sidebar", "M2.5 3h11v10h-11zM6.3 3v10"),
    ("bottom", "M2.5 3h11v10h-11zM2.5 9.7h11"),
    ("view-list", "M2.5 4h1M6 4h7.5M2.5 8h1M6 8h7.5M2.5 12h1M6 12h7.5"),
    ("view-icons", "M2.5 2.5h4v4h-4zM9.5 2.5h4v4h-4zM2.5 9.5h4v4h-4zM9.5 9.5h4v4h-4z"),
    ("view-columns", "M2.5 3h11v10h-11zM6.2 3v10M9.8 3v10"),
    ("star", "M8 2l1.8 3.8 4.2.6-3 2.9.7 4.2L8 11.5l-3.7 2 .7-4.2-3-2.9 4.2-.6z"),
    ("connect", "M5.5 2.5v3M10.5 2.5v3M3.8 5.5h8.4v2.3a4.2 4.2 0 0 1-8.4 0zM8 12v2.5"),
    ("terminal", "M2 3h12v10H2zM4.5 6l2.2 2-2.2 2M8.3 10.3h3"),
    ("code", "M5 4.5L1.8 8 5 11.5M11 4.5L14.2 8 11 11.5M9.2 3L6.8 13"),
    ("sync", "M2.5 6.2h10.3M10 3.2l3 3-3 3M13.5 10.8H3.2M6 13.8l-3-3 3-3"),
    ("copy", "M5.5 5.5h8v8h-8zM3.5 10.5h-1v-8h8v1"),
    ("move", "M2 8h11.5M9.7 4L13.7 8l-4 4"),
    ("cut", "M4.2 10a1.9 1.9 0 1 0 0 3.8 1.9 1.9 0 0 0 0-3.8zM11.8 10a1.9 1.9 0 1 0 0 3.8 1.9 1.9 0 0 0 0-3.8zM5.2 10.4L11 2.2M10.8 10.4L5 2.2"),
    ("new-folder", "M2 4h4l1.4 1.6H14V13H2zM8 7.7v3.4M6.3 9.4h3.4"),
    ("folder-line", "M2 4h4l1.4 1.6H14V13H2z"),
    ("trash", "M2.5 4.3h11M6 4V2.5h4V4M4 4.5l.6 9h6.8l.6-9M6.6 6.8v4.4M9.4 6.8v4.4"),
    ("eye", "M1.5 8S4 3.8 8 3.8 14.5 8 14.5 8 12 12.2 8 12.2 1.5 8 1.5 8zM8 6a2 2 0 1 0 0 4 2 2 0 0 0 0-4z"),
    ("link", "M6.7 9.3a2.6 2.6 0 0 0 3.7 0l2.3-2.3A2.6 2.6 0 0 0 9 3.3L8 4.3M9.3 6.7a2.6 2.6 0 0 0-3.7 0L3.3 9A2.6 2.6 0 0 0 7 12.7l1-1"),
    ("differences", "M2.5 2.5h4.5v11H2.5zM9 2.5h4.5v11H9zM4 6h1.5M10.5 6H12M10.5 9H12"),
    ("swap", "M10.5 2.5l3 3-3 3M13.2 5.5H2.5M5.5 7.5l-3 3 3 3M2.8 10.5h10.7"),
    ("transfers", "M5 13V3.2M2 6l3-3 3 3M11 3v9.8M8 10l3 3 3-3"),
    ("key", "M5.3 7a3.2 3.2 0 1 0 0 .1zM8.4 8h5.8v2.6M11.6 8v2"),
    ("settings", "M8 5.7a2.3 2.3 0 1 0 0 4.6 2.3 2.3 0 0 0 0-4.6zM8 1.6v2M8 12.4v2M1.6 8h2M12.4 8h2M3.5 3.5l1.4 1.4M11.1 11.1l1.4 1.4M12.5 3.5l-1.4 1.4M4.9 11.1l-1.4 1.4"),
    ("palette", "M8 1.8a6.2 6.2 0 1 0 0 12.4c1.2 0 1.5-.8 1.1-1.6-.5-1 .1-1.9 1.2-1.9h1.6a2.3 2.3 0 0 0 2.3-2.4C14.2 4.4 11.4 1.8 8 1.8zM4.8 7h.6M7 4.6h.6M10.3 5.4h.6"),
    ("toolbar", "M2.5 3h11v10h-11zM2.5 6.5h11M4.5 4.8h1M7 4.8h1"),
    ("keyboard", "M1.5 4h13v8h-13zM4 6.5h.8M6.6 6.5h.8M9.2 6.5h.8M11.8 6.5h.5M4.5 9.5h7"),
    ("network", "M8 2.2h0M5.8 2h4.4v3.6H5.8zM8 5.6v2.6M3.5 10.4V8.2h9v2.2M1.6 10.4h3.8V14H1.6zM10.6 10.4h3.8V14h-3.8z"),
    ("play", "M4.5 2.8L12.8 8l-8.3 5.2z"),
    ("pause", "M5.2 3v10M10.8 3v10"),
    ("stop", "M4 4h8v8H4z"),
    ("next", "M3 3.2L9.5 8 3 12.8zM12.5 3v10"),
    ("list", "M2.5 3.5h11M2.5 6.5h11M2.5 9.5h11M2.5 12.5h7"),
    ("home", "M2 8l6-5.5L14 8M3.8 6.8V13.5h3v-3.7h2.4v3.7h3V6.8"),
    ("desktop", "M1.8 2.8h12.4v8H1.8zM8 10.8v2.6M5 13.5h6"),
    ("documents", "M3.5 1.8h6l3 3v9.4h-9zM9.5 1.8v3h3M5.7 8h4.6M5.7 10.8h4.6"),
    ("download", "M8 2v8M4.6 7L8 10.4 11.4 7M2.5 13.5h11"),
    ("upload", "M8 10.5v-8M4.6 5.9L8 2.5l3.4 3.4M2.5 13.5h11"),
    ("computer", "M2.8 3h10.4v7H2.8zM1.2 12.7h13.6"),
    ("server", "M2.2 2.8h11.6v4.4H2.2zM2.2 8.8h11.6v4.4H2.2zM4.4 5h.8M4.4 11h.8"),
    ("drive", "M3.6 3h8.8l1.8 6.2V13H1.8V9.2zM1.8 9.2h12.4M11 11.1h.8"),
    ("tag", "M2 2.5h5.6L14 8.9 8.9 14 2 7.6zM5 5.4h.4"),
    ("archive", "M2 3h12v3H2zM3 6v7.5h10V6M6.5 8.5h3"),
    ("properties", "M3 4.5h6M12 4.5h1M10.5 3v3M3 11.5h1M7 11.5h6M5.5 10v3"),
    ("save", "M2.5 2.5h9l2 2v9h-11zM5 2.5v3.6h5V2.5M4.8 13.5V9h6.4v4.5"),
    ("person", "M8 2.2a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4zM2.8 14c.3-3 2.4-4.6 5.2-4.6s4.9 1.6 5.2 4.6"),
    ("folder-remote", "M2 3.5h4l1.4 1.6H14v5H2zM8 10.1v2.4M4 13.5h8"),
    ("space", "M2.5 6v4h11V6"),
    ("separator", "M8 2.5v11"),
    ("flex-space", "M2.5 8h11M5 5.5L2.5 8 5 10.5M11 5.5L13.5 8 11 10.5"),
    ("lock", "M3.5 7h9v6.5h-9zM5.3 7V5a2.7 2.7 0 0 1 5.4 0v2"),
];

macro_rules! files {
    ($($name:literal),*) => { &[$(($name, include_bytes!(concat!("../icons/", $name, ".svg")))),*] };
}
const FILES: &[(&str, &[u8])] = files!(
    "shellship-archive", "shellship-audio", "shellship-code", "shellship-config", "shellship-database", "shellship-diskimage", "shellship-executable", "shellship-file", "shellship-font", "shellship-image", "shellship-log", "shellship-pdf",
    "shellship-script", "shellship-spreadsheet", "shellship-text", "shellship-video", "shellship"
);

thread_local! {
    static MADE: RefCell<HashMap<(String, u32), Image>> = RefCell::default();
}

/// It follows the colour of the text.
#[must_use]
pub fn plain(name: &str) -> bool {
    LINES.iter().any(|(n, _)| *n == name)
}

/// `folder` is the colour of folders.
#[must_use]
pub fn get(name: &str, folder: Color) -> Image {
    let argb = if name == "folder" { folder.as_argb_encoded() } else { 0 };
    MADE.with(|m| m.borrow_mut().entry((name.to_string(), argb)).or_insert_with(|| make(name, folder)).clone())
}

fn make(name: &str, folder: Color) -> Image {
    let svg = if name == "folder" {
        let c = |v: u8| f32::from(v) / 255.0;
        shellship_model::theme::folder_svg(shellship_model::theme::Rgb(c(folder.red()), c(folder.green()), c(folder.blue()))).into_bytes()
    } else if let Some((_, d)) = LINES.iter().find(|(n, _)| *n == name) {
        format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="{d}" fill="none" stroke="#fff" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"##).into_bytes()
    } else {
        match FILES.iter().find(|(n, _)| *n == name) {
            Some((_, svg)) => svg.to_vec(),
            None => return Image::default(),
        }
    };
    Image::load_from_svg_data(&svg).unwrap_or_default()
}

/// The icon of a place, of a job or of a page of the settings, which the model names as the desktops do.
#[must_use]
pub fn of(desktop: &str) -> &'static str {
    match desktop {
        "user-home-symbolic" => "home",
        "user-desktop-symbolic" => "desktop",
        "folder-documents-symbolic" => "documents",
        "folder-download-symbolic" => "download",
        "folder-remote-symbolic" => "folder-remote",
        "network-server-symbolic" => "server",
        "computer-symbolic" => "computer",
        "preferences-system-symbolic" => "settings",
        "applications-graphics-symbolic" => "palette",
        "view-list-symbolic" => "view-columns",
        "shellship-toolbar-symbolic" => "toolbar",
        "input-keyboard-symbolic" => "keyboard",
        "network-wired-symbolic" => "network",
        "shellship-activities-symbolic" => "transfers",
        "document-edit-symbolic" => "edit",
        "system-run-symbolic" => "play",
        "folder-symbolic" => "folder-line",
        "user-trash-symbolic" => "trash",
        "document-properties-symbolic" => "properties",
        "package-x-generic-symbolic" => "archive",
        "shellship-upload-symbolic" => "upload",
        "shellship-download-symbolic" => "download",
        "edit-cut-symbolic" => "move",
        "edit-copy-symbolic" => "copy",
        _ => LINES.iter().map(|(n, _)| *n).chain(FILES.iter().map(|(n, _)| *n)).find(|n| *n == desktop).unwrap_or("folder-line"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_can_be_drawn() {
        for name in LINES.iter().map(|l| l.0).chain(FILES.iter().map(|f| f.0)).chain(["folder"]) {
            assert!(get(name, Color::from_rgb_u8(1, 2, 3)).size().width > 0, "{name}");
        }
        for p in shellship_model::options::PAGES {
            assert!(p.id == "files" || of(p.icons.0) != "folder-line", "{}", p.icons.0);
        }
    }

    /// Every name in the interface is a picture. The source files are where it was built.
    #[cfg(unix)]
    #[test]
    fn names_in_the_interface() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        for f in std::fs::read_dir(ui).unwrap() {
            let text = std::fs::read_to_string(f.unwrap().path()).unwrap();
            for part in text.split("icon: \"").skip(1).chain(text.split("name: \"").skip(1)) {
                let name = part.split('"').next().unwrap();
                assert!(name.is_empty() || get(name, Color::default()).size().width > 0, "{name}");
            }
        }
    }
}
