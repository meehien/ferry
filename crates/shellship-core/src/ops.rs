//! File operations beyond transfers: recursive delete and size scans.

use std::path::Path;

use anyhow::Result;
use tokio::task::JoinSet;

use crate::sftp::proto::{SSH_FXF_CREAT, SSH_FXF_EXCL, SSH_FXF_WRITE};
use crate::sftp::{Attrs, Pending, Session, expect_ok};
use crate::ssh::Master;
use crate::transfer::Progress;

/// Delete a remote file, link or directory tree over SFTP (works on
/// SFTP-only accounts without a shell). File removals in a folder are
/// pipelined; `progress.files` counts deleted entries.
pub async fn remove_tree(s: &Session, path: &str, progress: &Progress) -> Result<()> {
    progress.gate().await?;
    if let Some(shell) = s.shell() {
        shell.remove_tree(path).await.map_err(|e| e.context(format!("remove {path}")))?;
        progress.finished_one();
        return Ok(());
    }
    let attrs = s.lstat(path).await?;
    if !attrs.is_dir() || attrs.is_symlink() {
        s.remove(path).await?;
        progress.finished_one();
        return Ok(());
    }
    // Folders of the same depth together, so that a long way to the server is
    // gone once for each depth and not for each folder.
    let mut pending = Vec::new();
    let mut levels = vec![vec![path.to_string()]];
    while let Some(folders) = levels.last().filter(|f| !f.is_empty()) {
        let (mut folders, mut below) = (folders.clone().into_iter(), Vec::new());
        let mut lists = JoinSet::new();
        loop {
            while lists.len() < 32
                && let Some(d) = folders.next()
            {
                let s = s.clone();
                lists.spawn(async move { s.read_dir(&d).await.map(|entries| (d, entries)) });
            }
            let Some(list) = lists.join_next().await else { break };
            let (dir, entries) = list??;
            for e in entries {
                progress.gate().await?;
                let child = if dir.ends_with('/') { format!("{dir}{}", e.name) } else { format!("{dir}/{}", e.name) };
                if e.attrs.is_dir() && !e.attrs.is_symlink() {
                    below.push(child);
                } else {
                    let p = s.send_remove(&child)?;
                    pending.push((child, p));
                }
            }
        }
        levels.push(below);
    }
    remove_all(pending, progress).await?;
    for folders in levels.into_iter().rev() {
        progress.gate().await?;
        let sent = folders.into_iter().map(|d| s.send_rmdir(&d).map(|p| (d, p))).collect::<Result<Vec<_>>>()?;
        remove_all(sent, progress).await?;
    }
    Ok(())
}

async fn remove_all(sent: Vec<(String, Pending)>, progress: &Progress) -> Result<()> {
    for (path, p) in sent {
        expect_ok(p.wait().await?).map_err(|e| e.context(format!("remove {path}")))?;
        progress.finished_one();
    }
    Ok(())
}

/// Create an empty file, which must not exist.
pub async fn make_file(s: &Session, path: &str) -> Result<()> {
    if let Some(sh) = s.shell() {
        return sh.make_file(path).await;
    }
    let h = s.open_file(path, SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_EXCL, &Attrs::default()).await?;
    s.close(&h).await
}

/// Make a link at `path` that leads to `target`, or change the one that is there.
pub async fn make_link(s: &Session, target: &str, path: &str, exists: bool) -> Result<()> {
    if !exists {
        return s.symlink(target, path).await;
    }
    let temp = crate::transfer::beside(path, &format!(".shellship-link-{:016x}", rand::random::<u64>()));
    s.symlink(target, &temp).await?;
    let r = s.replace(&temp, path, true).await;
    if r.is_err() {
        let _ = s.remove(&temp).await;
    }
    r
}

/// Total size of remote paths in bytes, from `du` (None without a shell or du).
pub async fn remote_size(master: &Master, paths: &[String]) -> Option<u64> {
    if paths.is_empty() {
        return Some(0);
    }
    // GNU du counts apparent bytes with -b; BusyBox and BSD fall back to KiB
    // blocks. It also fails when it can't read some folder: what it counted is good.
    let mut cmd = b"if du -sb /dev/null >/dev/null 2>&1; then ".to_vec();
    cmd.extend(master.command_on("du -sb", paths));
    cmd.extend(b" 2>/dev/null; else ");
    cmd.extend(master.command_on("du -sk", paths));
    cmd.extend(br#" 2>/dev/null | awk '{s+=$1*1024} END {if (NR) print s"\t."}'; fi; true"#);
    let out = master.exec(&cmd).await.ok().filter(|o| !o.is_empty())?;
    let text = String::from_utf8_lossy(&out);
    let mut total = 0u64;
    for line in text.lines() {
        total += line.split_whitespace().next()?.parse::<u64>().ok()?;
    }
    Some(total)
}

/// The size of each of these folders, one after another: its place in the list
/// and the bytes. A server without commands gives none.
pub async fn folder_sizes(master: &Master, folders: &[String], progress: &Progress, mut each: impl FnMut(usize, u64)) -> Result<()> {
    let mut script = b"if du -sb /dev/null >/dev/null 2>&1; then o=-sb u=1; else o=-sk u=1024; fi\n".to_vec();
    for (i, f) in folders.iter().enumerate() {
        script.extend(b"du $o ");
        script.extend(master.quote(f));
        script.extend(format!(" 2>/dev/null | {{ read -r n x; echo \"$n $u {i}\"; }}\n").bytes());
    }
    let none = crate::shell::run_lines(master, &script, progress, |line| {
        let n: Vec<u64> = line.split(' ').map_while(|w| w.parse().ok()).collect();
        if let [size, unit, i] = n[..] {
            each(i as usize, size.saturating_mul(unit));
        }
    });
    if let Some(why) = none.await? { Err(why) } else { Ok(()) }
}

/// The size of the files in a local folder and all folders in it. None: stopped.
pub fn folder_size(folder: &Path, progress: &Progress) -> Option<u64> {
    let mut left = vec![folder.to_owned()];
    let mut total = 0;
    while let Some(dir) = left.pop() {
        if progress.is_cancelled() {
            return None;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                left.push(e.path());
            } else if m.is_file() && !(crate::os::MetadataExt::blocks(&m) == 0 && m.len() > 1 << 20) {
                // One without blocks is not a real file, as /proc/kcore with 128 TB.
                total += m.len();
            }
        }
    }
    Some(total)
}

/// Total size of local paths in bytes (files under folders included; links not followed).
pub fn local_size(paths: &[&Path]) -> u64 {
    fn walk(p: &Path) -> u64 {
        let Ok(m) = p.symlink_metadata() else { return 0 };
        if m.is_dir() {
            std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| walk(&e.path())).sum()).unwrap_or(0)
        } else {
            m.len()
        }
    }
    paths.iter().map(|p| walk(p)).sum()
}
