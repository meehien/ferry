//! What the operating system or its desktop does, in the way of each version.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[cfg(windows)]
pub use shellship_core::os::drives;
pub use shellship_core::ssh::shell_quote;
/// The form of the clipboard that only ShellShip knows.
pub use shellship_model::clipboard::OWN;
pub use shellship_model::places::home;
pub use shellship_model::platform::App as Program;
pub use shellship_model::rt::blocking;
pub use shellship_model::secrets::{LocalFuture, Owner};
use shellship_model::vfs::Location;

/// Files or folders for the clipboard.
#[non_exhaustive]
pub struct Offer {
    /// The name of a form (a MIME type) and the content in it, for programs that know more than files or text.
    pub forms: Vec<(&'static str, String)>,
    /// Where all of them are on this computer.
    pub files: Vec<PathBuf>,
    pub text: String,
    /// They are moved when they are pasted.
    pub cut: bool,
}

/// What the clipboard has in a form, by the form's name.
pub type Forms = Box<dyn Fn(&str) -> Option<String>>;

pub trait System: Send + Sync {
    /// Of a text, and of one that says less, in pixels.
    fn text_sizes(&self) -> (f32, f32);
    /// The font for texts in columns.
    fn mono(&self) -> &'static str;

    /// The disks: where each is, and its name.
    fn devices(&self) -> Vec<(PathBuf, String)>;
    /// With the program that the system has for it.
    fn open(&self, path: &Path) -> Result<(), String>;
    fn trash(&self, path: &Path) -> Result<(), String>;
    /// The icon and the kind of a file, as the desktop has them. `local`: it is on this computer. None: ours.
    fn file_kind(&self, _name: &str, _local: Option<&Path>) -> Option<(String, String)> {
        None
    }
    /// The programs that can open files with these names, the best first, then all others. None: there are desktop
    /// entries, which are read here.
    fn programs(&self, names: &[String]) -> Option<Vec<Program>>;

    /// The name of the store for passwords in a sentence: "the keychain".
    fn store(&self) -> &'static str;
    fn secret(&self, owner: &Owner) -> Option<String>;
    /// An empty one is removed.
    fn keep_secret(&self, owner: &Owner, secret: &str) -> Result<(), String>;

    fn copy_text(&self, text: &str);
    /// False: another program has the clipboard.
    fn offer(&self, o: Offer) -> bool;
    /// Read the clipboard, now or when it has answered.
    fn read_clipboard(&self, then: Box<dyn FnOnce(Forms)>);
    fn clear_clipboard(&self);

    /// Give files to other programs: the button is held, and the pointer has left the window.
    fn drag(&self, files: Vec<PathBuf>) -> Result<(), String>;

    /// Let the user choose a file or a folder. `from`: the folder to begin in.
    fn choose(&self, title: &str, folder: bool, from: Option<&Path>) -> LocalFuture<Option<PathBuf>>;
    /// Let the user choose where a new file goes.
    fn save(&self, title: &str, name: &str) -> LocalFuture<Option<PathBuf>>;
}

static SYSTEM: OnceLock<&'static dyn System> = OnceLock::new();

pub(crate) fn install(s: &'static dyn System) {
    // The second window of a test has the same one.
    let _ = SYSTEM.set(s);
}

pub(crate) fn system() -> &'static dyn System {
    *SYSTEM.get().expect("shellship_ui::start was not called")
}

/// The unit tests have no system.
pub(crate) fn file_kind(name: &str, folder: Option<&Location>) -> Option<(String, String)> {
    let local = match folder {
        Some(Location::Local(dir)) => Some(dir.join(name)),
        _ => None,
    };
    SYSTEM.get()?.file_kind(name, local.as_deref())
}

/// The one text that names an owner, for a store that finds by a name.
#[must_use]
pub fn account(owner: &Owner) -> String {
    match owner {
        Owner::Host { host, prompt } => format!("{host} | {}", prompt.trim().trim_end_matches(':')),
        Owner::Key(path) => format!("key | {path}"),
    }
}

/// The address of a file on this computer, for the form "text/uri-list" of the clipboard.
#[must_use]
pub fn uri(file: &Path) -> String {
    Location::Local(file.to_path_buf()).uri()
}

/// "user@computer", as ssh-keygen writes it into a new key.
#[must_use]
pub(crate) fn who() -> String {
    let user = ["USER", "USERNAME"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()));
    format!("{}@{}", user.as_deref().unwrap_or("shellship"), shellship_core::os::computer_name().to_lowercase())
}
