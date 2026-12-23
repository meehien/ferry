//! Symbolic links in a folder that is copied to this computer.
//!
//! They are made after all files, so that no file is ever written through one.
//! A link that leads out of the folder is left out: a later copy into the same
//! folder would write wherever the server wants.

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail, ensure};

use crate::rules::{Rules, safe_name};
use crate::sftp::Attrs;
use crate::transfer::times_of;

pub(crate) struct Link {
    /// Where it goes.
    pub path: PathBuf,
    /// So many folders are between it and the one that is copied.
    pub depth: usize,
    pub target: PathBuf,
    pub attrs: Attrs,
}

/// Does it lead to something in the folder, whatever is there? After a name,
/// `..` can lead anywhere: the name may be a link too.
fn stays_inside(depth: usize, target: &Path) -> bool {
    let (mut up, mut names) = (0, false);
    for c in target.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if !names => up += 1,
            Component::Normal(_) => names = true,
            _ => return false,
        }
    }
    up <= depth
}

impl Link {
    /// Make it. False: the rules keep what is there. With `all` it may lead anywhere.
    pub fn make(&self, rules: &Rules, all: bool) -> Result<bool> {
        ensure!(all || stays_inside(self.depth, &self.target), "leads to “{}”, which can be outside of the copied folder, and was left out", self.target.display());
        let target = if (rules.safe_names || cfg!(windows)) && !all { Cow::Owned(safe(&self.target)) } else { Cow::Borrowed(self.target.as_path()) };
        let path = &self.path;
        match path.symlink_metadata() {
            Ok(m) if m.is_dir() => bail!("a folder is there"),
            Ok(m) if m.is_symlink() && std::fs::read_link(path)? == *target => return Ok(true),
            Ok(m) if !rules.replaces_attrs(&self.attrs, &Attrs { size: Some(m.len()), ..times_of(&m) }) => return Ok(false),
            Ok(_) => {}
            Err(_) => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                crate::os::make_link(&target, path)?;
                return Ok(true);
            }
        }
        let temp = path.with_file_name(format!(".shellship-link-{:016x}", rand::random::<u64>()));
        crate::os::make_link(&target, &temp)?;
        // There, a link to a folder can't take the place of a file.
        let free = if cfg!(windows) { remove(path) } else { Ok(()) };
        free.and_then(|()| std::fs::rename(&temp, path)).inspect_err(|_| {
            let _ = remove(&temp);
        })?;
        Ok(true)
    }
}

/// The names as the files got them.
fn safe(target: &Path) -> PathBuf {
    let name = |c: Component| match c {
        Component::Normal(n) => safe_name(&n.to_string_lossy()).into(),
        other => other.as_os_str().to_owned(),
    };
    target.components().map(name).collect()
}

/// Windows tells links to folders from those to files.
fn remove(link: &Path) -> std::io::Result<()> {
    std::fs::remove_file(link).or_else(|e| std::fs::remove_dir(link).map_err(|_| e))
}

/// Take away the links that an earlier try left in a private folder.
pub(crate) fn remove_all(top: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(top)? {
        let e = e?;
        let kind = e.file_type()?;
        if kind.is_symlink() {
            remove(&e.path())?;
        } else if kind.is_dir() {
            remove_all(&e.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_out_of_the_folder() {
        for (rel, target) in [("a", "b"), ("a", "./b/c"), ("a", "."), ("d/a", ".."), ("d/a", "../b"), ("d/e/a", "../../b/c"), ("a", "b..")] {
            assert!(stays_inside(rel.matches('/').count(), Path::new(target)), "{rel} → {target}");
        }
        for (rel, target) in [("a", "/etc"), ("a", "/"), ("a", ".."), ("a", "../b"), ("d/a", "../../b"), ("a", "b/.."), ("a", "b/../../c"), ("d/a", ".././../b"), ("d/a", "../b/../../c")] {
            assert!(!stays_inside(rel.matches('/').count(), Path::new(target)), "{rel} → {target}");
        }
    }

    #[test]
    fn made_and_replaced() {
        let top = crate::private::new_temp_dir("shellship-links").unwrap();
        let link = |rel: &str, target: &str| Link { path: top.join(rel), depth: rel.matches('/').count(), target: target.into(), attrs: Attrs { size: Some(1), mtime: Some(1), ..Default::default() } };
        let leads = |rel: &str| std::fs::read_link(top.join(rel)).unwrap_or_default();
        let rules = Rules::default();
        std::fs::write(top.join("file"), "text").unwrap();
        std::fs::create_dir(top.join("folder")).unwrap();
        for (rel, target) in [("new/a", "../file"), ("new/a", "../folder"), ("file", "folder")] {
            assert!(link(rel, target).make(&rules, false).unwrap());
            assert_eq!(leads(rel), Path::new(target));
        }
        assert!(link("folder", "file").make(&rules, false).is_err() && top.join("folder").is_dir());
        assert!(link("b", "/etc").make(&rules, false).is_err() && top.join("b").symlink_metadata().is_err());
        assert!(link("b", "/etc").make(&rules, true).unwrap());
        // The one there is newer.
        let older = Rules { replace: crate::rules::Replace::Older, ..Rules::default() };
        assert!(!link("file", "new").make(&older, false).unwrap() && leads("file") == Path::new("folder"));
        let names = Rules { safe_names: true, ..Rules::default() };
        assert!(link("new/c", "../x:y/./z").make(&names, false).unwrap());
        assert_eq!(leads("new/c"), Path::new("../x%3Ay/z"));
        assert_eq!(std::fs::read_dir(top.join("new")).unwrap().count(), 2);
        remove_all(&top).unwrap();
        assert!(top.join("folder").is_dir() && top.join("new").read_dir().unwrap().next().is_none() && top.join("b").symlink_metadata().is_err());
        std::fs::remove_dir_all(top).unwrap();
    }
}
