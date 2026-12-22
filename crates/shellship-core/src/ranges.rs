//! One large file over several `cat` and `dd` streams, for servers without
//! SFTP. The first stream takes the whole file; each further connection, once
//! it has logged in, takes over half of what the slowest one still has to do.

use std::fs::File;
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::sftp::{Attrs, Session};
use crate::shell::{BLOCK, Shell, Transfer};
use crate::transfer::{Pool, Progress, SameFile};

/// `dd` seeks in these.
const UNIT: u64 = 1 << 20;
/// A rest shorter than two of these is not worth another stream.
const MIN_PART: u64 = 16 << 20;

struct Part {
    at: u64,
    end: u64,
}

/// Who moves which bytes.
struct Board {
    parts: Mutex<Vec<Part>>,
    /// Where the source ended, if before its expected size.
    ended: Mutex<u64>,
    /// Nothing is left for a stream that starts now.
    full: watch::Sender<bool>,
}

impl Board {
    fn new(size: u64) -> Board {
        Board { parts: Mutex::new(vec![Part { at: 0, end: size }]), ended: Mutex::new(size), full: watch::Sender::new(false) }
    }

    /// Take half of the largest rest: the new part and its start.
    fn split(&self) -> Option<(usize, u64)> {
        let mut parts = self.parts.lock().unwrap();
        let p = parts.iter_mut().max_by_key(|p| p.end - p.at)?;
        let middle = (p.at + (p.end - p.at) / 2).next_multiple_of(UNIT);
        if p.end - p.at < 2 * MIN_PART {
            self.full.send_replace(true);
            return None;
        }
        let end = std::mem::replace(&mut p.end, middle);
        parts.push(Part { at: middle, end });
        Some((parts.len() - 1, middle))
    }

    /// The part's next block. It is the caller's from here on.
    fn take(&self, part: usize) -> Option<(u64, usize)> {
        let p = &mut self.parts.lock().unwrap()[part];
        let (at, n) = (p.at, (p.end - p.at).min(BLOCK as u64));
        p.at += n;
        (n > 0).then_some((at, n as usize))
    }

    fn source_ended(&self, at: u64) {
        let mut e = self.ended.lock().unwrap();
        *e = at.min(*e);
    }

    fn ended(&self) -> u64 {
        *self.ended.lock().unwrap()
    }
}

struct Job {
    board: Board,
    remote: String,
    file: Arc<File>,
    size: u64,
    progress: Arc<Progress>,
    upload: bool,
}

impl Job {
    async fn receive(&self, mut t: Transfer, part: usize) -> Result<()> {
        let mut at_end = false;
        let r = async {
            while !at_end {
                self.progress.gate().await?;
                let Some((at, n)) = self.board.take(part) else { break };
                let got = t.receive_block(&self.file, at, n, &self.progress).await?;
                if got < n {
                    self.board.source_ended(at + got as u64);
                }
                at_end = got < n || at + n as u64 == self.size;
            }
            Ok(())
        }
        .await;
        match r {
            // Another stream has the rest: dropping this one ends it.
            Ok(()) if !at_end => Ok(()),
            r => t.finish(r).await,
        }
    }

    async fn send(&self, mut t: Transfer, part: usize) -> Result<()> {
        let r = async {
            while let Some((at, n)) = self.board.take(part) {
                self.progress.gate().await?;
                t.send_block(&self.file, at, n, &self.progress).await?;
            }
            Ok(())
        }
        .await;
        t.finish(r).await
    }

    async fn stream(&self, t: Transfer, part: usize) -> Result<()> {
        if self.upload { self.send(t, part).await } else { self.receive(t, part).await }
    }

    /// Help as long as there is something left.
    async fn help(&self, shell: &Shell) -> Result<()> {
        while let Some((part, start)) = self.board.split() {
            let start = start / UNIT;
            let command = if self.upload { write_from(start) } else { format!("exec dd if=\"$p\" bs={UNIT} skip={start}") };
            let t = shell.transfer_here(&self.remote, &command).await?;
            self.stream(t, part).await?;
        }
        Ok(())
    }
}

/// Write stdin into the file from `start` on.
fn write_from(start: u64) -> String {
    format!("exec dd of=\"$p\" ibs=65536 obs={UNIT} seek={start} conv=notrunc")
}

async fn run(pool: &Pool, first: Transfer, job: Job, same: SameFile, connections: usize) -> Result<u64> {
    let job = Arc::new(job);
    let mut tasks = JoinSet::new();
    let j = job.clone();
    let shell = pool.session(0).clone();
    tasks.spawn(async move {
        j.stream(first, 0).await?;
        match shell.shell() {
            Some(s) => j.help(s).await,
            None => Ok(()),
        }
    });
    for slot in 1..connections {
        let (j, pool) = (job.clone(), pool.clone());
        tasks.spawn(async move {
            let mut full = j.board.full.subscribe();
            let helper = tokio::select! {
                s = pool.helper(slot, &j.remote, same) => s,
                _ = full.wait_for(|f| *f) => None,
            };
            match helper.as_ref().and_then(Session::shell) {
                Some(s) => j.help(s).await,
                None => Ok(()),
            }
        });
    }
    while let Some(r) = tasks.join_next().await {
        r??;
    }
    Ok(job.board.ended())
}

/// Download; returns the size.
pub(crate) async fn get(pool: &Pool, shell: &Shell, remote: &str, file: Arc<File>, attrs: &Attrs, connections: usize, progress: &Arc<Progress>) -> Result<u64> {
    let size = attrs.size.unwrap_or(0);
    let first = shell.transfer(remote, "exec cat \"$p\"").await?;
    let job = Job { board: Board::new(size), remote: remote.into(), file, size, progress: progress.clone(), upload: false };
    run(pool, first, job, SameFile::Unchanged { size, mtime: attrs.mtime }, connections).await
}

/// Upload with the mode an scp server would give the file.
pub(crate) async fn put(pool: &Pool, shell: &Shell, file: Arc<File>, attrs: &Attrs, remote: &str, connections: usize, progress: &Arc<Progress>) -> Result<()> {
    let (size, mode) = (attrs.size.unwrap_or(0), attrs.permissions.unwrap_or(0o600));
    // Empty before anybody writes, and never readable for more users than at the end.
    let body = format!(
        "n=; [ -e \"$p\" ] || n=1; m=$(umask); [ -z \"$n\" ] || umask 077; : >\"$p\" || exit 1; \
         [ -z \"$n\" ] || chmod $(printf %o $((0{:o} & ~$m))) \"$p\"; printf k; {}",
        mode & 0o777,
        write_from(0)
    );
    let mut first = shell.transfer(remote, &body).await?;
    if let Err(e) = first.ready().await {
        return first.finish(Err(e)).await;
    }
    let since = shell.stat(remote, true).await?.mtime;
    let job = Job { board: Board::new(size), remote: remote.into(), file, size, progress: progress.clone(), upload: true };
    run(pool, first, job, SameFile::WrittenSince(since), connections).await?;
    if shell.stat(remote, true).await?.size != Some(size) {
        bail!("the server's copy of {remote} is incomplete");
    }
    if attrs.mtime.is_some() {
        // Like the plain upload: a time that can't be set is no failure.
        let _ = shell.setstat(remote, &Attrs { mtime: attrs.mtime, ..Default::default() }).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_once() {
        let size = 100 * UNIT + 5;
        let b = Board::new(size);
        let mut seen = vec![b.take(0).unwrap()];
        let mut starts = vec![0];
        while let Some((part, start)) = b.split() {
            assert_eq!(start % UNIT, 0);
            assert_eq!(part, starts.len());
            starts.push(start);
            seen.extend(b.take(0));
        }
        assert!(starts.len() > 2 && *b.full.borrow());
        for part in 0..starts.len() {
            while let Some(x) = b.take(part) {
                seen.push(x);
            }
        }
        seen.sort();
        let mut at = 0;
        for (start, n) in seen {
            assert_eq!(start, at);
            at += n as u64;
        }
        assert_eq!(at, size);
        b.source_ended(7);
        b.source_ended(9);
        assert_eq!(b.ended(), 7);
    }
}
