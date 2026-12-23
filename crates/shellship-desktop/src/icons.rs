//! The pictures: lines that take the colour of the text beside them, and those
//! of files, which have colours of their own.

use std::cell::RefCell;
use std::collections::HashMap;

use slint::{Color, Image};

/// Those of the buttons of the window, as Windows draws them, on a grid of 16 x 16. The others are in the model.
const WINDOW: &[(&str, &str)] = &[
    ("dot", "M8 6.6a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8z"),
    ("window-minimize", "M3 8h10"),
    ("window-maximize", "M3.5 3.5h9v9h-9z"),
    ("window-restore", "M3.5 5.5h7v7h-7zM5.5 5.5v-2h7v7h-2"),
    ("window-close", "M3.5 3.5l9 9M12.5 3.5l-9 9"),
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
    shellship_model::icons::path(name).is_some() || WINDOW.iter().any(|(n, _)| *n == name)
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
    } else if let Some(svg) = shellship_model::icons::svg(name, "#fff") {
        svg.into_bytes()
    } else if let Some((_, d)) = WINDOW.iter().find(|(n, _)| *n == name) {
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
        _ => shellship_model::icons::LINES.iter().map(|(n, _)| *n).chain(FILES.iter().map(|(n, _)| *n)).find(|n| *n == desktop).unwrap_or("folder-line"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_can_be_drawn() {
        for name in shellship_model::icons::LINES.iter().chain(WINDOW).map(|l| l.0).chain(FILES.iter().map(|f| f.0)).chain(["folder"]) {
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
