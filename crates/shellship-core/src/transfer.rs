//! File and tree transfers over SFTP, or scp where the server has no SFTP.
//!
//! Throughput comes from keeping the pipe full: every transfer keeps up to
//! `requests` READ/WRITE requests in flight. On high-latency links a single
//! SSH channel is additionally capped by its flow-control window (OpenSSH:
//! 2 MiB per channel), so large files can be split over several channels of
//! the same ControlMaster connection, each with its own window.

use std::collections::VecDeque;
use std::fs::File;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::sftp::proto::{SSH_FXF_CREAT, SSH_FXF_READ, SSH_FXF_TRUNC, SSH_FXF_WRITE};
use crate::sftp::{Attrs, Handle, Pending, Session, StatusCode, expect_data, expect_handle, expect_ok};
use crate::ssh::Master;

/// Tuning knobs. The defaults are what ShellShip uses unless told otherwise.
#[derive(Clone, Debug)]
pub struct Options {
    /// Requests in flight per file and channel.
    pub requests: usize,
    /// Bytes per READ/WRITE; `None` = the server's maximum (OpenSSH: 256 KiB).
    pub chunk: Option<u32>,
    /// SSH channels used for one large file.
    pub channels: usize,
    /// Files transferred at once in a tree transfer.
    pub files: usize,
    /// Keep modification times (and permissions for new files).
    pub preserve: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { requests: 64, chunk: None, channels: 4, files: 32, preserve: true }
    }
}

/// Live counters, readable from another task/thread, and the controls a
/// queue needs: pause/resume (requests stop being issued; the connection
/// stays open) and cancel (the transfer fails with [`Cancelled`]).
#[derive(Debug, Default)]
pub struct Progress {
    pub bytes: AtomicU64,
    pub files: AtomicU64,
    paused: AtomicBool,
    cancelled: AtomicBool,
    wake: tokio::sync::Notify,
    /// Bytes per second; 0 = unlimited.
    limit: AtomicU64,
    /// Start of the current rate window: (time, bytes at that time).
    window: std::sync::Mutex<Option<(std::time::Instant, u64)>>,
}

/// The error a cancelled transfer ends with.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped")
    }
}

impl std::error::Error for Cancelled {}

impl Progress {
    pub(crate) fn add(&self, n: u64) {
        self.bytes.fetch_add(n, Ordering::Relaxed);
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        // Time spent paused must not count as unused speed allowance.
        *self.window.lock().unwrap() = None;
        self.wake.notify_waiters();
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Cap the average speed (bytes per second; 0 = unlimited).
    pub fn set_limit(&self, bytes_per_second: u64) {
        self.limit.store(bytes_per_second, Ordering::SeqCst);
        *self.window.lock().unwrap() = None;
    }

    /// How long to wait to stay under the limit.
    fn throttle(&self) -> Option<Duration> {
        let limit = self.limit.load(Ordering::Relaxed);
        if limit == 0 {
            return None;
        }
        let now = std::time::Instant::now();
        let bytes = self.bytes.load(Ordering::Relaxed);
        let mut w = self.window.lock().unwrap();
        let (start, base) = *w.get_or_insert((now, bytes));
        let allowed = (now.duration_since(start).as_secs_f64() * limit as f64) as u64;
        let done = bytes.saturating_sub(base);
        (done > allowed).then(|| Duration::from_secs_f64((done - allowed) as f64 / limit as f64))
    }

    /// Wait here while paused; fail once cancelled. Transfers call it before
    /// each batch of requests.
    pub async fn gate(&self) -> Result<()> {
        loop {
            if self.is_cancelled() {
                return Err(Cancelled.into());
            }
            if !self.is_paused() {
                match self.throttle() {
                    // Over the speed limit: wait a little, then check again.
                    Some(d) => {
                        tokio::time::sleep(d.min(Duration::from_millis(500))).await;
                        continue;
                    }
                    None => return Ok(()),
                }
            }
            let woken = self.wake.notified();
            if self.is_paused() && !self.is_cancelled() {
                woken.await;
            }
        }
    }
}

/// True if `e` is (or wraps) [`Cancelled`].
pub fn is_cancelled(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Cancelled>())
}

/// Several sessions to one host, sharing its ControlMaster connection.
#[derive(Clone)]
pub struct Pool {
    pub master: Master,
    sessions: Vec<Session>,
    next: Arc<AtomicUsize>,
}

impl Pool {
    /// Open `n` SFTP channels (the first one also logs in if needed).
    pub async fn open(master: Master, n: usize) -> Result<Self> {
        Self::open_spread(master, n, 1).await
    }

    /// Open `n` SFTP channels spread over `connections` TCP connections.
    pub async fn open_spread(master: Master, n: usize, connections: usize) -> Result<Self> {
        let connections = connections.clamp(1, n.max(1));
        let first = Session::open(&master).await?;
        // A shell session starts a channel for each file by itself.
        let n = if first.shell().is_some() { 1 } else { n };
        let mut sessions = vec![first];
        let mut more = JoinSet::new();
        for i in 1..n.max(1) {
            let m = master.with_slot(i % connections);
            more.spawn(async move { Session::open(&m).await });
        }
        while let Some(s) = more.join_next().await {
            sessions.push(s??);
        }
        Ok(Self { master, sessions, next: Arc::new(AtomicUsize::new(0)) })
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn session(&self, i: usize) -> &Session {
        &self.sessions[i % self.sessions.len()]
    }

    /// See [`Session::prefers_tar`].
    pub fn prefers_tar(&self) -> bool {
        self.sessions[0].prefers_tar()
    }

    /// Round-robin pick.
    pub fn any(&self) -> &Session {
        self.session(self.next.fetch_add(1, Ordering::Relaxed))
    }
}

fn chunk_for_read(s: &Session, o: &Options) -> u32 {
    o.chunk.unwrap_or(u32::MAX).min(s.max_read()).max(4096)
}

fn chunk_for_write(s: &Session, o: &Options) -> u32 {
    o.chunk.unwrap_or(u32::MAX).min(s.max_write()).max(4096)
}

/// Below this size per extra channel, splitting a file isn't worth it.
const MIN_BYTES_PER_CHANNEL: u64 = 16 << 20;

fn split(size: u64, parts: usize, align: u64) -> Vec<(u64, u64)> {
    let per = size.div_ceil(parts as u64).div_ceil(align) * align;
    let mut out = Vec::new();
    let mut start = 0;
    while start < size {
        let end = (start + per).min(size);
        out.push((start, end));
        start = end;
    }
    if out.is_empty() {
        out.push((0, 0));
    }
    out
}

fn channels_for(size: u64, wanted: usize, available: usize) -> usize {
    let by_size = (size / MIN_BYTES_PER_CHANNEL).max(1) as usize;
    wanted.min(available).min(by_size).max(1)
}

// ---- download ----------------------------------------------------------------

/// Download one remote file. Returns the number of bytes written.
pub async fn get_file(pool: &Pool, remote: &str, local: &Path, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    let s0 = pool.session(0).clone();
    let attrs = s0.stat(remote).await?;
    if attrs.is_dir() {
        bail!("{remote} is a directory");
    }
    let size = attrs.size.unwrap_or(0);
    let file = File::create(local).with_context(|| format!("creating {}", local.display()))?;
    if let Some(shell) = s0.shell() {
        let got = shell.get(remote, &file, progress).await?;
        if o.preserve {
            set_local_times(local, &attrs);
        }
        progress.files.fetch_add(1, Ordering::Relaxed);
        return Ok(got);
    }
    file.set_len(size)?;
    let file = Arc::new(file);

    let n = channels_for(size, o.channels, pool.len());
    let align = chunk_for_read(&s0, o) as u64;
    let mut tasks = JoinSet::new();
    for (i, (start, end)) in split(size, n, align).into_iter().enumerate() {
        let s = pool.session(i).clone();
        let (path, file, o, progress) = (remote.to_owned(), file.clone(), o.clone(), progress.clone());
        tasks.spawn(async move {
            let h = s.open_file(&path, SSH_FXF_READ, &Attrs::default()).await?;
            let r = read_range(&s, &h, &file, start, end, &o, &progress).await;
            let _ = s.close(&h).await;
            r
        });
    }
    let mut got_end = 0u64;
    while let Some(r) = tasks.join_next().await {
        got_end = got_end.max(r??);
    }
    if got_end < size {
        // The file shrank while we read it.
        file.set_len(got_end)?;
    }
    if o.preserve {
        set_local_times(local, &attrs);
    }
    progress.files.fetch_add(1, Ordering::Relaxed);
    Ok(got_end.min(size))
}

/// Read `[start, end)` into `file`, keeping `requests` reads in flight.
/// Returns the offset actually reached (less than `end` at EOF).
async fn read_range(s: &Session, h: &Handle, file: &File, start: u64, mut end: u64, o: &Options, progress: &Progress) -> Result<u64> {
    let chunk = chunk_for_read(s, o) as u64;
    let window = o.requests.max(1);
    let mut inflight: VecDeque<(u64, u64, Pending)> = VecDeque::with_capacity(window);
    let mut next = start;
    let mut reached = start;
    loop {
        progress.gate().await?;
        while inflight.len() < window && next < end {
            let len = chunk.min(end - next);
            inflight.push_back((next, len, s.send_read(h, next, len as u32)?));
            next += len;
        }
        let Some((off, len, p)) = inflight.pop_front() else { break };
        match expect_data(p.wait().await?)? {
            Some(data) => {
                file.write_all_at(&data, off)?;
                let got = data.len() as u64;
                progress.add(got);
                reached = reached.max(off + got);
                if got < len {
                    // Short read: ask for the rest (rare once chunk <= server max).
                    let rest = s.send_read(h, off + got, (len - got) as u32)?;
                    inflight.push_front((off + got, len - got, rest));
                }
            }
            None => {
                // EOF before `end`: stop asking past this point.
                end = end.min(off);
                next = next.min(end);
            }
        }
    }
    Ok(reached)
}

// ---- upload ------------------------------------------------------------------

/// Upload one local file. Returns the number of bytes sent.
pub async fn put_file(pool: &Pool, local: &Path, remote: &str, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    let file = Arc::new(File::open(local).with_context(|| format!("opening {}", local.display()))?);
    let meta = file.metadata()?;
    if meta.is_dir() {
        bail!("{} is a directory", local.display());
    }
    let size = meta.len();
    let s0 = pool.session(0).clone();
    if let Some(shell) = s0.shell() {
        shell.put(&file, size, meta.permissions().mode(), mtime_of(&meta, o), remote, progress).await?;
        progress.files.fetch_add(1, Ordering::Relaxed);
        return Ok(size);
    }
    let mode = Attrs { permissions: Some(meta.permissions().mode() & 0o7777), ..Default::default() };
    // Create/truncate once, then every channel writes its own range.
    let h0 = s0.open_file(remote, SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC, &mode).await?;

    let n = channels_for(size, o.channels, pool.len());
    let align = chunk_for_write(&s0, o) as u64;
    let mut tasks = JoinSet::new();
    for (i, (start, end)) in split(size, n, align).into_iter().enumerate() {
        let s = pool.session(i).clone();
        let (path, file, o, progress) = (remote.to_owned(), file.clone(), o.clone(), progress.clone());
        let h0 = (i == 0).then(|| h0.clone());
        tasks.spawn(async move {
            let h = match h0 {
                Some(h) => h,
                None => s.open_file(&path, SSH_FXF_WRITE, &Attrs::default()).await?,
            };
            let r = write_range(&s, &h, &file, start, end, &o, &progress).await;
            let c = s.close(&h).await;
            r.and(c)
        });
    }
    while let Some(r) = tasks.join_next().await {
        r??;
    }
    if o.preserve {
        let _ = s0.send_setstat(remote, &times_of(&meta))?.wait().await;
    }
    progress.files.fetch_add(1, Ordering::Relaxed);
    Ok(size)
}

async fn write_range(s: &Session, h: &Handle, file: &File, start: u64, end: u64, o: &Options, progress: &Progress) -> Result<()> {
    let chunk = chunk_for_write(s, o) as u64;
    let window = o.requests.max(1);
    let mut inflight: VecDeque<(u64, Pending)> = VecDeque::with_capacity(window);
    let mut next = start;
    let mut buf = vec![0u8; chunk as usize];
    loop {
        progress.gate().await?;
        while inflight.len() < window && next < end {
            let len = chunk.min(end - next) as usize;
            file.read_exact_at(&mut buf[..len], next)?;
            inflight.push_back((len as u64, s.send_write(h, next, &buf[..len])?));
            next += len as u64;
        }
        let Some((len, p)) = inflight.pop_front() else { break };
        expect_ok(p.wait().await?)?;
        progress.add(len);
    }
    Ok(())
}

// ---- trees -------------------------------------------------------------------

/// Outcome of a tree transfer.
#[derive(Debug, Default)]
pub struct TreeStats {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub skipped_links: u64,
    pub errors: Vec<String>,
}

struct RemoteFile {
    rel: PathBuf,
    attrs: Attrs,
}

/// Download a remote directory tree into `local_dir` (created if needed).
pub async fn get_tree(pool: &Pool, remote_dir: &str, local_dir: &Path, o: &Options, progress: &Arc<Progress>) -> Result<TreeStats> {
    let mut stats = TreeStats::default();
    std::fs::create_dir_all(local_dir)?;

    // Walk: list directories concurrently.
    let mut files = Vec::new();
    let mut listing = JoinSet::new();
    let walk_slots = Arc::new(Semaphore::new(o.files.max(1)));
    let spawn_list = |listing: &mut JoinSet<_>, rel: PathBuf| {
        let s = pool.any().clone();
        let path = join_remote(remote_dir, &rel);
        let slots = walk_slots.clone();
        listing.spawn(async move {
            let _slot = slots.acquire_owned().await;
            (rel, s.read_dir(&path).await)
        });
    };
    spawn_list(&mut listing, PathBuf::new());
    while let Some(r) = listing.join_next().await {
        let (rel, entries) = r?;
        let entries = match entries {
            Ok(e) => e,
            Err(e) => {
                stats.errors.push(format!("{}: {e:#}", join_remote(remote_dir, &rel)));
                continue;
            }
        };
        for e in entries {
            let child = rel.join(&e.name);
            if e.attrs.is_dir() {
                std::fs::create_dir_all(local_dir.join(&child))?;
                stats.dirs += 1;
                spawn_list(&mut listing, child);
            } else if e.attrs.is_symlink() {
                stats.skipped_links += 1;
            } else {
                files.push(RemoteFile { rel: child, attrs: e.attrs });
            }
        }
    }

    // Transfer: many files in flight.
    let slots = Arc::new(Semaphore::new(o.files.max(1)));
    let mut tasks = JoinSet::new();
    for f in files {
        let s = pool.any().clone();
        progress.gate().await?;
        let permit = slots.clone().acquire_owned().await?;
        let remote = join_remote(remote_dir, &f.rel);
        let local = local_dir.join(&f.rel);
        let (o, progress) = (o.clone(), progress.clone());
        tasks.spawn(async move {
            let _permit = permit;
            let r = get_one(&s, &remote, &local, &f.attrs, &o, &progress).await;
            r.map_err(|e| format!("{remote}: {e:#}"))
        });
        // Reap finished tasks as we go to keep memory flat.
        while let Some(r) = tasks.try_join_next() {
            tally(&mut stats, r?);
        }
    }
    while let Some(r) = tasks.join_next().await {
        tally(&mut stats, r?);
    }
    if progress.is_cancelled() {
        return Err(Cancelled.into());
    }
    Ok(stats)
}

fn tally(stats: &mut TreeStats, r: Result<u64, String>) {
    match r {
        Ok(n) => {
            stats.files += 1;
            stats.bytes += n;
        }
        Err(e) => stats.errors.push(e),
    }
}

/// One file of a tree: OPEN, then all READs and the CLOSE sent together.
async fn get_one(s: &Session, remote: &str, local: &Path, attrs: &Attrs, o: &Options, progress: &Progress) -> Result<u64> {
    progress.gate().await?;
    if let Some(shell) = s.shell() {
        let file = File::create(local).with_context(|| format!("creating {}", local.display()))?;
        let got = shell.get(remote, &file, progress).await?;
        drop(file);
        keep_attributes(local, attrs, o);
        progress.files.fetch_add(1, Ordering::Relaxed);
        return Ok(got);
    }
    let size = attrs.size.unwrap_or(0);
    let h = expect_handle(s.send_open(remote, SSH_FXF_READ, &Attrs::default())?.wait().await?)?;
    let file = File::create(local).with_context(|| format!("creating {}", local.display()))?;
    let chunk = chunk_for_read(s, o) as u64;
    let reached = if size <= chunk * o.requests as u64 {
        // Small file: every read plus the close in one round trip.
        let mut reads = Vec::new();
        let mut off = 0;
        while off < size.max(1) {
            let len = chunk.min(size.max(1) - off);
            reads.push((off, s.send_read(&h, off, len as u32)?));
            off += len;
        }
        let close = s.send_close(&h)?;
        let mut reached = 0;
        for (off, p) in reads {
            if let Some(data) = expect_data(p.wait().await?)? {
                file.write_all_at(&data, off)?;
                progress.add(data.len() as u64);
                reached = reached.max(off + data.len() as u64);
            }
        }
        expect_ok(close.wait().await?)?;
        // A tree copy works from the listing's snapshot (like rsync): a file
        // that grew meanwhile is copied up to its listed size.
        reached
    } else {
        let r = read_range(s, &h, &file, 0, u64::MAX, o, progress).await;
        let _ = s.close(&h).await;
        r?
    };
    file.set_len(reached)?;
    drop(file);
    keep_attributes(local, attrs, o);
    progress.files.fetch_add(1, Ordering::Relaxed);
    Ok(reached)
}

fn keep_attributes(local: &Path, attrs: &Attrs, o: &Options) {
    if o.preserve {
        set_local_times(local, attrs);
        if let Some(p) = attrs.permissions {
            let _ = std::fs::set_permissions(local, std::fs::Permissions::from_mode(p & 0o7777));
        }
    }
}

/// Upload a local directory tree into `remote_dir` (created if needed).
pub async fn put_tree(pool: &Pool, local_dir: &Path, remote_dir: &str, o: &Options, progress: &Arc<Progress>) -> Result<TreeStats> {
    let mut stats = TreeStats::default();
    let mut dirs = vec![PathBuf::new()];
    let mut files = Vec::new();
    let mut i = 0;
    while i < dirs.len() {
        let rel = dirs[i].clone();
        i += 1;
        let rd = match std::fs::read_dir(local_dir.join(&rel)) {
            Ok(rd) => rd,
            Err(e) => {
                stats.errors.push(format!("{}: {e}", local_dir.join(&rel).display()));
                continue;
            }
        };
        for entry in rd {
            let entry = entry?;
            let ft = entry.file_type()?;
            let child = rel.join(entry.file_name());
            if ft.is_dir() {
                dirs.push(child);
            } else if ft.is_symlink() {
                stats.skipped_links += 1;
            } else if ft.is_file() {
                files.push(child);
            }
        }
    }

    // Directories in order, all requests at once: the server handles them in
    // sequence, so parents exist before their children.
    let s0 = pool.session(0).clone();
    if let Some(shell) = s0.shell() {
        let paths: Vec<String> = dirs.iter().map(|rel| join_remote(remote_dir, rel)).collect();
        shell.mkdirs(&paths).await?;
        stats.dirs = dirs.len() as u64;
        dirs.clear();
    }
    let mut mkdirs = Vec::new();
    for rel in &dirs {
        let path = join_remote(remote_dir, rel);
        mkdirs.push((path.clone(), s0.send_mkdir(&path, &Attrs::default())?));
    }
    for (path, p) in mkdirs {
        if let Err(e) = expect_ok(p.wait().await?) {
            // "Failure" usually means it already exists.
            match s0.stat(&path).await {
                Ok(a) if a.is_dir() => {}
                _ => bail!("mkdir {path}: {e:#}"),
            }
        }
        stats.dirs += 1;
    }
    stats.dirs = stats.dirs.saturating_sub(1); // the root itself

    let slots = Arc::new(Semaphore::new(o.files.max(1)));
    let mut tasks = JoinSet::new();
    for rel in files {
        let s = pool.any().clone();
        progress.gate().await?;
        let permit = slots.clone().acquire_owned().await?;
        let local = local_dir.join(&rel);
        let remote = join_remote(remote_dir, &rel);
        let (o, progress) = (o.clone(), progress.clone());
        tasks.spawn(async move {
            let _permit = permit;
            put_one(&s, &local, &remote, &o, &progress).await.map_err(|e| format!("{}: {e:#}", local.display()))
        });
        while let Some(r) = tasks.try_join_next() {
            tally(&mut stats, r?);
        }
    }
    while let Some(r) = tasks.join_next().await {
        tally(&mut stats, r?);
    }
    if progress.is_cancelled() {
        return Err(Cancelled.into());
    }
    Ok(stats)
}

/// One file of a tree: OPEN, then all WRITEs, CLOSE and SETSTAT sent together.
async fn put_one(s: &Session, local: &Path, remote: &str, o: &Options, progress: &Progress) -> Result<u64> {
    progress.gate().await?;
    let file = File::open(local)?;
    let meta = file.metadata()?;
    let size = meta.len();
    if let Some(shell) = s.shell() {
        shell.put(&file, size, meta.permissions().mode(), mtime_of(&meta, o), remote, progress).await?;
        progress.files.fetch_add(1, Ordering::Relaxed);
        return Ok(size);
    }
    let mode = Attrs { permissions: Some(meta.permissions().mode() & 0o7777), ..Default::default() };
    let h = expect_handle(s.send_open(remote, SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC, &mode)?.wait().await?)?;
    let chunk = chunk_for_write(s, o) as u64;
    if size > chunk * o.requests as u64 {
        let r = write_range(s, &h, &file, 0, size, o, progress).await;
        let c = s.close(&h).await;
        r.and(c)?;
    } else {
        let mut writes = Vec::new();
        let mut buf = vec![0u8; chunk as usize];
        let mut off = 0;
        while off < size {
            let len = chunk.min(size - off) as usize;
            file.read_exact_at(&mut buf[..len], off)?;
            writes.push((len as u64, s.send_write(&h, off, &buf[..len])?));
            off += len as u64;
        }
        let close = s.send_close(&h)?;
        for (len, p) in writes {
            expect_ok(p.wait().await?)?;
            progress.add(len);
        }
        expect_ok(close.wait().await?)?;
    }
    if o.preserve {
        let _ = s.send_setstat(remote, &times_of(&meta))?.wait().await;
    }
    progress.files.fetch_add(1, Ordering::Relaxed);
    Ok(size)
}

// ---- helpers -----------------------------------------------------------------

/// Join a relative local path onto a remote directory with `/`.
pub fn join_remote(dir: &str, rel: &Path) -> String {
    let mut out = dir.trim_end_matches('/').to_owned();
    if out.is_empty() && dir.starts_with('/') {
        out.push('/');
    }
    for c in rel.components() {
        if !out.is_empty() && !out.ends_with('/') {
            out.push('/');
        }
        out.push_str(&c.as_os_str().to_string_lossy());
    }
    if out.is_empty() { ".".into() } else { out }
}

fn times_of(meta: &std::fs::Metadata) -> Attrs {
    let secs = |t: std::io::Result<SystemTime>| t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as u32);
    Attrs { atime: secs(meta.accessed()).or(Some(0)), mtime: secs(meta.modified()), ..Default::default() }
}

/// The time an upload keeps.
fn mtime_of(meta: &std::fs::Metadata, o: &Options) -> Option<u32> {
    o.preserve.then(|| times_of(meta).mtime).flatten()
}

fn set_local_times(path: &Path, attrs: &Attrs) {
    if let Some(m) = attrs.mtime
        && let Ok(f) = File::options().write(true).open(path)
    {
        let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(m as u64));
    }
}

/// True for errors that mean "does not exist".
pub fn is_not_found(e: &anyhow::Error) -> bool {
    e.downcast_ref::<crate::sftp::StatusError>().is_some_and(|s| s.code == StatusCode::NoSuchFile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_aligned() {
        assert_eq!(split(100, 3, 10), vec![(0, 40), (40, 80), (80, 100)]);
        assert_eq!(split(0, 4, 10), vec![(0, 0)]);
        assert_eq!(split(5, 4, 4096), vec![(0, 5)]);
    }

    #[test]
    fn channel_count() {
        assert_eq!(channels_for(1 << 20, 4, 4), 1);
        assert_eq!(channels_for(64 << 20, 4, 4), 4);
        assert_eq!(channels_for(32 << 20, 4, 4), 2);
        assert_eq!(channels_for(1 << 30, 8, 2), 2);
    }

    #[test]
    fn remote_join() {
        assert_eq!(join_remote("/srv/data/", Path::new("a/b.txt")), "/srv/data/a/b.txt");
        assert_eq!(join_remote("/", Path::new("etc")), "/etc");
        assert_eq!(join_remote("rel", Path::new("")), "rel");
        assert_eq!(join_remote("", Path::new("x")), "x");
    }
}
