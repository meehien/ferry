//! Colour tags on local files, in the `user.xdg.tags` extended attribute
//! (comma-separated), as Dolphin and other freedesktop file managers use it.
//! Servers have no extended attributes over SFTP, so tags are local only.

use std::path::Path;

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;

/// The attribute GIO calls `xattr::xdg.tags`.
const ATTR: &std::ffi::CStr = c"user.xdg.tags";

/// The colour tags, in menu order: (id, label).
pub const COLOURS: &[(&str, &str)] = &[("red", "Red"), ("orange", "Orange"), ("yellow", "Yellow"), ("green", "Green"), ("blue", "Blue"), ("purple", "Purple"), ("grey", "Grey")];

pub fn parse(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()
}

/// A file's tags (empty when there are none or the file system has no xattrs).
/// Symbolic links themselves have none (no following, as before).
pub fn read(path: &Path) -> Vec<String> {
    let Ok(p) = CString::new(path.as_os_str().as_bytes()) else { return Vec::new() };
    let mut buf = vec![0u8; 1024];
    // SAFETY: the buffer's length is passed; lgetxattr writes at most that much.
    let n = unsafe { libc::lgetxattr(p.as_ptr(), ATTR.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    if n <= 0 {
        return Vec::new();
    }
    parse(&String::from_utf8_lossy(&buf[..n as usize]))
}

fn write(path: &Path, tags: &[String]) -> Result<(), String> {
    let p = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let value = tags.join(",");
    // SAFETY: pointers and lengths come from live Rust values.
    let r = unsafe { libc::lsetxattr(p.as_ptr(), ATTR.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
    if r == 0 { Ok(()) } else { Err(format!("{}: {}", path.display(), std::io::Error::last_os_error())) }
}

/// Add `tag` to every path, or remove it from all if they all have it.
pub fn toggle(paths: &[std::path::PathBuf], tag: &str) -> Result<bool, String> {
    let all = paths.iter().all(|p| read(p).iter().any(|t| t == tag));
    for p in paths {
        let mut t = read(p);
        t.retain(|x| x != tag);
        if !all {
            t.push(tag.to_string());
        }
        write(p, &t)?;
    }
    Ok(!all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing() {
        assert_eq!(parse("red, work,,blue"), ["red", "work", "blue"]);
        assert!(parse("").is_empty());
    }

    #[test]
    fn toggling() {
        let p = std::env::temp_dir().join(format!("shellship-tags-{}", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        // Skip where the file system has no user xattrs.
        if write(&p, &["probe".into()]).is_err() {
            std::fs::remove_file(&p).unwrap();
            return;
        }
        write(&p, &["work".into()]).unwrap();
        let paths = vec![p.clone()];
        assert!(toggle(&paths, "red").unwrap());
        assert_eq!(read(&p), ["work", "red"]);
        assert!(!toggle(&paths, "red").unwrap());
        assert_eq!(read(&p), ["work"]);
        std::fs::remove_file(&p).unwrap();
    }
}
