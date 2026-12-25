//! ShellShip for Windows and macOS. `ui/` draws the window and `shellship-ui` is the application; this crate is between
//! the two: [`screen`] hands over what is drawn, [`wire`] what the user does, and [`system`] is what each system does in
//! its own way.

pub mod icons;
pub mod menus;
pub mod models;
pub mod screen;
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
