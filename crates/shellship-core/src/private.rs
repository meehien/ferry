//! Folders that no other user of the computer can read or prepare.

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::os;

/// The longest folder for sockets. The path of a socket has at most 103 bytes on
/// macOS (107 on Linux), and ssh needs 63 of them: `/cm-`, a hash of 40, the
/// number of the connection, and 17 for a name that it uses at first.
const SOCKET_DIR: usize = 103 - 63;

/// Where ShellShip's sockets are: `$XDG_RUNTIME_DIR/shellship`, or a folder of the
/// user's own in the temporary folder. [`make_dir`] makes it.
pub fn runtime_dir() -> PathBuf {
    if cfg!(windows) {
        return os::state_dir().join("shellship").join("run");
    }
    let own = format!("shellship-{}", os::uid());
    let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d).join("shellship"),
        None => std::env::temp_dir().join(&own),
    };
    short_enough(dir, &own)
}

/// The temporary folder of macOS is too long.
fn short_enough(dir: PathBuf, own: &str) -> PathBuf {
    if dir.as_os_str().len() <= SOCKET_DIR { dir } else { Path::new("/tmp").join(own) }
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
    (m.is_dir() && os::is_mine(&dir, &m)).then_some(dir)
}

/// Make `dir`, only for the user. An error if it is there and is a link or
/// another user's, who could then read what is put in it.
pub fn make_dir(dir: &Path) -> Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match os::make_private_dir(dir) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let m = std::fs::symlink_metadata(dir)?;
    if !m.is_dir() || !os::is_mine(dir, &m) {
        return Err(Error::new(ErrorKind::PermissionDenied, format!("{} is not a folder of this user", dir.display())));
    }
    os::close_to_others(dir)
}

/// A new folder in the temporary folder, only for the user.
pub fn new_temp_dir(name: &str) -> Result<PathBuf> {
    loop {
        let dir = std::env::temp_dir().join(format!("{name}-{:016x}", rand::random::<u64>()));
        match os::make_private_dir(&dir) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            r => return r.map(|()| dir),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::*;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().mode() & 0o777
    }

    #[test]
    fn sockets_fit() {
        let of = |d: &str| short_enough(PathBuf::from(d), "shellship-501");
        assert_eq!(of("/run/user/1000/shellship"), Path::new("/run/user/1000/shellship"));
        assert_eq!(of("/var/folders/q0/abcdefghijklmnopqrstuvwxyz0123/T/shellship-501"), Path::new("/tmp/shellship-501"));
        // The longest name that ssh makes there.
        let dir = format!("/{}", "d".repeat(SOCKET_DIR - 1));
        assert_eq!(of(&dir), Path::new(&dir));
        assert_eq!(format!("{dir}/cm-{}-3.{}", "0".repeat(40), "r".repeat(16)).len(), 103);
        assert_eq!(of(&format!("{dir}d")), Path::new("/tmp/shellship-501"));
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
        if os::uid() != 0 {
            assert!(make_dir(Path::new("/usr")).is_err());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
