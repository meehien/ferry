//! File and tree transfers over SFTP, or scp where the server has no SFTP.
//!
//! Throughput comes from keeping the pipe full: every transfer keeps up to
//! `requests` READ/WRITE requests in flight. An SSH channel is capped by its
//! flow-control window (OpenSSH: 2 MiB), a TCP connection by the server's
//! socket buffers (Linux: 4 MiB) and by one CPU core at each end. So the blocks
//! of a large file go over several channels and several connections; each takes
//! the next block when it has room.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::future::Future;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use tokio::sync::{Semaphore, watch};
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
    /// TCP connections used for one large file, where the login needs no
    /// question. The transfer starts on the first; the others join in.
    pub connections: usize,
    /// Files transferred at once in a tree transfer.
    pub files: usize,
    /// Keep modification times (and permissions for new files).
    pub preserve: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { requests: 64, chunk: None, channels: 4, connections: 4, files: 32, preserve: true }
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

/// Several sessions to one host, sharing its ControlMaster connection, and
/// further connections for large files.
#[derive(Clone)]
pub struct Pool {
    pub master: Master,
    sessions: Vec<Session>,
    next: Arc<AtomicUsize>,
    helpers: Arc<Mutex<HashMap<usize, watch::Receiver<Helper>>>>,
}

/// A further connection: None while it logs in, Some(None) if it can't.
type Helper = Option<Option<Session>>;

/// What a further connection must find, or it does not lead to the same file:
/// a host name can stand for several computers.
#[derive(Clone, Copy)]
pub(crate) enum SameFile {
    /// The file being downloaded.
    Unchanged { size: u64, mtime: Option<u32> },
    /// The file being uploaded, emptied at this time.
    WrittenSince(Option<u32>),
}

impl SameFile {
    fn is(self, a: &Attrs) -> bool {
        match self {
            SameFile::Unchanged { size, mtime } => mtime.is_some() && a.mtime == mtime && a.size == Some(size),
            SameFile::WrittenSince(t) => t.is_some() && a.mtime >= t,
        }
    }
}

impl Pool {
    /// Open `n` SFTP channels (the first one also logs in if needed).
    pub async fn open(master: Master, n: usize) -> Result<Self> {
        let first = Session::open(&master).await?;
        // A shell session starts a channel for each file by itself.
        let n = if first.shell().is_some() { 1 } else { n };
        let mut sessions = vec![first];
        let mut more = JoinSet::new();
        for _ in 1..n.max(1) {
            let m = master.clone();
            more.spawn(async move { Session::open(&m).await });
        }
        while let Some(s) = more.join_next().await {
            sessions.push(s??);
        }
        Ok(Self { master, sessions, next: Default::default(), helpers: Default::default() })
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

    /// The session on connection `slot` (1, 2…), logging in at the first call.
    /// The login goes on when the caller stops waiting: the next file has it.
    fn connection(&self, slot: usize) -> watch::Receiver<Helper> {
        let mut helpers = self.helpers.lock().unwrap();
        if let Some(h) = helpers.get(&slot) {
            return h.clone();
        }
        let (tx, rx) = watch::channel(None);
        helpers.insert(slot, rx.clone());
        drop(helpers);
        // One tries first: a server that wants a password again sees one failed login, not three.
        let before = (slot > 1).then(|| self.connection(1));
        let master = self.master.clone();
        tokio::spawn(async move {
            let go = match before {
                Some(mut b) => b.wait_for(|h| h.is_some()).await.is_ok_and(|h| matches!(*h, Some(Some(_)))),
                None => true,
            };
            tx.send_replace(Some(if go { master.open_helper(slot).await } else { None }));
        });
        rx
    }

    /// Further connections that are logged in.
    pub fn helpers(&self) -> usize {
        self.helpers.lock().unwrap().values().filter(|h| matches!(*h.borrow(), Some(Some(_)))).count()
    }

    /// Connection `slot`, if it can log in without a question and leads to the same file.
    pub(crate) async fn helper(&self, slot: usize, remote: &str, same: SameFile) -> Option<Session> {
        let s = self.connection(slot).wait_for(|h| h.is_some()).await.ok()?.clone()??;
        s.stat(remote).await.is_ok_and(|a| same.is(&a)).then_some(s)
    }
}

fn chunk_for_read(s: &Session, o: &Options) -> u32 {
    o.chunk.unwrap_or(u32::MAX).min(s.max_read()).max(4096)
}

fn chunk_for_write(s: &Session, o: &Options) -> u32 {
    o.chunk.unwrap_or(u32::MAX).min(s.max_write()).max(4096)
}

/// Requests in flight per channel: more than a connection's window holds, and
/// little enough that a slow connection does not keep the last blocks long.
const MAX_IN_FLIGHT: u64 = 8 << 20;

fn window_for(chunk: u64, o: &Options) -> usize {
    o.requests.min((MAX_IN_FLIGHT / chunk) as usize).max(1)
}

/// Further connections log in for files from this size on.
const MIN_FOR_CONNECTIONS: u64 = 64 << 20;

fn connections_for(size: u64, o: &Options) -> usize {
    if size >= MIN_FOR_CONNECTIONS { o.connections.max(1) } else { 1 }
}

/// Below this size per extra channel, splitting a file isn't worth it.
const MIN_BYTES_PER_CHANNEL: u64 = 16 << 20;

/// The blocks of a file, taken by whichever channel has room for the next.
struct Blocks {
    next: AtomicU64,
    /// Lowered when the file turns out to be shorter.
    end: AtomicU64,
    chunk: u64,
    /// Nothing is left for a channel that starts now.
    taken: watch::Sender<bool>,
}

impl Blocks {
    fn new(size: u64, chunk: u64) -> Arc<Blocks> {
        Arc::new(Blocks { next: AtomicU64::new(0), end: AtomicU64::new(size), chunk, taken: watch::Sender::new(false) })
    }

    fn take(&self) -> Option<(u64, u64)> {
        let at = self.next.fetch_add(self.chunk, Ordering::Relaxed);
        let end = self.end.load(Ordering::Relaxed);
        if at >= end {
            self.taken.send_if_modified(|t| !std::mem::replace(t, true));
            return None;
        }
        Some((at, self.chunk.min(end - at)))
    }

    fn end_at(&self, at: u64) {
        self.end.fetch_min(at, Ordering::Relaxed);
    }

    fn end(&self) -> u64 {
        self.end.load(Ordering::Relaxed)
    }
}

/// Run `work` on the pool's channels and on further connections, until every
/// block is moved. `own`: these channels only.
async fn on_all<F>(pool: &Pool, own: Vec<Session>, remote: &str, same: SameFile, blocks: &Arc<Blocks>, o: &Options, work: impl Fn(Session, bool) -> F) -> Result<()>
where
    F: Future<Output = Result<()>> + Send + 'static,
{
    let mut tasks = JoinSet::new();
    for s in own {
        tasks.spawn(work(s, false));
    }
    // Resolves to the session or to nothing; its work starts below.
    let mut helpers = JoinSet::new();
    for slot in 1..connections_for(blocks.end(), o) {
        let (pool, remote, blocks) = (pool.clone(), remote.to_owned(), blocks.clone());
        helpers.spawn(async move {
            let mut taken = blocks.taken.subscribe();
            tokio::select! {
                s = pool.helper(slot, &remote, same) => s,
                _ = taken.wait_for(|t| *t) => None,
            }
        });
    }
    loop {
        tokio::select! {
            Some(h) = helpers.join_next() => {
                if let Some(s) = h? {
                    tasks.spawn(work(s, true));
                }
            }
            Some(r) = tasks.join_next() => r??,
            else => return Ok(()),
        }
    }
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
        let connections = connections_for(size, o);
        let got = if connections > 1 && shell.has_ranges() {
            let file = Arc::new(file);
            let got = crate::ranges::get(pool, shell, remote, file.clone(), &attrs, connections, progress).await?;
            file.set_len(got)?;
            got
        } else {
            shell.get(remote, &file, progress).await?
        };
        if o.preserve {
            set_local_times(local, &attrs);
        }
        progress.files.fetch_add(1, Ordering::Relaxed);
        return Ok(got);
    }
    file.set_len(size)?;
    let file = Arc::new(file);

    let n = channels_for(size, o.channels, pool.len());
    let got = read_file(pool, (0..n).map(|i| pool.session(i).clone()).collect(), remote, &attrs, &file, o, progress).await?;
    if got < size {
        // The file shrank while we read it.
        file.set_len(got)?;
    }
    if o.preserve {
        set_local_times(local, &attrs);
    }
    progress.files.fetch_add(1, Ordering::Relaxed);
    Ok(got)
}

/// Read a file of a known size; returns where it really ended.
async fn read_file(pool: &Pool, own: Vec<Session>, remote: &str, attrs: &Attrs, file: &Arc<File>, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    let size = attrs.size.unwrap_or(0);
    let blocks = Blocks::new(size, chunk_for_read(&own[0], o) as u64);
    let same = SameFile::Unchanged { size, mtime: attrs.mtime };
    on_all(pool, own, remote, same, &blocks, o, |s, helper| {
        let (path, file, blocks, o, progress) = (remote.to_owned(), file.clone(), blocks.clone(), o.clone(), progress.clone());
        async move {
            let h = match s.open_file(&path, SSH_FXF_READ, &Attrs::default()).await {
                Ok(h) => h,
                Err(_) if helper => return Ok(()),
                Err(e) => return Err(e),
            };
            let r = read_blocks(&s, &h, &file, &blocks, &o, &progress).await;
            let _ = s.close(&h).await;
            r
        }
    })
    .await?;
    Ok(blocks.end())
}

/// Read blocks into `file` until none is left, keeping several in flight.
async fn read_blocks(s: &Session, h: &Handle, file: &File, blocks: &Blocks, o: &Options, progress: &Progress) -> Result<()> {
    let window = window_for(blocks.chunk, o);
    let mut inflight: VecDeque<(u64, u64, Pending)> = VecDeque::with_capacity(window);
    loop {
        progress.gate().await?;
        while inflight.len() < window
            && let Some((at, len)) = blocks.take()
        {
            inflight.push_back((at, len, s.send_read(h, at, len as u32)?));
        }
        let Some((off, len, p)) = inflight.pop_front() else { return Ok(()) };
        match expect_data(p.wait().await?, len)? {
            Some(data) => {
                file.write_all_at(&data, off)?;
                let got = data.len() as u64;
                progress.add(got);
                if got < len {
                    // Short read: ask for the rest (rare once chunk <= server max).
                    let rest = s.send_read(h, off + got, (len - got) as u32)?;
                    inflight.push_front((off + got, len - got, rest));
                }
            }
            // The end of the file: stop asking past this point.
            None => blocks.end_at(off),
        }
    }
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
        let (mode, mtime, connections) = (meta.permissions().mode(), mtime_of(&meta, o), connections_for(size, o));
        let attrs = Attrs { size: Some(size), permissions: Some(mode), mtime, ..Default::default() };
        if connections > 1 && shell.has_ranges() {
            crate::ranges::put(pool, shell, file, &attrs, remote, connections, progress).await?;
        } else {
            shell.put(&file, size, mode, mtime, remote, progress).await?;
        }
        progress.files.fetch_add(1, Ordering::Relaxed);
        return Ok(size);
    }
    let mode = Attrs { permissions: Some(meta.permissions().mode() & 0o7777), ..Default::default() };
    // Create/truncate once, then every channel writes blocks of it.
    let h = s0.open_file(remote, SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC, &mode).await?;
    let n = channels_for(size, o.channels, pool.len());
    write_file(pool, ((0..n).map(|i| pool.session(i).clone()).collect(), h), remote, &file, size, o, progress).await?;
    if o.preserve {
        let _ = s0.send_setstat(remote, &times_of(&meta))?.wait().await;
    }
    progress.files.fetch_add(1, Ordering::Relaxed);
    Ok(size)
}

/// Write a file that the first of these channels has just created.
async fn write_file(pool: &Pool, (own, first): (Vec<Session>, Handle), remote: &str, file: &Arc<File>, size: u64, o: &Options, progress: &Arc<Progress>) -> Result<()> {
    let blocks = Blocks::new(size, chunk_for_write(&own[0], o) as u64);
    let same = SameFile::WrittenSince(match connections_for(size, o) {
        1 => None,
        _ => own[0].stat(remote).await?.mtime,
    });
    let first = Mutex::new(Some(first));
    on_all(pool, own, remote, same, &blocks, o, |s, helper| {
        let (path, file, blocks, o, progress) = (remote.to_owned(), file.clone(), blocks.clone(), o.clone(), progress.clone());
        // The handle belongs to the first channel, which comes first.
        let first = first.lock().unwrap().take();
        async move {
            let h = match first {
                Some(h) => h,
                None => match s.open_file(&path, SSH_FXF_WRITE, &Attrs::default()).await {
                    Ok(h) => h,
                    Err(_) if helper => return Ok(()),
                    Err(e) => return Err(e),
                },
            };
            let r = write_blocks(&s, &h, &file, &blocks, &o, &progress).await;
            let c = s.close(&h).await;
            r.and(c)
        }
    })
    .await
}

async fn write_blocks(s: &Session, h: &Handle, file: &File, blocks: &Blocks, o: &Options, progress: &Progress) -> Result<()> {
    let window = window_for(blocks.chunk, o);
    let mut inflight: VecDeque<(u64, Pending)> = VecDeque::with_capacity(window);
    let mut buf = vec![0u8; blocks.chunk as usize];
    loop {
        progress.gate().await?;
        while inflight.len() < window
            && let Some((at, len)) = blocks.take()
        {
            let data = &mut buf[..len as usize];
            file.read_exact_at(data, at)?;
            inflight.push_back((len, s.send_write(h, at, data)?));
        }
        let Some((len, p)) = inflight.pop_front() else { return Ok(()) };
        expect_ok(p.wait().await?)?;
        progress.add(len);
    }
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
        let (pool, o, progress) = (pool.clone(), o.clone(), progress.clone());
        tasks.spawn(async move {
            let _permit = permit;
            let r = get_one(&pool, &s, &remote, &local, &f.attrs, &o, &progress).await;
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
async fn get_one(pool: &Pool, s: &Session, remote: &str, local: &Path, attrs: &Attrs, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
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
    let chunk = chunk_for_read(s, o) as u64;
    let reached = if size <= chunk * window_for(chunk, o) as u64 {
        let h = expect_handle(s.send_open(remote, SSH_FXF_READ, &Attrs::default())?.wait().await?)?;
        let file = File::create(local).with_context(|| format!("creating {}", local.display()))?;
        // Small file: every read plus the close in one round trip.
        let mut reads = Vec::new();
        let mut off = 0;
        while off < size.max(1) {
            let len = chunk.min(size.max(1) - off);
            reads.push((off, len, s.send_read(&h, off, len as u32)?));
            off += len;
        }
        let close = s.send_close(&h)?;
        let (mut reached, mut got) = (0, 0);
        for (off, len, p) in reads {
            if let Some(data) = expect_data(p.wait().await?, len)? {
                got += data.len() as u64;
                file.write_all_at(&data, off)?;
                progress.add(data.len() as u64);
                reached = reached.max(off + data.len() as u64);
            }
        }
        expect_ok(close.wait().await?)?;
        if got < size {
            // The server sent less than asked, or the file shrank: read it
            // with a request for each missing part, up to its real end.
            progress.bytes.fetch_sub(got, Ordering::Relaxed);
            let file = Arc::new(file);
            reached = read_file(pool, vec![s.clone()], remote, attrs, &file, o, progress).await?;
            file.set_len(reached)?;
        } else {
            file.set_len(reached)?;
        }
        // A tree copy works from the listing's snapshot (like rsync): a file
        // that grew meanwhile is copied up to its listed size.
        reached
    } else {
        let file = Arc::new(File::create(local).with_context(|| format!("creating {}", local.display()))?);
        let reached = read_file(pool, vec![s.clone()], remote, attrs, &file, o, progress).await?;
        file.set_len(reached)?;
        reached
    };
    keep_attributes(local, attrs, o);
    progress.files.fetch_add(1, Ordering::Relaxed);
    Ok(reached)
}

fn keep_attributes(local: &Path, attrs: &Attrs, o: &Options) {
    if o.preserve {
        set_local_times(local, attrs);
        // Without set-user-ID and the like: a server does not decide that here.
        if let Some(p) = attrs.permissions {
            let _ = std::fs::set_permissions(local, std::fs::Permissions::from_mode(p & 0o777));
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
        let (pool, o, progress) = (pool.clone(), o.clone(), progress.clone());
        tasks.spawn(async move {
            let _permit = permit;
            put_one(&pool, &s, &local, &remote, &o, &progress).await.map_err(|e| format!("{}: {e:#}", local.display()))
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
async fn put_one(pool: &Pool, s: &Session, local: &Path, remote: &str, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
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
    if size > chunk * window_for(chunk, o) as u64 {
        write_file(pool, (vec![s.clone()], h), remote, &Arc::new(file), size, o, progress).await?;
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
    fn blocks_of_a_file() {
        let b = Blocks::new(25, 10);
        assert_eq!([b.take(), b.take(), b.take()], [Some((0, 10)), Some((10, 10)), Some((20, 5))]);
        assert!(!*b.taken.borrow());
        assert!(b.take().is_none() && *b.taken.borrow());
        // It was shorter.
        let b = Blocks::new(100, 10);
        b.take();
        b.end_at(10);
        b.end_at(20);
        assert!(b.take().is_none());
        assert_eq!(b.end(), 10);
        assert!(Blocks::new(0, 10).take().is_none());
    }

    #[test]
    fn the_same_file() {
        let a = |size, mtime| Attrs { size: Some(size), mtime, ..Default::default() };
        let get = SameFile::Unchanged { size: 5, mtime: Some(7) };
        assert!(get.is(&a(5, Some(7))) && !get.is(&a(5, Some(8))) && !get.is(&a(4, Some(7))));
        assert!(!SameFile::Unchanged { size: 5, mtime: None }.is(&a(5, None)), "it can't tell");
        let put = SameFile::WrittenSince(Some(7));
        assert!(put.is(&a(1, Some(7))) && put.is(&a(0, Some(9))) && !put.is(&a(5, Some(6))) && !put.is(&a(5, None)));
        assert!(!SameFile::WrittenSince(None).is(&a(5, Some(6))));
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
