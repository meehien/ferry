//! What each system does in its own way.

#[cfg(windows)]
#[path = "windows.rs"]
mod own;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod own;
#[cfg(not(any(windows, target_os = "macos")))]
#[path = "other.rs"]
mod own;

#[cfg(target_os = "macos")]
mod mac_window;

pub use own::*;

/// "user@computer", as ssh-keygen writes it into a new key.
#[must_use]
pub fn who() -> String {
    let of = |names: [&str; 2]| names.iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()));
    let user = of(["USER", "USERNAME"]).unwrap_or_else(|| "shellship".into());
    let computer = of(["COMPUTERNAME", "HOSTNAME"]).or_else(|| {
        let out = shellship_model::util::tool("hostname").stdin(std::process::Stdio::null()).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|h| !h.is_empty())
    });
    computer.map_or_else(|| user.clone(), |c| format!("{user}@{}", c.to_lowercase()))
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
