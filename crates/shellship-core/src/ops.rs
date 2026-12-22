//! File operations beyond transfers: recursive delete and size scans.

use std::path::Path;

use anyhow::Result;

use crate::sftp::{Session, expect_ok};
use crate::ssh::Master;
use crate::transfer::Progress;

/// Delete a remote file, link or directory tree over SFTP (works on
/// SFTP-only accounts without a shell). File removals in a folder are
/// pipelined; `progress.files` counts deleted entries.
pub async fn remove_tree(s: &Session, path: &str, progress: &Progress) -> Result<()> {
    progress.gate().await?;
    if let Some(shell) = s.shell() {
        shell.remove_tree(path).await.map_err(|e| e.context(format!("remove {path}")))?;
        progress.files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return Ok(());
    }
    let attrs = s.lstat(path).await?;
    if !attrs.is_dir() || attrs.is_symlink() {
        s.remove(path).await?;
        progress.files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return Ok(());
    }
    let mut pending = Vec::new();
    for e in s.read_dir(path).await? {
        progress.gate().await?;
        let child = if path.ends_with('/') { format!("{path}{}", e.name) } else { format!("{path}/{}", e.name) };
        if e.attrs.is_dir() && !e.attrs.is_symlink() {
            Box::pin(remove_tree(s, &child, progress)).await?;
        } else {
            let p = s.send_remove(&child)?;
            pending.push((child, p));
        }
    }
    for (child, p) in pending {
        expect_ok(p.wait().await?).map_err(|e| e.context(format!("remove {child}")))?;
        progress.files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    s.rmdir(path).await?;
    progress.files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(())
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
    // GNU du counts apparent bytes with -b; BusyBox and BSD fall back to KiB blocks.
    let mut cmd = master.command_on("du -sb", paths);
    cmd.extend(b" 2>/dev/null || ");
    cmd.extend(master.command_on("du -sk", paths));
    cmd.extend(br#" | awk '{s+=$1*1024} END {print s"\t."}'"#);
    let out = master.exec(&cmd).await.ok()?;
    let text = String::from_utf8_lossy(&out);
    let mut total = 0u64;
    for line in text.lines() {
        total += line.split_whitespace().next()?.parse::<u64>().ok()?;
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
