//! What each system does in its own way.

use std::path::{Path, PathBuf};

use shellship_ui::System;
use shellship_ui::system::{Forms, LocalFuture, Offer, Owner, Program, account};

#[cfg(windows)]
#[path = "windows.rs"]
mod own;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod own;
#[cfg(not(any(windows, target_os = "macos")))]
#[path = "other.rs"]
mod own;

mod clipboard;
#[cfg(target_os = "macos")]
mod mac_window;

pub use own::*;

/// What the application asks of the system.
pub struct Desktop;

impl System for Desktop {
    fn text_sizes(&self) -> (f32, f32) {
        own::text_sizes()
    }
    fn mono(&self) -> &'static str {
        MONO
    }

    fn devices(&self) -> Vec<(PathBuf, String)> {
        own::devices()
    }
    fn open(&self, path: &Path) -> Result<(), String> {
        own::open(path)
    }
    fn trash(&self, path: &Path) -> Result<(), String> {
        own::trash(path)
    }
    fn programs(&self, names: &[String]) -> Option<Vec<Program>> {
        Some(own::programs(names))
    }

    fn store(&self) -> &'static str {
        STORE
    }
    fn secret(&self, owner: &Owner) -> Option<String> {
        own::secret(&account(owner))
    }
    fn keep_secret(&self, owner: &Owner, secret: &str) -> Result<(), String> {
        own::keep_secret(&account(owner), secret)
    }

    fn copy_text(&self, text: &str) {
        clipboard::copy_text(text);
    }
    fn offer(&self, o: Offer) -> bool {
        clipboard::offer(o)
    }
    fn read_clipboard(&self, then: Box<dyn FnOnce(Forms)>) {
        then(clipboard::read());
    }
    fn clear_clipboard(&self) {
        clipboard::clear();
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn drag(&self, files: Vec<PathBuf>) -> Result<(), String> {
        use slint::ComponentHandle;
        own::drag(&crate::screen::window().ui.window().window_handle(), files)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    fn drag(&self, _files: Vec<PathBuf>) -> Result<(), String> {
        Ok(())
    }

    fn choose(&self, title: &str, folder: bool, from: Option<&Path>) -> LocalFuture<Option<PathBuf>> {
        let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
        if let Some(from) = from {
            dialog = dialog.set_directory(from);
        }
        Box::pin(async move { if folder { dialog.pick_folder().await } else { dialog.pick_file().await }.map(|f| f.path().to_path_buf()) })
    }
    fn save(&self, title: &str, name: &str) -> LocalFuture<Option<PathBuf>> {
        let dialog = rfd::AsyncFileDialog::new().set_title(title).set_file_name(name);
        Box::pin(async move { dialog.save_file().await.map(|f| f.path().to_path_buf()) })
    }
}

/// Windows and macOS keep passwords in the same way.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) mod store {
    use keyring_core::{Entry, Error};

    const SERVICE: &str = "ShellShip";

    pub fn secret(account: &str) -> Option<String> {
        Entry::new(SERVICE, account).ok()?.get_password().ok()
    }

    pub fn keep_secret(account: &str, secret: &str) -> Result<(), String> {
        let e = Entry::new(SERVICE, account).map_err(|e| e.to_string())?;
        if secret.is_empty() {
            return match e.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            };
        }
        e.set_password(secret).map_err(|e| e.to_string())
    }
}
