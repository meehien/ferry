//! Where a file is written until it is complete: under a temporary name in the
//! same folder, which a rename then puts in the place of the old file in one step.
//!
//! A rename would change more than the content where the name is a link, the
//! file has further names (hard links) or another owner, or the folder takes no
//! new files. Those are written in place.

use std::collections::HashSet;
use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context, Result};

/// The end of each temporary name.
pub const SUFFIX: &str = ".shellship-part";

/// Temporary names in use by this program.
static IN_USE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
static RANDOM: LazyLock<RandomState> = LazyLock::new(RandomState::new);

/// A temporary name, not used for anything else until it is dropped. Nobody
/// can know it before. The next try for the same file has the same one, so what
/// a broken connection left there goes away with it.
pub(crate) struct TempName {
    pub name: String,
    id: String,
}

impl TempName {
    /// For the file `name`; `folder` is its folder, and the server.
    pub fn new(folder: &str, name: &str) -> TempName {
        // Names have up to 255 bytes, and an encoding can need more than UTF-8 does.
        let mut n = name.len().min(120);
        while !name.is_char_boundary(n) {
            n -= 1;
        }
        let mut used = IN_USE.lock().unwrap();
        for count in 0.. {
            let name = format!(".{}.{:016x}{SUFFIX}", &name[..n], RANDOM.hash_one((folder, name, count)));
            let id = format!("{folder}\0{name}");
            if used.insert(id.clone()) {
                return TempName { name, id };
            }
        }
        unreachable!()
    }
}

impl Drop for TempName {
    fn drop(&mut self) {
        IN_USE.lock().unwrap().remove(&self.id);
    }
}

/// A file being written on this computer.
pub struct LocalFile {
    pub file: Arc<File>,
    target: PathBuf,
    /// None: in place.
    temp: Option<PathBuf>,
    _name: Option<TempName>,
    /// The target was not there before.
    new: bool,
    /// The temporary file stays when this is dropped.
    keep: bool,
}

impl LocalFile {
    /// `mode`: of the source. A new file is never open for more users than it,
    /// also while it is being written.
    pub fn create(target: &Path, temporary: bool, mode: u32) -> Result<LocalFile> {
        let mode = mode & 0o666 | 0o600;
        let old = target.symlink_metadata().ok();
        let new = old.is_none();
        if temporary
            && let Some((dir, base)) = target.parent().zip(target.file_name())
        {
            let name = TempName::new(&dir.to_string_lossy(), &base.to_string_lossy());
            let temp = dir.join(&name.name);
            let _ = std::fs::remove_file(&temp);
            let mode = if new { mode } else { 0o600 };
            if old.as_ref().is_none_or(|m| m.is_file() && m.nlink() == 1)
                && let Ok(file) = File::options().read(true).write(true).create_new(true).mode(mode).open(&temp)
            {
                if old.is_none_or(|m| take_over(&file, target, &m)) {
                    return Ok(LocalFile { file: Arc::new(file), target: target.into(), temp: Some(temp), _name: Some(name), new, keep: false });
                }
                let _ = std::fs::remove_file(&temp);
            }
        }
        let file = File::options().read(true).write(true).create(true).truncate(true).mode(mode).open(target).or_else(|_| File::create(target));
        let file = file.with_context(|| format!("creating {}", target.display()))?;
        Ok(LocalFile { file: Arc::new(file), target: target.into(), temp: None, _name: None, new, keep: false })
    }

    /// Go on with an earlier temporary file of at least `size` bytes.
    pub(crate) fn go_on(target: &Path, temp: &Path, size: u64) -> Option<LocalFile> {
        let file = File::options().read(true).write(true).custom_flags(libc::O_NOFOLLOW).open(temp).ok()?;
        let m = file.metadata().ok()?;
        let there = target.symlink_metadata().ok();
        // The target can have become something else since.
        let fits = m.is_file() && m.nlink() == 1 && m.len() >= size && temp.parent() == target.parent()
            && there.as_ref().is_none_or(|t| t.is_file() && t.nlink() == 1 && take_over(&file, target, t));
        fits.then(|| LocalFile { file: Arc::new(file), target: target.into(), temp: Some(temp.into()), _name: None, new: there.is_none(), keep: true })
    }

    /// The file as it is now.
    pub fn path(&self) -> &Path {
        self.temp.as_deref().unwrap_or(&self.target)
    }

    pub(crate) fn is_temporary(&self) -> bool {
        self.temp.is_some()
    }

    pub(crate) fn keep(&mut self, keep: bool) {
        self.keep = keep;
    }

    /// It is complete.
    pub fn finish(mut self) -> Result<()> {
        if let Some(temp) = &self.temp {
            let r = std::fs::rename(temp, &self.target);
            self.keep = r.is_ok();
            r.with_context(|| format!("replacing {}", self.target.display()))?;
        }
        self.keep = true;
        Ok(())
    }

    /// Stopped: nothing half-written stays, where that is possible.
    pub fn discard(mut self) {
        self.keep = false;
        if self.temp.is_none() && self.new {
            let _ = std::fs::remove_file(&self.target);
        }
    }
}

impl Drop for LocalFile {
    fn drop(&mut self) {
        if let Some(temp) = self.temp.as_ref().filter(|_| !self.keep) {
            let _ = std::fs::remove_file(temp);
        }
    }
}

/// Give the new file the owner, mode and attributes (tags, access lists) of the
/// old one. False when that is not possible.
fn take_over(file: &File, old: &Path, m: &std::fs::Metadata) -> bool {
    let Ok(now) = file.metadata() else { return false };
    now.uid() == m.uid()
        && (now.gid() == m.gid() || std::os::unix::fs::fchown(file, None, Some(m.gid())).is_ok())
        && copy_attributes(old, file)
        // Writing takes the set-user-ID bit away in place too.
        && file.set_permissions(std::fs::Permissions::from_mode(m.mode() & 0o777)).is_ok()
}

fn copy_attributes(old: &Path, new: &File) -> bool {
    let Ok(old) = File::open(old) else { return false };
    let (from, to) = (old.as_raw_fd(), new.as_raw_fd());
    let mut names = vec![0u8; 64 * 1024];
    // SAFETY: the kernel writes at most the length that is passed, here and below.
    let n = unsafe { libc::flistxattr(from, names.as_mut_ptr().cast(), names.len()) };
    if n < 0 {
        return std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOTSUP);
    }
    let mut value = vec![0u8; 64 * 1024];
    names[..n as usize].split_inclusive(|b| *b == 0).filter_map(|n| std::ffi::CStr::from_bytes_with_nul(n).ok()).all(|name| {
        // A label comes from the folder, and capabilities end with the old content.
        if name.to_bytes().starts_with(b"security.") {
            return true;
        }
        let n = unsafe { libc::fgetxattr(from, name.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
        n >= 0 && unsafe { libc::fsetxattr(to, name.as_ptr(), value.as_ptr().cast(), n as usize, 0) } == 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut n: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }

    #[test]
    fn temporary_names() {
        let a = TempName::new("box:/srv", "a.txt");
        let first = a.name.clone();
        let b = TempName::new("box:/srv", "a.txt");
        assert!(first.starts_with(".a.txt.") && first.ends_with(SUFFIX) && first != b.name);
        drop(a);
        assert_eq!(TempName::new("box:/srv", "a.txt").name, first, "the next try finds what is left");
        assert!(TempName::new("other:/srv", "a.txt").name != first);
        assert!(TempName::new("", &"ü".repeat(127)).name.len() < 200);
    }

    #[test]
    fn replaced_in_one_step() {
        let dir = crate::private::new_temp_dir("shellship-place").unwrap();
        let at = dir.join("a");
        let write = |temporary| {
            let l = LocalFile::create(&at, temporary, 0o644).unwrap();
            std::io::Write::write_all(&mut &*l.file, b"new").unwrap();
            l
        };
        std::fs::write(&at, "old one").unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o640)).unwrap();
        let l = write(true);
        assert_eq!(std::fs::read(&at).unwrap(), b"old one");
        assert_eq!(names(&dir).len(), 2);
        l.finish().unwrap();
        assert_eq!((std::fs::read(&at).unwrap(), at.metadata().unwrap().mode() & 0o777), (b"new".to_vec(), 0o640));
        // Broken off, and stopped.
        std::fs::write(&at, "old one").unwrap();
        drop(write(true));
        write(true).discard();
        assert_eq!((std::fs::read(&at).unwrap(), names(&dir)), (b"old one".to_vec(), vec!["a".to_string()]));
        std::fs::remove_file(&at).unwrap();
        write(false).discard();
        assert!(names(&dir).is_empty(), "stopped in place: a new file goes away");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn private_while_written() {
        let dir = crate::private::new_temp_dir("shellship-place").unwrap();
        for temporary in [true, false] {
            let l = LocalFile::create(&dir.join("secret"), temporary, 0o400).unwrap();
            assert_eq!(l.file.metadata().unwrap().mode() & 0o777, 0o600);
            l.discard();
            // The old file's mode counts, only its owner has the new one before that.
            let old = dir.join("old");
            File::options().write(true).create(true).truncate(true).mode(0o600).open(&old).unwrap();
            assert_eq!(LocalFile::create(&old, temporary, 0o666).unwrap().file.metadata().unwrap().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn links_stay() {
        let dir = crate::private::new_temp_dir("shellship-place").unwrap();
        let (a, hard, soft) = (dir.join("a"), dir.join("hard"), dir.join("soft"));
        std::fs::write(&a, "old one").unwrap();
        std::fs::hard_link(&a, &hard).unwrap();
        std::os::unix::fs::symlink("a", &soft).unwrap();
        for (target, text) in [(&a, "1"), (&hard, "2"), (&soft, "3")] {
            let l = LocalFile::create(target, true, 0o644).unwrap();
            assert!(!l.is_temporary());
            std::io::Write::write_all(&mut &*l.file, text.as_bytes()).unwrap();
            l.finish().unwrap();
            assert_eq!(std::fs::read_to_string(&a).unwrap(), text);
        }
        assert_eq!((a.metadata().unwrap().nlink(), names(&dir).len()), (2, 3));
        assert!(LocalFile::create(&dir, true, 0o644).is_err(), "a folder is not a file");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
