//! ShellShip's application model, with no GUI toolkit: what the GTK front end
//! (shellship-app) and a Qt front end share. Locations and listings, settings,
//! shared SSH connections, the transfer queue, compare and sync, themes,
//! places, askpass, keys, formatting.
//!
//! A front end installs two things at startup: an [`exec::Executor`] (its main
//! loop) and a [`platform::Platform`] (desktop services such as the trash).
//! Model state lives on that UI thread; network and disk work runs on [`rt`].

pub mod afterwards;
pub mod archives;
pub mod askpass;
pub mod browser;
pub mod checksums;
pub mod clipboard;
pub mod cmdline;
pub mod commands;
pub mod conn;
pub mod copying;
pub mod copyto;
pub mod edit;
pub mod encoding;
pub mod engine;
pub mod exec;
pub mod favorite;
pub mod filekind;
pub mod fileops;
pub mod finder;
pub mod fmt;
pub mod frontend;
pub mod history;
pub mod jobs;
pub mod keeping;
pub mod keyfile;
pub mod keys;
pub mod keystore;
pub mod links;
pub mod log;
pub mod marks;
mod metadata;
pub mod names;
pub mod places;
pub mod platform;
pub mod preview;
pub mod programs;
pub mod properties;
pub mod protocol;
pub mod proxy;
pub mod offer;
mod queuefile;
pub mod quickopen;
pub mod renames;
pub mod rt;
pub mod saved;
pub mod secrets;
pub mod serverinfo;
pub mod settings;
pub mod siteimport;
pub mod sites;
pub mod sizes;
pub mod sshconfig;
pub mod sync;
pub mod tags;
pub mod terminal;
mod terminal_relay;
pub mod ui;
pub mod util;
pub mod vfs;
pub mod views;

pub use ui::{about, actions, arrange, icons, layout, options, shortcut, signs, tablook, theme, tool, toolbar};
