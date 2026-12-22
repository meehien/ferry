//! One large file over several `cat` and `dd` streams, for servers without
//! SFTP. The first stream takes the whole file; each further connection, once
//! it has logged in, takes over half of what the slowest one still has to do.
//! After a break only the parts that are missing are moved.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use sha1::{Digest, Sha1};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::parts::{Left, Ranges, Record};
use crate::sftp::{Attrs, Session};
use crate::shell::{BLOCK, Shell, Transfer};
use crate::transfer::{Pool, Progress, SameFile, broke_off, checkpoint, remove_remote_part};

/// `dd` seeks in these.
const UNIT: u64 = 1 << 20;
/// A rest shorter than two of these is not worth another stream.
const MIN_PART: u64 = 16 << 20;
/// Units with one checksum.
const CHECKED: u64 = 16;

struct Part {
    at: u64,
    end: u64,
    /// A stream moves it.
    taken: bool,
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
    /// `missing`: what is to be moved of a file of this size.
    fn new(size: u64, missing: Vec<(u64, u64)>) -> Board {
        let parts = missing.into_iter().map(|(at, end)| Part { at, end, taken: false }).collect();
        Board { parts: Mutex::new(parts), ended: Mutex::new(size), full: watch::Sender::new(false) }
    }

    /// Take a part that nobody has, else half of the largest rest: the part
    /// and its start.
    fn split(&self) -> Option<(usize, u64)> {
        let mut parts = self.parts.lock().unwrap();
        if let Some(n) = parts.iter().position(|p| !p.taken) {
            parts[n].taken = true;
            return Some((n, parts[n].at));
        }
        let Some(p) = parts.iter_mut().max_by_key(|p| p.end - p.at).filter(|p| p.end - p.at >= 2 * MIN_PART) else {
            self.full.send_replace(true);
            return None;
        };
        let middle = (p.at + (p.end - p.at) / 2).next_multiple_of(UNIT);
        let end = std::mem::replace(&mut p.end, middle);
        parts.push(Part { at: middle, end, taken: true });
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
    record: Option<Arc<Record>>,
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
                if let Some(r) = &self.record {
                    r.add(at, got as u64);
                }
                checkpoint(self.record.as_ref(), &self.file);
                if got < n {
                    self.board.source_ended(at + got as u64);
                }
                at_end = got < n || at + n as u64 == self.size;
            }
            Ok(())
        }
        .await;
        match r {
            // Another stream has the rest.
            Ok(()) if !at_end => {
                t.stop().await;
                Ok(())
            }
            r => t.finish(r).await,
        }
    }

    async fn send(&self, mut t: Transfer, part: usize) -> Result<()> {
        let r = async {
            while let Some((at, n)) = self.board.take(part) {
                self.progress.gate().await?;
                t.send_block(&self.file, at, n, &self.progress).await?;
                if let Some(r) = &self.record {
                    r.add(at, n as u64);
                    // What has arrived is checked before it is used.
                    if let Some(done) = r.due() {
                        r.save(&done);
                    }
                }
            }
            Ok(())
        }
        .await;
        t.finish(r).await
    }

    async fn stream(&self, t: Transfer, part: usize) -> Result<()> {
        if self.upload { self.send(t.upload(), part).await } else { self.receive(t, part).await }
    }

    /// Move parts as long as there is something left.
    async fn work(&self, shell: &Shell, main: bool) -> Result<()> {
        while let Some((part, start)) = self.board.split() {
            let start = start / UNIT;
            let command = match self.upload {
                true => format!("exec dd of=\"$p\" ibs=65536 obs={UNIT} seek={start} conv=notrunc"),
                false if start == 0 => "exec cat \"$p\"".into(),
                false => format!("exec dd if=\"$p\" bs={UNIT} skip={start}"),
            };
            // The main connection is for browsing too.
            let t = if main { shell.transfer(&self.remote, &command).await? } else { shell.transfer_here(&self.remote, &command).await? };
            self.stream(t, part).await?;
        }
        Ok(())
    }
}

async fn run(pool: &Pool, job: Job, same: SameFile, connections: usize) -> Result<u64> {
    let job = Arc::new(job);
    let mut tasks = JoinSet::new();
    let (j, first) = (job.clone(), pool.session(0).clone());
    tasks.spawn(async move {
        match first.shell() {
            Some(s) => j.work(s, true).await,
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
                Some(s) => j.work(s, false).await,
                None => Ok(()),
            }
        });
    }
    while let Some(r) = tasks.join_next().await {
        if let Err(e) = r.map_err(Into::into).flatten() {
            // The others let go of the file before anything else happens to it.
            tasks.shutdown().await;
            return Err(e);
        }
    }
    Ok(job.board.ended())
}

/// The parts that are missing, from whole units on: `dd` starts there.
fn missing(record: Option<&Arc<Record>>, size: u64) -> Vec<(u64, u64)> {
    let mut out = Ranges::none();
    for (at, end) in record.map(|r| r.done()).unwrap_or_default().missing(size) {
        out.add(at / UNIT * UNIT, end);
    }
    out.iter().collect()
}

/// Download; returns the size.
pub(crate) async fn get(pool: &Pool, remote: &str, file: Arc<File>, attrs: &Attrs, connections: usize, record: Option<Arc<Record>>, progress: &Arc<Progress>) -> Result<u64> {
    let size = attrs.size.unwrap_or(0);
    let board = Board::new(size, missing(record.as_ref(), size));
    let job = Job { board, remote: remote.into(), file, size, record, progress: progress.clone(), upload: false };
    run(pool, job, SameFile::Unchanged { size, mtime: attrs.mtime }, connections).await
}

/// Upload with the mode an scp server would give the file.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn put(pool: &Pool, shell: &Shell, file: Arc<File>, attrs: &Attrs, remote: &str, connections: usize, temporary: bool, record: Option<(Record, Left)>, progress: &Arc<Progress>) -> Result<()> {
    let (size, mode) = (attrs.size.unwrap_or(0), attrs.permissions.unwrap_or(0o600));
    let (record, left) = match record {
        Some((r, l)) => (Some(r), l),
        None => (None, Left::Nothing),
    };
    let mut place = None;
    match left {
        Left::Part { temp, done } => match arrived(shell, &file, &temp, &done).await {
            Ok(Some(done)) => place = Some((temp, done)),
            // Checked in vain because the connection broke again: next time.
            Err(e) if shell.is_closed() => return Err(e),
            _ => remove_remote_part(pool.session(0), &temp).await,
        },
        Left::Stale { temp } => remove_remote_part(pool.session(0), &temp).await,
        Left::Nothing => {}
    }
    let (path, _name, done) = match place {
        Some((path, done)) => (path, None, done),
        None => {
            let (path, name) = shell.prepare(remote, mode, temporary).await?;
            (path, name, Ranges::none())
        }
    };
    progress.skip(done.total());
    let record = record.and_then(|r| {
        let ok = path != remote && r.start(&path, done).is_ok();
        if !ok {
            r.remove();
        }
        ok.then(|| Arc::new(r))
    });
    let work = async {
        let since = shell.stat(&path, true).await?.mtime;
        let board = Board::new(size, missing(record.as_ref(), size));
        let job = Job { board, remote: path.clone(), file, size, record: record.clone(), progress: progress.clone(), upload: true };
        run(pool, job, SameFile::WrittenSince(since), connections).await?;
        shell.commit(&path, remote, size, mode, attrs.mtime).await
    };
    let r = work.await;
    if let Err(e) = &r {
        if record.is_some() && broke_off(e) {
            if let Some(r) = &record {
                r.save(&r.done());
                r.close();
            }
            return Err(r.unwrap_err());
        }
        if path != remote && !shell.is_closed() {
            remove_remote_part(pool.session(0), &path).await;
        }
    }
    if let Some(r) = &record {
        r.remove();
    }
    r
}

/// The parts that the server really has of those that were sent, from their
/// checksums. None: nothing can be used.
async fn arrived(shell: &Shell, file: &Arc<File>, temp: &str, sent: &Ranges) -> Result<Option<Ranges>> {
    if !temp.ends_with(crate::place::SUFFIX) {
        return Ok(None);
    }
    let units: Vec<(u64, u64)> = sent.iter().flat_map(|(at, end)| {
        let (first, last) = (at.div_ceil(UNIT), end / UNIT);
        (first..last).step_by(CHECKED as usize).map(move |u| (u, CHECKED.min(last - u)))
    }).collect();
    let theirs = shell.sums(temp, &units).await?;
    if theirs.len() != units.len() {
        return Ok(None);
    }
    let file = file.clone();
    tokio::task::spawn_blocking(move || {
        let mut done = Ranges::none();
        let mut buf = vec![0; UNIT as usize];
        for ((at, n), theirs) in units.into_iter().zip(theirs) {
            let mut sum = Sha1::new();
            for u in at..at + n {
                file.read_exact_at(&mut buf, u * UNIT)?;
                sum.update(&buf);
            }
            if sum.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == theirs {
                done.add(at * UNIT, (at + n) * UNIT);
            }
        }
        Ok(Some(done).filter(|d| d.total() > 0))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_once() {
        let size = 100 * UNIT + 5;
        let b = Board::new(size, vec![(0, size)]);
        assert_eq!(b.split(), Some((0, 0)));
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
        // Only what is missing: each part to one stream.
        let b = Board::new(size, vec![(UNIT, 2 * UNIT), (90 * UNIT, size)]);
        assert_eq!([b.split(), b.split(), b.split()], [Some((0, UNIT)), Some((1, 90 * UNIT)), None]);
        assert!(Board::new(size, Vec::new()).split().is_none());
    }
}
