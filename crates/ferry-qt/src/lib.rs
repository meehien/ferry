//! The Rust half of Ferry's Qt front end: ferry-model behind a small C
//! interface, declared in `cpp/bridge.h`, for the Qt Widgets application in
//! `cpp/`. Plain C types and owned strings (freed with `ferry_free`), no
//! binding generator.
//!
//! Model tasks and timers run on Qt's event loop: Rust asks the host to call
//! `ferry_poll` (from any thread) when a task can make progress, and to call
//! `ferry_timer_fired` when a timer is due. Everything else is called on the
//! UI thread.

#![allow(clippy::missing_safety_doc)]

mod exec;
mod keys_sync;
mod more;
mod ops;
mod toolbar;
mod watch;
mod ffi;

pub use ffi::*;
pub use keys_sync::*;
pub use more::*;
pub use ops::*;
pub use toolbar::*;
