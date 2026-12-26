//! What a drawing part has to know of the model: the pictures that are lines, the colour of folders, and what became of
//! the settings that the system's own parts of a window follow.

use std::borrow::Cow;

use shellship_model::settings;
use shellship_model::theme::{self, Rgb};

pub use shellship_model::arrange::{new_tab, program_icon};
pub use shellship_model::icons::{LINES, WIDTH, path, svg};
pub use shellship_model::layout::{highest, unit};

/// The pictures of files, which have colours of their own. Each version has them as files.
pub const FILES: &[&str] = &[
    "shellship-archive", "shellship-audio", "shellship-code", "shellship-config", "shellship-database", "shellship-diskimage", "shellship-executable", "shellship-file", "shellship-font", "shellship-image", "shellship-log", "shellship-pdf",
    "shellship-script", "shellship-spreadsheet", "shellship-text", "shellship-video", "shellship",
];

/// A folder in this colour, as an SVG.
#[must_use]
pub fn folder(r: u8, g: u8, b: u8) -> String {
    let part = |v: u8| f32::from(v) / 255.0;
    theme::folder_svg(Rgb(part(r), part(g), part(b)))
}

/// The colours of the theme by the names that a style sheet uses.
#[must_use]
pub fn variables() -> Vec<(&'static str, String)> {
    settings::peek(theme::variables)
}

/// The theme is the one that the system has now.
#[must_use]
pub fn follows_system() -> bool {
    settings::peek(|s| s.theme == "system")
}

/// The picture of a folder in an icon theme of its own, and where that is, if the user has given folders another colour.
#[must_use]
pub fn folder_icon() -> Option<(String, std::path::PathBuf)> {
    theme::folder_icon_file(settings::peek(|s| theme::palette(s).1["folder"]))
}

/// The buttons of the toolbar have the pictures of the desktop.
#[must_use]
pub fn desktop_icons() -> bool {
    settings::peek(|s| s.toolbar.desktop_icons)
}

/// What the program says about itself.
pub mod about {
    pub use shellship_model::about::{AUTHOR, COPYRIGHT, HOME, NAME, VERSION, WHAT};
}

/// The bars of the window are its title bar.
#[must_use]
pub fn blend() -> bool {
    settings::peek(|s| s.toolbar.blend)
}

/// The size that the window had at the end of the last time, and whether it was as large as the screen.
#[must_use]
pub fn window() -> ((i32, i32), bool) {
    settings::peek(|s| (s.window_size, s.window_maximized))
}

/// All that Qt knows of the place of its window, for the next time.
#[must_use]
pub fn place() -> String {
    settings::peek(|s| s.qt_geometry.clone())
}
pub fn keep_place(place: String) {
    settings::update(settings::Change::Session, |s| s.qt_geometry = place);
}

/// What the system draws in the way that the settings say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Toolbar,
    /// The shortcuts, which stand in the menus too.
    Keys,
}

pub fn listen(f: impl Fn(Change) + 'static) {
    settings::listen(move |c| {
        match c {
            settings::Change::Toolbar => f(Change::Toolbar),
            settings::Change::Keys => f(Change::Keys),
            _ => {}
        }
        true
    });
}

/// The icon of a place, of a job or of a page of the settings, which the model names as the desktops do.
#[must_use]
pub(crate) fn of(desktop: &str) -> Cow<'static, str> {
    // GTK and Qt have the desktop's pictures.
    if !crate::desktop() {
        return desktop.to_string().into();
    }
    line(desktop).into()
}

fn line(desktop: &str) -> &'static str {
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
        "view-dual-symbolic" => "panes",
        "shellship-toolbar-symbolic" => "toolbar",
        "input-keyboard-symbolic" => "keyboard",
        "network-wired-symbolic" => "network",
        "shellship-activities-symbolic" => "transfers",
        "document-edit-symbolic" => "edit",
        "system-run-symbolic" => "play",
        "dialog-password-symbolic" => "lock",
        "folder-symbolic" => "folder-line",
        "user-trash-symbolic" => "trash",
        "document-properties-symbolic" => "properties",
        "package-x-generic-symbolic" => "archive",
        "shellship-upload-symbolic" => "upload",
        "shellship-download-symbolic" => "download",
        "edit-cut-symbolic" => "move",
        "edit-copy-symbolic" => "copy",
        _ => LINES.iter().map(|(n, _)| *n).chain(FILES.iter().copied()).find(|n| *n == desktop).unwrap_or("folder-line"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_has_a_picture() {
        for desktop in ["user-home", "folder", "folder-remote", "view-dual", "network-server", "dialog-password", "computer", "user-trash", "drive-harddisk"] {
            let name = line(&format!("{desktop}-symbolic"));
            assert!(path(name).is_some(), "{desktop}: {name}");
        }
        for p in shellship_model::options::PAGES {
            assert!(p.id == "files" || line(p.icons.0) != "folder-line", "{}", p.icons.0);
        }
    }
}
