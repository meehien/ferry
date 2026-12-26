//! ShellShip for Qt: what `shellship_ui` shows, drawn with Qt Widgets by the C++ in `cpp/`. This half is the C interface
//! between them. `build.rs` makes the C++ header of it, so that both halves have one definition.

mod bridge;
mod exec;
mod lists;
mod menus;
mod screen;
mod start;
mod system;
mod user;

use std::sync::OnceLock;

static HOST: OnceLock<bridge::Host> = OnceLock::new();

/// What C++ does for us.
fn host() -> &'static bridge::Host {
    HOST.get().expect("start() was not called")
}
