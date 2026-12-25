//! ShellShip's front end for Windows and macOS. `ui/` draws the window, `shellship-model`
//! knows everything about files, servers and settings, and this crate is between
//! the two: [`app`] has the state of the window, [`wire`] takes what the user
//! does, and each window inside the window is a [`sheet::Sheet`].

pub mod act;
pub mod app;
pub mod bars;
pub mod files;
pub mod heard;
pub mod host;
pub mod icons;
pub mod list;
pub mod menus;
pub mod models;
pub mod pane;
pub mod sheet;
pub mod sheets;
#[cfg(feature = "shots")]
pub mod stage;
pub mod start;
pub mod system;
pub mod top;
pub mod wire;

/// What `ui/app.slint` gives.
#[allow(clippy::all, clippy::pedantic, missing_docs)]
pub mod ui {
    slint::include_modules!();
}
