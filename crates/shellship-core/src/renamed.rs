//! ShellShip was called ShellShip until December 2026. What ShellShip kept for the user is used further: settings, queue,
//! copies of edited files, key store and saved passwords.

use std::path::Path;

use crate::os;

const OLD: &str = "shellship";
const NEW: &str = "shellship";
/// ShellShip's name in the lists of saved passwords.
pub const OLD_NAME: &str = "ShellShip";

/// Give ShellShip's folders their new names. It has to come before anything reads a setting.
pub fn take_over() {
    for folder in [os::config_dir(), os::state_dir(), os::cache_dir()] {
        rename(&folder.join(OLD), &folder.join(NEW));
    }
    // Portable mode: beside the program.
    if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        rename(&dir.join("shellship-data"), &dir.join("shellship-data"));
    }
}

/// Unless there is one with the new name, or the old one is not the user's.
fn rename(old: &Path, new: &Path) {
    let there = std::fs::symlink_metadata(old).is_ok_and(|m| m.is_dir() && os::is_mine(old, &m));
    if there && std::fs::symlink_metadata(new).is_err() && let Err(e) = std::fs::rename(old, new) {
        eprintln!("shellship: {} can't get its new name: {e}", old.display());
    }
}

/// ShellShip had its key store in `~/.ssh`, together with a part of ssh's configuration. Take the keys to `keys`, unless there
/// are some.
pub fn take_keys(ssh: &Path, keys: &Path) {
    let old = ssh.join(OLD);
    let there = std::fs::symlink_metadata(&old).is_ok_and(|m| m.is_dir() && os::is_mine(&old, &m));
    if !there || std::fs::symlink_metadata(keys).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(old.join("config"));
    // Empty: there was no store.
    if std::fs::remove_dir(&old).is_ok() {
        return;
    }
    let moved = keys.parent().map_or(Ok(()), os::make_private_dirs).and_then(|()| std::fs::rename(&old, keys).or_else(|_| {
        // On another drive.
        let new = keys.with_extension("new");
        let _ = std::fs::remove_dir_all(&new);
        crate::private::copy_all(&old, &new)?;
        std::fs::rename(&new, keys)?;
        std::fs::remove_dir_all(&old)
    }));
    if let Err(e) = moved {
        eprintln!("shellship: the keys in {} can't be moved to {}: {e}", old.display(), keys.display());
    }
}

/// A key file or a folder of keys as ShellShip's settings have it, with its place now. `keys`: the usual folder of the key store.
pub fn new_place(path: &str, keys: &str) -> String {
    let ends = |rest: &str| rest.is_empty() || rest.starts_with(['/', '\\']);
    // Beside the program: where that is does not matter, a relative path starts there.
    if let Some(i) = path.find("shellship-data").filter(|i| *i == 0 || path[..*i].ends_with(['/', '\\'])) {
        let rest = &path[i + "shellship-data".len()..];
        if ends(rest) {
            return format!("shellship-data{rest}");
        }
    }
    for folder in [".ssh/shellship", ".ssh\\shellship"] {
        if let Some(rest) = path.split_once(folder).map(|p| p.1).filter(|r| ends(r)) {
            return format!("{keys}{rest}");
        }
    }
    path.into()
}

/// The path that a key beside the program had for ShellShip: its passphrase is saved with it. Others are where they were.
pub fn old_place(path: &str) -> String {
    path.replace(NEW, OLD).replace("ShellShip", OLD_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders() {
        let base = crate::private::new_temp_dir("shellship-renamed").unwrap();
        let (old, new) = (base.join(OLD), base.join(NEW));
        rename(&old, &new);
        assert!(!new.exists(), "nothing to take over");
        std::fs::create_dir_all(old.join("queue")).unwrap();
        std::fs::write(old.join("queue/1"), "q").unwrap();
        rename(&old, &new);
        assert!(!old.exists() && std::fs::read(new.join("queue/1")).unwrap() == b"q");
        // ShellShip was started again: what ShellShip has stays.
        std::fs::create_dir(&old).unwrap();
        rename(&old, &new);
        assert!(old.exists() && new.join("queue/1").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn keys() {
        let base = crate::private::new_temp_dir("shellship-renamed").unwrap();
        let (old, new) = (base.join(OLD), base.join("data/shellship/keys"));
        take_keys(&base, &new);
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("config"), "").unwrap();
        take_keys(&base, &new);
        assert!(!old.exists() && !new.exists(), "only the configuration was there");
        for n in ["config", "k", "k.pub"] {
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join(n), n).unwrap();
        }
        take_keys(&base, &new);
        assert!(!old.exists() && !new.join("config").exists() && std::fs::read(new.join("k")).unwrap() == b"k");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("k"), "other").unwrap();
        take_keys(&base, &new);
        assert!(old.join("k").exists() && std::fs::read(new.join("k")).unwrap() == b"k");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn places() {
        for (old, new) in [
            ("~/.ssh/shellship/work", "KEYS/work"), ("/home/u/.ssh/shellship", "KEYS"), (r"C:\Users\u\.ssh\shellship\k", r"KEYS\k"),
            ("shellship-data/keys/k", "shellship-data/keys/k"), (r"D:\Tools\ShellShip\shellship-data\keys\k", r"shellship-data\keys\k"), ("~/shellship/k", "~/shellship/k"),
            ("~/.ssh/shellshipman", "~/.ssh/shellshipman"), ("~/my-shellship-data/k", "~/my-shellship-data/k"), ("~/.ssh/id_ed25519", "~/.ssh/id_ed25519"), ("", ""),
        ] {
            assert_eq!(new_place(old, "KEYS"), new);
        }
        assert_eq!(old_place(r"D:\Tools\ShellShip\keys\k"), r"D:\Tools\ShellShip\keys\k");
        assert_eq!(old_place("/home/u/.ssh/id_ed25519"), "/home/u/.ssh/id_ed25519");
    }
}
