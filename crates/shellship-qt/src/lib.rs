//! The Rust half of ShellShip's Qt front end: shellship-model behind a small C
//! interface, declared in `cpp/bridge.h`, for the Qt Widgets application in
//! `cpp/`. Plain C types and owned strings (freed with `shellship_free`), no
//! binding generator.
//!
//! Model tasks and timers run on Qt's event loop: Rust asks the host to call
//! `shellship_poll` (from any thread) when a task can make progress, and to call
//! `shellship_timer_fired` when a timer is due. Everything else is called on the
//! UI thread.

#![allow(clippy::missing_safety_doc)]

mod actions;
mod commands;
mod exec;
mod keys_sync;
mod layout;
mod log;
mod more;
mod ops;
mod options;
mod sums;
mod tabs;
mod toolbar;
mod tools;
mod views;
mod watch;
mod ffi;

pub use commands::*;
pub use ffi::*;
pub use keys_sync::*;
pub use layout::*;
pub use log::*;
pub use more::*;
pub use ops::*;
pub use sums::*;
pub use toolbar::*;
pub use tools::*;
pub use views::*;
