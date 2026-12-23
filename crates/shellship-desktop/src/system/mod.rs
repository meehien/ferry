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

    /// What was saved when ShellShip was called ShellShip.
    fn old(account: &str) -> Option<Entry> {
        let account = if account.starts_with("key | ") { shellship_core::renamed::old_place(account) } else { account.into() };
        Entry::new(shellship_core::renamed::OLD_NAME, &account).ok()
    }

    pub fn secret(account: &str) -> Option<String> {
        let now = Entry::new(SERVICE, account).ok()?;
        now.get_password().ok().or_else(|| {
            let secret = old(account)?.get_password().ok()?;
            // macOS asks the user for each entry of another program: only once.
            let _ = now.set_password(&secret);
            Some(secret)
        })
    }

    pub fn keep_secret(account: &str, secret: &str) -> Result<(), String> {
        let e = Entry::new(SERVICE, account).map_err(|e| e.to_string())?;
        if secret.is_empty() {
            return [Some(e), old(account)].into_iter().flatten().try_for_each(|e| match e.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            });
        }
        e.set_password(secret).map_err(|e| e.to_string())
    }
}
