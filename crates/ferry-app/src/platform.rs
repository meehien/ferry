//! What ferry_model needs from the GTK side: GLib's main loop as its executor,
//! and GIO for desktop services (the trash).

use std::path::Path;
use std::time::Duration;

use ferry_model::exec::{Executor, LocalFuture};
use gtk::gio::prelude::*;
use gtk::{gio, glib};

struct GlibLoop;

impl Executor for GlibLoop {
    fn spawn_local(&self, f: LocalFuture) {
        glib::spawn_future_local(f);
    }
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
        glib::timeout_add_local_once(d, f);
    }
    fn every(&self, d: Duration, mut f: Box<dyn FnMut() -> bool>) {
        glib::timeout_add_local(d, move || if f() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break });
    }
}

struct Gio;

impl ferry_model::platform::Platform for Gio {
    fn trash(&self, path: &Path) -> Result<(), String> {
        gio::File::for_path(path).trash(None::<&gio::Cancellable>).map_err(|e| e.message().to_string())
    }
}

/// Before anything else runs (on the main thread).
pub fn install() {
    ferry_model::exec::install(GlibLoop);
    ferry_model::platform::install(Gio);
}
