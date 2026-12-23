//! Folders that no other user of the computer can read or prepare.

use std::io::{Error, ErrorKind, Result};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where ShellShip's sockets are: `$XDG_RUNTIME_DIR/shellship`, or a folder of the
/// user's own in the temporary folder. [`make_dir`] makes it.
pub fn runtime_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d).join("shellship"),
        None => std::env::temp_dir().join(format!("shellship-{}", crate::native::config::uid())),
    }
}

/// Portable mode: the folder `shellship-data` beside the program, if there is one.
/// The settings, the key store and the queue are in it.
pub fn portable_dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| portable_beside(&std::env::current_exe().ok()?)).as_deref()
}

/// Not one that another user made: the settings name programs that ShellShip starts.
fn portable_beside(program: &Path) -> Option<PathBuf> {
    let dir = program.parent()?.join("shellship-data");
    let m = std::fs::symlink_metadata(&dir).ok()?;
    (m.is_dir() && m.uid() == crate::native::config::uid()).then_some(dir)
}

/// Make `dir`, only for the user. An error if it is there and is a link or
/// another user's, who could then read what is put in it.
pub fn make_dir(dir: &Path) -> Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let m = std::fs::symlink_metadata(dir)?;
    if !m.is_dir() || m.uid() != crate::native::config::uid() {
        return Err(Error::new(ErrorKind::PermissionDenied, format!("{} is not a folder of this user", dir.display())));
    }
    if m.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// A new folder in the temporary folder, only for the user.
pub fn new_temp_dir(name: &str) -> Result<PathBuf> {
    loop {
        let dir = std::env::temp_dir().join(format!("{name}-{:016x}", rand::random::<u64>()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            r => return r.map(|()| dir),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().mode() & 0o777
    }

    #[test]
    fn beside_the_program() {
        let base = new_temp_dir("shellship-private").unwrap();
        let program = base.join("shellship");
        assert_eq!(portable_beside(&program), None);
        std::os::unix::fs::symlink("/tmp", base.join("shellship-data")).unwrap();
        assert_eq!(portable_beside(&program), None);
        std::fs::remove_file(base.join("shellship-data")).unwrap();
        std::fs::create_dir(base.join("shellship-data")).unwrap();
        assert_eq!(portable_beside(&program), Some(base.join("shellship-data")));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn only_for_the_user() {
        let base = new_temp_dir("shellship-private").unwrap();
        assert_eq!(mode(&base), 0o700);
        let dir = base.join("a/b");
        make_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        // One that is too open is closed.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        make_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        // A link that somebody put there, and a file.
        std::os::unix::fs::symlink(&dir, base.join("link")).unwrap();
        assert!(make_dir(&base.join("link")).is_err());
        std::fs::write(base.join("file"), "").unwrap();
        assert!(make_dir(&base.join("file")).is_err());
        // Another user's (as root in a test container every folder is ours).
        if crate::native::config::uid() != 0 {
            assert!(make_dir(Path::new("/usr")).is_err());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
