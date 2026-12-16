//! ShellShip's application model, with no GUI toolkit: what the GTK front end
//! (shellship-app) and a Qt front end share. Locations and listings, settings,
//! shared SSH connections, the transfer queue, compare and sync, themes,
//! places, askpass, keys, formatting.
//!
//! A front end installs two things at startup: an [`exec::Executor`] (its main
//! loop) and a [`platform::Platform`] (desktop services such as the trash).
//! Model state lives on that UI thread; network and disk work runs on [`rt`].

pub mod askpass;
pub mod conn;
pub mod encoding;
pub mod exec;
pub mod fmt;
pub mod jobs;
pub mod keyfile;
pub mod keys;
pub mod places;
pub mod platform;
pub mod rt;
pub mod secrets;
pub mod settings;
pub mod sshconfig;
pub mod sync;
pub mod tags;
pub mod terminal;
pub mod theme;
pub mod util;
pub mod vfs;
