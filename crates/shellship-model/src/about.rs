//! What the window About ShellShip says, the same in all front ends.

pub const NAME: &str = "ShellShip";
pub const WHAT: &str = "Dual-pane SFTP and SCP file manager";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const AUTHOR: &str = "Mihai Ordean";
pub const COPYRIGHT: &str = "Copyright © 2026 Mihai Ordean";
pub const LICENSE: &str = "GNU General Public License, version 3 or later";
pub const HOME: &str = "https://github.com/meehien/shellship";

/// The address as it is read.
#[must_use]
pub fn home() -> &'static str {
    HOME.trim_start_matches("https://")
}
