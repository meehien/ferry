//! Desktop services the model needs but cannot do portably itself. The front
//! end provides them: GTK through GIO, Qt through Qt or KDE Frameworks.

use std::path::Path;
use std::sync::OnceLock;

pub trait Platform: Send + Sync {
    /// Move a local file or folder to the desktop's trash (freedesktop Trash
    /// specification, including trash folders on other mounts).
    fn trash(&self, path: &Path) -> Result<(), String>;
}

static PLATFORM: OnceLock<Box<dyn Platform>> = OnceLock::new();

/// Install the front end's services (once, at startup).
pub fn install(p: impl Platform + 'static) {
    let _ = PLATFORM.set(Box::new(p));
}

/// Called from tokio's blocking threads too, hence Send + Sync.
pub fn get() -> &'static dyn Platform {
    PLATFORM.get().expect("shellship_model::platform::install was not called").as_ref()
}
