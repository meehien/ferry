//! Tags on local files. The system has the place for them: see
//! `shellship_core::os::tags`. There are none over SFTP.

use std::path::Path;

use shellship_core::os;

/// The colour tags, in menu order: (id, label).
pub const COLOURS: &[(&str, &str)] = &[("red", "Red"), ("orange", "Orange"), ("yellow", "Yellow"), ("green", "Green"), ("blue", "Blue"), ("purple", "Purple"), ("grey", "Gray")];

pub fn parse(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()
}

/// A file's tags. None when the file system can't have them.
pub fn read(path: &Path) -> Vec<String> {
    parse(&os::tags::read(path))
}

fn write(path: &Path, tags: &[String]) -> Result<(), String> {
    os::tags::write(path, &tags.join(",")).map_err(|e| format!("{}: {e}", path.display()))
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
