//! Desktop services the model needs but cannot do portably itself. The front
//! end provides them: GTK through GIO, Qt through Qt or KDE Frameworks.

use std::path::Path;
use std::sync::OnceLock;

pub trait Platform: Send + Sync {
    /// Move a local file or folder to the desktop's trash (freedesktop Trash
    /// specification, including trash folders on other mounts).
    fn trash(&self, path: &Path) -> Result<(), String>;
    /// The programs that can open files with these names, the best first, then
    /// all others. None: there are desktop entries, which programs.rs reads.
    fn programs(&self, names: &[String]) -> Option<Vec<App>> {
        let _ = names;
        None
    }
}

/// A program for Open With.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    /// A command line of ours (cmdline.rs).
    pub line: String,
    /// It says that it can open the files.
    pub fits: bool,
}

static PLATFORM: OnceLock<Box<dyn Platform>> = OnceLock::new();

/// Install the front end's services (once, at startup).
pub fn install(p: impl Platform + 'static) {
    let _ = PLATFORM.set(Box::new(p));
}

/// The programs for these files, where the front end knows them.
pub(crate) fn programs(names: &[String]) -> Option<Vec<App>> {
    PLATFORM.get()?.programs(names)
}

/// Called from tokio's blocking threads too, hence Send + Sync.
pub fn get() -> &'static dyn Platform {
    PLATFORM.get().expect("shellship_model::platform::install was not called").as_ref()
}
