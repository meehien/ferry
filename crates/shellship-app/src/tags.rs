//! Colour tags on local files, in the `user.xdg.tags` extended attribute
//! (comma-separated), as Dolphin and other freedesktop file managers use it.
//! Servers have no extended attributes over SFTP, so tags are local only.

use std::path::Path;

use gtk::gio;
use gtk::prelude::*;

const ATTR: &str = "xattr::xdg.tags";

/// The colour tags, in menu order: (id, label).
pub const COLOURS: &[(&str, &str)] = &[("red", "Red"), ("orange", "Orange"), ("yellow", "Yellow"), ("green", "Green"), ("blue", "Blue"), ("purple", "Purple"), ("grey", "Grey")];

pub fn parse(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()
}

/// A file's tags (empty when there are none or the file system has no xattrs).
pub fn read(path: &Path) -> Vec<String> {
    gio::File::for_path(path)
        .query_info(ATTR, gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS, None::<&gio::Cancellable>)
        .ok()
        .and_then(|i| i.attribute_as_string(ATTR))
        .map(|v| parse(&v))
        .unwrap_or_default()
}

fn write(path: &Path, tags: &[String]) -> Result<(), String> {
    gio::File::for_path(path)
        .set_attribute_string(ATTR, &tags.join(","), gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS, None::<&gio::Cancellable>)
        .map_err(|e| format!("{}: {}", path.display(), e.message()))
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
