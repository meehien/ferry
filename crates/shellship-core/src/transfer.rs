//! File and tree transfers over SFTP, or scp where the server has no SFTP.
//!
//! Throughput comes from keeping the pipe full: every transfer keeps up to
//! `requests` READ/WRITE requests in flight. An SSH channel is capped by its
//! flow-control window (OpenSSH: 2 MiB), a TCP connection by the server's
//! socket buffers (Linux: 4 MiB) and by one CPU core at each end. So the blocks
//! of a large file go over several channels and several connections; each takes
//! the next block when it has room.
//!
//! A file is written under a temporary name first (see [`crate::place`]), and
//! a large one goes on where an earlier transfer broke off (see [`crate::parts`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;

use crate::links::{self, Link};
use crate::log::{Level, log};
use crate::os::{FileExt, MetadataExt};
use crate::parts::{self, Left, Ranges, Record, Source};
use crate::place::{LocalFile, TempName};
use crate::rules::{Replace, Rules};
use crate::sftp::proto::{SSH_FXF_CREAT, SSH_FXF_EXCL, SSH_FXF_READ, SSH_FXF_TRUNC, SSH_FXF_WRITE};
use crate::sftp::{Attrs, DirEntry, Handle, Pending, Session, SessionEnded, StatusCode, StatusError, expect_data, expect_handle, expect_ok};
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
    /// Write under a temporary name and rename the complete file. Needed to go
    /// on with a transfer that broke off.
    pub temporary: bool,
    /// Files of a tree that an earlier try has finished.
    pub finished: Option<Arc<Finished>>,
    /// What is left out, and what the copies get.
    pub rules: Arc<Rules>,
    /// Links in a downloaded folder may lead anywhere. Only for a private
    /// folder, from where they go to another server.
    pub any_link: bool,
}

/// The files that transfers have finished, by the path of each source.
#[derive(Debug, Default)]
pub struct Finished(Mutex<HashMap<String, Copied>>);

#[derive(Debug)]
struct Copied {
    /// The source as it was then.
    size: u64,
    mtime: Option<u32>,
    from: PathBuf,
    to: PathBuf,
    checked: bool,
}

impl Finished {
    pub(crate) fn add(&self, from: &Path, size: u64, mtime: Option<u32>, to: &Path) {
        let copied = Copied { size, mtime, from: from.into(), to: to.into(), checked: false };
        self.0.lock().unwrap().insert(from.to_string_lossy().into(), copied);
    }

    pub(crate) fn has(&self, path: &str, size: u64, mtime: Option<u32>) -> bool {
        mtime.is_some() && self.0.lock().unwrap().get(path).is_some_and(|c| (c.size, c.mtime) == (size, mtime))
    }

    fn is_empty(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }

    /// The copies that were not compared with their sources yet: the name of
    /// each here, its source and the copy.
    pub(crate) fn unchecked(&self) -> Vec<(String, PathBuf, PathBuf)> {
        self.0.lock().unwrap().iter().filter(|(_, c)| !c.checked).map(|(k, c)| (k.clone(), c.from.clone(), c.to.clone())).collect()
    }

    /// One that is not `good` has to be copied again.
    pub(crate) fn checked(&self, name: &str, good: bool) {
        let mut all = self.0.lock().unwrap();
        if !good {
            all.remove(name);
        } else if let Some(c) = all.get_mut(name) {
            c.checked = true;
        }
    }
}

impl Default for Options {
    fn default() -> Self {
        Self { requests: 64, chunk: None, channels: 4, connections: 4, files: 32, preserve: true, temporary: true, finished: None, rules: Arc::default(), any_link: false }
    }
}

/// Live counters, readable from another task/thread, and the controls a
/// queue needs: pause/resume (requests stop being issued; the connection
/// stays open) and cancel (the transfer fails with [`Cancelled`]).
#[derive(Debug, Default)]
pub struct Progress {
    pub bytes: AtomicU64,
    /// Bytes that were there from an earlier try.
    pub skipped: AtomicU64,
    pub files: AtomicU64,
    /// The next try has less to do than this one had.
    kept: AtomicBool,
    /// The copies are being compared with their sources.
    pub checking: AtomicBool,
    paused: AtomicBool,
    cancelled: AtomicBool,
    leaving: AtomicBool,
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

    /// These need no transfer any more.
    pub fn skip(&self, n: u64) {
        self.skipped.fetch_add(n, Ordering::Relaxed);
    }

    /// Something is complete, or was put aside for the next try.
    pub fn keep(&self) {
        self.kept.store(true, Ordering::Relaxed);
    }

    pub fn has_kept(&self) -> bool {
        self.kept.load(Ordering::Relaxed)
    }

    /// A file is complete.
    pub(crate) fn finished_one(&self) {
        self.files.fetch_add(1, Ordering::Relaxed);
        self.keep();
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

    /// ShellShip ends: break off like a lost connection, so that a later transfer
    /// can go on with what is there.
    pub fn leave(&self) {
        self.leaving.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }

    pub fn is_leaving(&self) -> bool {
        self.leaving.load(Ordering::SeqCst)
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

    /// Wait until it is cancelled.
    pub async fn stopped(&self) {
        loop {
            let woken = self.wake.notified();
            if self.is_cancelled() {
                return;
            }
            woken.await;
        }
    }

    /// Wait here while paused; fail once cancelled. Transfers call it before
    /// each batch of requests.
    pub async fn gate(&self) -> Result<()> {
        loop {
            if self.is_cancelled() {
                return Err(Cancelled.into());
            }
            if self.is_leaving() {
                return Err(SessionEnded::new("ShellShip was closed".into()).into());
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
            if self.is_paused() && !self.is_cancelled() && !self.is_leaving() {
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
    /// The number of the login's user, once a file of it was seen.
    uid: Arc<OnceLock<u32>>,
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
        Ok(Self { master, sessions, next: Default::default(), helpers: Default::default(), uid: Default::default() })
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

    /// The connection is gone.
    pub(crate) fn is_closed(&self) -> bool {
        self.sessions.iter().any(Session::is_closed)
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
        // One that was lost is opened again.
        if let Some(h) = helpers.get(&slot).filter(|h| !matches!(&*h.borrow(), Some(Some(s)) if s.is_closed())) {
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

/// Bytes in flight per channel: what the receiver takes before it has to say that there is room again. More only waits in
/// memory here, which makes a fast copy slower. The window of ours is [`WINDOW`](crate::native::WINDOW), and OpenSSH's is 2 MiB.
const MAX_DOWN: u64 = crate::native::WINDOW as u64;
const MAX_UP: u64 = 2 << 20;

fn window_for(chunk: u64, most: u64, o: &Options) -> usize {
    o.requests.min((most / chunk) as usize).max(1)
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
    /// What nobody has taken, the first part last.
    todo: Mutex<Vec<(u64, u64)>>,
    size: u64,
    /// Lowered when the file turns out to be shorter.
    end: AtomicU64,
    chunk: u64,
    /// Nothing is left for a channel that starts now.
    taken: watch::Sender<bool>,
    record: Option<Arc<Record>>,
}

impl Blocks {
    /// Those that the record does not have yet.
    fn new(size: u64, chunk: u64, record: Option<Arc<Record>>) -> Arc<Blocks> {
        let mut todo = record.as_ref().map_or_else(Ranges::default, |r| r.done()).missing(size);
        todo.reverse();
        Arc::new(Blocks { todo: Mutex::new(todo), size, end: AtomicU64::new(size), chunk, taken: watch::Sender::new(false), record })
    }

    fn take(&self) -> Option<(u64, u64)> {
        let mut todo = self.todo.lock().unwrap();
        while let Some((start, stop)) = todo.last_mut() {
            let (at, stop) = (*start, (*stop).min(self.end()));
            if at >= stop {
                todo.pop();
                continue;
            }
            let len = self.chunk.min(stop - at);
            *start += len;
            return Some((at, len));
        }
        self.taken.send_if_modified(|t| !std::mem::replace(t, true));
        None
    }

    /// This part is written.
    fn wrote(&self, at: u64, len: u64) {
        if let Some(r) = &self.record {
            r.add(at, len);
        }
    }

    /// These were taken, and the one who had them can't move them.
    fn give_back(&self, blocks: impl Iterator<Item = (u64, u64)>) {
        self.todo.lock().unwrap().extend(blocks.map(|(at, len)| (at, at + len)));
        self.taken.send_replace(false);
    }

    /// Nobody has these yet.
    fn are_left(&self) -> bool {
        let end = self.end();
        self.todo.lock().unwrap().iter().any(|(at, stop)| *at < (*stop).min(end))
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
    let first = own[0].clone();
    let start = |tasks: &mut JoinSet<_>, s, helper| {
        let work = work(s, helper);
        tasks.spawn(async move { (helper, work.await) });
    };
    for s in own {
        start(&mut tasks, s, false);
    }
    // Resolves to the session or to nothing; its work starts below.
    let mut helpers = JoinSet::new();
    for slot in 1..connections_for(blocks.size, o) {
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
                    start(&mut tasks, s, true);
                }
            }
            Some(r) = tasks.join_next() => {
                let (helper, r) = r?;
                let Err(e) = r else { continue };
                if helper && has_lost(&e) && !pool.is_closed() {
                    log(Level::Detail, &pool.master.label(), || format!("Lost a further connection: {e:#}"));
                    // The others may have ended already, with nothing left to take.
                    if blocks.are_left() {
                        start(&mut tasks, first.clone(), false);
                    }
                    continue;
                }
                // The others let go of the file before anything else happens to it.
                tasks.shutdown().await;
                return Err(e);
            }
            else => return Ok(()),
        }
    }
}

fn channels_for(size: u64, wanted: usize, available: usize) -> usize {
    let by_size = (size / MIN_BYTES_PER_CHANNEL).max(1) as usize;
    wanted.min(available).min(by_size).max(1)
}

// ---- download ----------------------------------------------------------------

/// A file here for a download, and its record when it is a large one.
struct Download {
    local: LocalFile,
    record: Option<Arc<Record>>,
}

impl Download {
    fn new(pool: &Pool, remote: &str, target: &Path, attrs: &Attrs, o: &Options, progress: &Progress) -> Result<Download> {
        let size = attrs.size.unwrap_or(0);
        let record = attrs.mtime.filter(|_| o.temporary && size >= parts::MIN_SIZE).and_then(|t| {
            let key = format!("down\0{}\0{remote}\0{}", server_id(&pool.master), target.display());
            Record::open(&key, Source { size, mtime: (t as i64, 0) })
        });
        let Some((record, left)) = record else { return Ok(Download { local: LocalFile::create(target, o.temporary, mode_of(attrs))?, record: None }) };
        match left {
            Left::Part { temp, done, .. } => match LocalFile::go_on(target, Path::new(&temp), done.end()) {
                Some(local) => {
                    progress.skip(done.total());
                    record.start(&temp, done)?;
                    return Ok(Download { local, record: Some(Arc::new(record)) });
                }
                None => remove_part(Path::new(&temp)),
            },
            Left::Stale { temp } => remove_part(Path::new(&temp)),
            Left::Nothing => {}
        }
        let mut local = LocalFile::create(target, true, mode_of(attrs))?;
        // A name that is not text can't be found again.
        let temp = local.path().to_str().filter(|_| local.is_temporary()).map(String::from);
        let started = temp.is_some_and(|t| record.start(&t, Ranges::default()).is_ok());
        if !started {
            record.remove();
        }
        local.keep(started);
        Ok(Download { local, record: started.then(|| Arc::new(record)) })
    }

    /// `result`: of writing the file. It gets its name, or what is there of it
    /// waits for the next try, or it goes away.
    async fn finish<T>(self, result: Result<T>, progress: &Arc<Progress>) -> Result<T> {
        let Download { mut local, record } = self;
        let e = match result {
            Ok(v) => {
                let r = tokio::task::spawn_blocking(move || {
                    let r = local.finish();
                    // Also after an error: its cause is not the connection.
                    if let Some(r) = record {
                        r.remove();
                    }
                    r
                });
                return r.await?.map(|()| v);
            }
            Err(e) => e,
        };
        if let Some(r) = record {
            if broke_off(&e) {
                let (file, progress) = (local.file.clone(), progress.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    save_local(&r, &r.done(), &file);
                    if r.has_gained() {
                        progress.keep();
                    }
                    r.close();
                }).await;
                return Err(e);
            }
            r.remove();
        }
        local.keep(false);
        if is_cancelled(&e) {
            local.discard();
        }
        Err(e)
    }
}

/// Only a temporary file of ours.
fn remove_part(temp: &Path) {
    if temp.to_string_lossy().ends_with(crate::place::SUFFIX) {
        let _ = std::fs::remove_file(temp);
    }
}

fn save_local(record: &Record, done: &Ranges, file: &File) {
    if file.sync_data().is_ok() {
        record.save(done);
    }
}

/// When it is time: make sure that what was written survives a crash.
pub(crate) fn checkpoint(record: Option<&Arc<Record>>, file: &Arc<File>) {
    if let Some(r) = record
        && let Some(done) = r.due()
    {
        let (r, file) = (r.clone(), file.clone());
        tokio::task::spawn_blocking(move || save_local(&r, &done, &file));
    }
}

/// The connection ended, or the program did. Otherwise the same would happen again.
pub fn broke_off(e: &anyhow::Error) -> bool {
    !e.chain().any(|c| c.is::<Cancelled>() || c.is::<StatusError>() || (c.is::<std::io::Error>() && !is_lost(c)))
}

/// Does this error say that the connection ended?
pub fn has_lost(e: &anyhow::Error) -> bool {
    e.chain().any(is_lost)
}

fn is_lost(cause: &(dyn std::error::Error + 'static)) -> bool {
    use std::io::ErrorKind::*;
    cause.is::<SessionEnded>() || cause.downcast_ref::<std::io::Error>().is_some_and(|e| {
        matches!(e.kind(), BrokenPipe | UnexpectedEof | ConnectionReset | ConnectionAborted | NotConnected | TimedOut | HostUnreachable | NetworkUnreachable)
    })
}

/// Which server a record is about.
fn server_id(m: &Master) -> String {
    let t = m.target();
    format!("{}@{}:{}", t.user.as_deref().unwrap_or(""), t.host, t.port.map(|p| p.to_string()).unwrap_or_default())
}

/// Download one remote file. Returns its size.
pub async fn get_file(pool: &Pool, remote: &str, local: &Path, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    let s0 = pool.session(0).clone();
    let attrs = s0.stat(remote).await?;
    if attrs.is_dir() {
        bail!("{remote} is a directory");
    }
    let size = attrs.size.unwrap_or(0);
    if stays(local, &attrs, o) {
        progress.skip(size);
        return Ok(size);
    }
    let connections = connections_for(size, o);
    // scp can't go on in the middle of a file.
    let ranges = s0.shell().filter(|s| size >= parts::MIN_SIZE && s.has_ranges());
    let down = if s0.shell().is_some() && ranges.is_none() {
        Download { local: LocalFile::create(local, o.temporary, mode_of(&attrs))?, record: None }
    } else {
        Download::new(pool, remote, local, &attrs, o, progress)?
    };
    let file = down.local.file.clone();
    let work = async {
        let got = if let Some(shell) = s0.shell() {
            match ranges {
                Some(_) => crate::ranges::get(pool, remote, file.clone(), &attrs, connections, down.record.clone(), progress).await?,
                None => shell.get(remote, &file, progress).await?,
            }
        } else {
            file.set_len(size)?;
            let n = channels_for(size, o.channels, pool.len());
            read_file(pool, (0..n).map(|i| pool.session(i).clone()).collect(), remote, &attrs, &file, down.record.clone(), o, progress).await?
        };
        if got < size {
            // The file shrank while we read it.
            file.set_len(got)?;
        }
        if o.preserve {
            set_times(&file, &attrs);
        }
        Ok(got)
    };
    let r = work.await;
    let got = down.finish(r, progress).await?;
    progress.finished_one();
    if let Some(done) = &o.finished {
        done.add(Path::new(remote), size, attrs.mtime, local);
    }
    Ok(got)
}

/// Read a file of a known size; returns where it really ended.
#[allow(clippy::too_many_arguments)]
async fn read_file(pool: &Pool, own: Vec<Session>, remote: &str, attrs: &Attrs, file: &Arc<File>, record: Option<Arc<Record>>, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    let size = attrs.size.unwrap_or(0);
    let blocks = Blocks::new(size, chunk_for_read(&own[0], o) as u64, record);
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

/// How many requests are on their way. A slow link gets as many as it answers in
/// a moment: what waits longer in a queue delays the listings, Stop and
/// the record of what is done, and is lost with the connection.
struct Pace {
    now: usize,
    most: usize,
    /// The shortest time that an answer took: the way there and back.
    way: Duration,
}

impl Pace {
    const FIRST: usize = 2;

    fn new(most: usize) -> Pace {
        Pace { now: Pace::FIRST.min(most), most, way: Duration::MAX }
    }

    /// A request that left at this time has its answer.
    fn answered(&mut self, sent: Instant) {
        let took = sent.elapsed();
        self.way = self.way.min(took);
        let fast = took <= self.way.saturating_mul(2).saturating_add(Duration::from_millis(250));
        self.now = if fast { (self.now + 1).min(self.most) } else { (self.now - 1).max(2.min(self.most)) };
    }
}

/// Read blocks into `file` until none is left, keeping several in flight. Those
/// that it could not get are for the others.
async fn read_blocks(s: &Session, h: &Handle, file: &Arc<File>, blocks: &Blocks, o: &Options, progress: &Progress) -> Result<()> {
    let mut inflight = VecDeque::new();
    let r = read_on(s, h, file, blocks, o, progress, &mut inflight).await;
    if r.is_err() {
        blocks.give_back(inflight.iter().map(|b| (b.0, b.1)));
    }
    r
}

#[allow(clippy::too_many_arguments)]
async fn read_on(s: &Session, h: &Handle, file: &Arc<File>, blocks: &Blocks, o: &Options, progress: &Progress, inflight: &mut VecDeque<(u64, u64, Instant, Pending)>) -> Result<()> {
    let mut pace = Pace::new(window_for(blocks.chunk, MAX_DOWN, o));
    loop {
        progress.gate().await?;
        while inflight.len() < pace.now
            && let Some((at, len)) = blocks.take()
        {
            match s.send_read(h, at, len as u32) {
                Ok(p) => inflight.push_back((at, len, Instant::now(), p)),
                Err(e) => {
                    blocks.give_back([(at, len)].into_iter());
                    return Err(e);
                }
            }
        }
        // It stays in the list until it has its answer.
        let Some((off, len, sent, p)) = inflight.front_mut() else { return Ok(()) };
        let (off, len, sent) = (*off, *len, *sent);
        let data = expect_data(p.answer().await?, len)?;
        inflight.pop_front();
        pace.answered(sent);
        match data {
            Some(data) => {
                file.write_all_at(&data, off)?;
                let got = data.len() as u64;
                progress.add(got);
                blocks.wrote(off, got);
                checkpoint(blocks.record.as_ref(), file);
                if got < len {
                    // Short read: ask for the rest (rare once chunk <= server max).
                    let rest = s.send_read(h, off + got, (len - got) as u32)?;
                    inflight.push_front((off + got, len - got, Instant::now(), rest));
                }
            }
            // The end of the file: stop asking past this point.
            None => blocks.end_at(off),
        }
    }
}

// ---- upload ------------------------------------------------------------------

/// What an upload replaces.
#[derive(Clone)]
pub(crate) struct Old {
    pub attrs: Attrs,
    /// How many names the file has, where the server tells.
    names: Option<u32>,
    /// It has an access list, which a new file would not have.
    access_list: bool,
}

impl Old {
    /// The entry of a listing.
    pub fn listed(e: &DirEntry) -> Old {
        let (names, access_list) = links_of(&e.long_name);
        Old { attrs: e.attrs.clone(), names, access_list }
    }

    /// None: nothing is there.
    pub async fn find(s: &Session, pool: &Pool, remote: &str) -> Result<Option<Old>> {
        let attrs = match s.lstat(remote).await {
            Ok(a) => a,
            Err(e) if is_not_found(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut old = Old { attrs, names: None, access_list: false };
        if old.attrs.is_file() {
            // SFTP itself has the number of names only in the text of a listing.
            match pool.master.exec(pool.master.command_on("LC_ALL=C ls -ldn", &[remote])).await {
                Ok(line) => (old.names, old.access_list) = links_of(&String::from_utf8_lossy(&line)),
                Err(e) if s.is_closed() => return Err(e),
                Err(_) => {
                    let (dir, name) = split_remote(remote);
                    if let Some(e) = s.read_dir(dir).await.ok().and_then(|l| l.into_iter().find(|e| e.name == name)) {
                        old = Old::listed(&e);
                    }
                }
            }
        }
        Ok(Some(old))
    }

    /// A new file can take its place (the owner is checked with the new file).
    pub fn can_go(&self, me: Option<&u32>) -> bool {
        self.attrs.is_file() && self.names.is_none_or(|n| n == 1) && !self.access_list && (me.is_none() || self.attrs.uid.as_ref() == me)
    }
}

/// From a line of `ls -l`: the number of names, and whether there is an access list.
fn links_of(line: &str) -> (Option<u32>, bool) {
    let mut words = line.split_whitespace();
    let mode = words.next().unwrap_or_default();
    (words.next().and_then(|w| w.parse().ok()).filter(|n| *n > 0), mode.len() == 11 && mode.ends_with('+'))
}

/// The folder of a remote path, and the name in it.
pub(crate) fn split_remote(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some(("", name)) => ("/", name),
        Some(parts) => parts,
        None => (".", path),
    }
}

/// `name` in the folder of the remote file `path`.
pub(crate) fn beside(path: &str, name: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{name}"),
        None => name.into(),
    }
}

/// An upload over SFTP: the open file, and what makes it the target.
pub(crate) struct Upload {
    s: Session,
    target: String,
    /// The same as `target` in place.
    pub path: String,
    _name: Option<TempName>,
    old: Option<Old>,
    /// The mode that the new file has to get.
    pub mode: Option<u32>,
    record: Option<Arc<Record>>,
}

impl Upload {
    pub async fn begin(s: &Session, pool: &Pool, target: &str, old: Option<Old>, mode: u32, o: &Options) -> Result<(Upload, Handle)> {
        let fixed = o.rules.file_mode;
        let mode = fixed.unwrap_or(mode);
        let up = |path: String, name, mode: Option<u32>| Upload { s: s.clone(), target: target.into(), path, _name: name, old: old.clone(), mode: fixed.or(mode), record: None };
        if o.temporary && old.as_ref().is_none_or(|x| x.can_go(pool.uid.get())) {
            let (dir, base) = split_remote(target);
            let name = TempName::new(&format!("{}\0{dir}", server_id(&pool.master)), base);
            let path = beside(target, &name.name);
            // Never open for more users than the file it replaces. Without the
            // set-user-ID bit, which writing in place takes away too.
            let old_mode = old.as_ref().and_then(|x| x.attrs.permissions).map(|m| m & 0o777);
            let first = Attrs { permissions: Some(old_mode.unwrap_or(mode & 0o7777)), ..Default::default() };
            let mut h = s.open_file(&path, SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_EXCL, &first).await;
            if h.is_err() && !s.is_closed() && s.remove(&path).await.is_ok() {
                // An earlier try had left it.
                h = s.open_file(&path, SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_EXCL, &first).await;
            }
            match h {
                Ok(h) => match Upload::take_over(s, pool, &h, &path, old.as_ref()).await {
                    Ok(change) => return Ok((up(path, Some(name), change.then_some(old_mode).flatten()), h)),
                    Err(e) if s.is_closed() => return Err(e),
                    Err(_) => {
                        let _ = s.close(&h).await;
                        let _ = s.remove(&path).await;
                    }
                },
                Err(e) if s.is_closed() => return Err(e),
                // No new files in this folder, or no such long names.
                Err(_) => {}
            }
        }
        let mode = Attrs { permissions: Some(mode & 0o7777), ..Default::default() };
        let h = s.open_file(target, SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC, &mode).await?;
        Ok((up(target.into(), None, None), h))
    }

    /// Give the new file the group of the old one. An error: it can't be like
    /// that. True: it still needs its mode.
    async fn take_over(s: &Session, pool: &Pool, h: &Handle, path: &str, old: Option<&Old>) -> Result<bool> {
        let Some(old) = old.map(|o| &o.attrs) else { return Ok(false) };
        let now = s.fstat(h).await?;
        if let Some(u) = now.uid {
            let _ = pool.uid.set(u);
        }
        if now.uid != old.uid {
            bail!("another owner");
        }
        if now.gid != old.gid {
            expect_ok(s.send_setstat(path, &Attrs { uid: old.uid, gid: old.gid, ..Default::default() })?.wait().await?)?;
        }
        Ok(now.permissions.map(|p| p & 0o777) != old.permissions.map(|p| p & 0o777))
    }

    /// Go on with what an earlier upload left.
    async fn go_on(s: &Session, target: &str, old: Option<Old>, temp: String, end: u64, o: &Options) -> Option<(Upload, Handle)> {
        if split_remote(&temp).0 != split_remote(target).0 || !temp.ends_with(crate::place::SUFFIX) {
            return None;
        }
        let there = s.lstat(&temp).await.ok()?;
        if !there.is_file() || there.size < Some(end) {
            return None;
        }
        let h = s.open_file(&temp, SSH_FXF_WRITE, &Attrs::default()).await.ok()?;
        let mode = o.rules.file_mode.or(old.as_ref().and_then(|x| x.attrs.permissions).map(|m| m & 0o777));
        Some((Upload { s: s.clone(), target: target.into(), path: temp, _name: None, old, mode, record: None }, h))
    }

    fn is_temporary(&self) -> bool {
        self.path != self.target
    }

    /// `result`: of writing the file. It gets its time and name, or what is
    /// there of it waits for the next try, or it goes away.
    pub async fn finish(self, result: Result<()>, times: Option<Attrs>, progress: &Progress) -> Result<()> {
        let e = match result {
            Ok(()) => match self.commit(times).await {
                Ok(()) => {
                    if let Some(r) = &self.record {
                        r.remove();
                    }
                    return Ok(());
                }
                Err(e) => e,
            },
            Err(e) => e,
        };
        if let Some(r) = &self.record {
            if broke_off(&e) {
                // The connection is still there when ShellShip is the one that ends.
                let safe = if self.s.is_closed() { !self.s.has_extension("fsync@openssh.com") } else { self.sync().await.is_ok() };
                if safe {
                    r.save(&r.done());
                } else {
                    r.save_sent();
                }
                if r.has_gained() {
                    progress.keep();
                }
                r.close();
                return Err(e);
            }
            r.remove();
        }
        // In place only what was not there before, and only when stopped.
        if !self.s.is_closed() && (self.is_temporary() || (is_cancelled(&e) && self.old.is_none())) {
            let _ = self.s.remove(&self.path).await;
        }
        Err(e)
    }

    /// What the server has acknowledged is on its disk.
    async fn sync(&self) -> Result<()> {
        let h = self.s.open_file(&self.path, SSH_FXF_WRITE, &Attrs::default()).await?;
        if let Some(p) = self.s.send_sync(&h)? {
            expect_ok(p.wait().await?)?;
        }
        self.s.close(&h).await
    }

    async fn commit(&self, times: Option<Attrs>) -> Result<()> {
        let s = &self.s;
        if let Some(m) = self.mode {
            let a = Attrs { permissions: Some(m), ..Default::default() };
            expect_ok(s.send_setstat(&self.path, &a)?.wait().await?).with_context(|| format!("the permissions of {}", self.target))?;
        }
        // Sent together. A time that can't be set is no failure.
        let time = times.map(|t| s.send_setstat(&self.path, &t)).transpose()?;
        let renamed = if self.is_temporary() { s.replace(&self.path, &self.target, self.old.is_some()).await } else { Ok(()) };
        if let Some(t) = time {
            let _ = t.wait().await;
        }
        renamed
    }
}

/// Upload one local file. Returns its size.
pub async fn put_file(pool: &Pool, local: &Path, remote: &str, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    put_from(pool, pool.session(0).clone(), local, remote, o, progress).await
}

/// The same, beginning on this session of the pool.
async fn put_from(pool: &Pool, s0: Session, local: &Path, remote: &str, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    let file = Arc::new(File::open(local).with_context(|| format!("opening {}", local.display()))?);
    let meta = file.metadata()?;
    if meta.is_dir() {
        bail!("{} is a directory", local.display());
    }
    let size = meta.len();
    if o.rules.replace != Replace::All
        && let Ok(there) = s0.stat(remote).await
        && !o.rules.replaces_attrs(&Attrs { size: Some(size), ..times_of(&meta) }, &there)
    {
        progress.skip(size);
        return Ok(size);
    }
    let connections = connections_for(size, o);
    let ranges = s0.shell().filter(|s| size >= parts::MIN_SIZE && s.has_ranges());
    // An earlier transfer of the same file.
    let record = (o.temporary && size >= parts::MIN_SIZE && (s0.shell().is_none() || ranges.is_some())).then(|| {
        let key = format!("up\0{}\0{}\0{remote}", server_id(&pool.master), local.display());
        Record::open(&key, Source { size, mtime: (meta.mtime(), meta.mtime_nsec() as u32) })
    });
    let record = record.flatten();
    if let Some(shell) = s0.shell() {
        let (mode, mtime) = (o.rules.file_mode.unwrap_or(meta.mode()), mtime_of(&meta, o));
        let attrs = Attrs { size: Some(size), permissions: Some(mode), mtime, ..Default::default() };
        match ranges {
            Some(_) => crate::ranges::put(pool, shell, file, &attrs, remote, connections, o.temporary, record, progress).await?,
            None => shell.put(&file, size, mode, mtime, remote, o.temporary, progress).await?,
        }
        set_mode(&s0, remote, o.rules.file_mode).await?;
        progress.finished_one();
        note(o, local, &meta, remote);
        return Ok(size);
    }
    let old = Old::find(&s0, pool, remote).await?;
    let mut started = None;
    if let Some((record, left)) = record {
        let mut done = Ranges::default();
        let mut up = None;
        match left {
            Left::Part { temp, done: d, sent } if old.as_ref().is_none_or(|x| x.can_go(pool.uid.get())) => {
                up = Upload::go_on(&s0, remote, old.clone(), temp.clone(), d.end(), o).await;
                if let Some((up, _)) = &up {
                    done = d;
                    if let Some(more) = still_there(pool, up, &file, &sent.without(&done)).await {
                        more.iter().for_each(|(at, end)| done.add(at, end));
                        progress.keep();
                    }
                } else if is_in_place(&s0, &temp, &sent, old.as_ref(), size, &meta, o).await {
                    s0.remove_aside(&temp).await?;
                    record.remove();
                    progress.skip(size);
                    progress.finished_one();
                    note(o, local, &meta, remote);
                    return Ok(size);
                } else {
                    remove_remote_part(&s0, &temp).await;
                }
            }
            Left::Part { temp, .. } | Left::Stale { temp } => remove_remote_part(&s0, &temp).await,
            Left::Nothing => {}
        }
        let (mut up, h) = match up {
            Some(up) => up,
            None => Upload::begin(&s0, pool, remote, old.clone(), meta.mode(), o).await?,
        };
        progress.skip(done.total());
        if up.is_temporary() && record.start(&up.path, done).is_ok() {
            up.record = Some(Arc::new(record));
        } else {
            record.remove();
        }
        started = Some((up, h));
    }
    let (up, h) = match started {
        Some(s) => s,
        None => Upload::begin(&s0, pool, remote, old, meta.mode(), o).await?,
    };
    let n = channels_for(size, o.channels, pool.len());
    let own = if n == 1 { vec![s0] } else { (0..n).map(|i| pool.session(i).clone()).collect() };
    let r = write_file(pool, (own, h), &up.path, &file, size, up.record.clone(), o, progress).await;
    up.finish(r, o.preserve.then(|| times_of(&meta)), progress).await?;
    progress.finished_one();
    note(o, local, &meta, remote);
    Ok(size)
}

/// The parts that the server had only acknowledged when the connection broke,
/// and that it has now on its disk.
async fn still_there(pool: &Pool, up: &Upload, file: &Arc<File>, sent: &Ranges) -> Option<Ranges> {
    let units = crate::ranges::units(sent);
    if units.is_empty() {
        return None;
    }
    // Where the server runs no commands, there are none of them.
    let theirs = crate::shell::sums(&pool.master, &up.path, &units).await.ok()?;
    let same = crate::ranges::same(file.clone(), units, theirs).await.ok()??;
    up.sync().await.is_ok().then_some(same)
}

/// Did the last try end after all of the file had its name? Then only the
/// server's answer is missing: nothing is left under the temporary name, and
/// the target has the size and the time that it was given.
async fn is_in_place(s: &Session, temp: &str, sent: &Ranges, old: Option<&Old>, size: u64, meta: &std::fs::Metadata, o: &Options) -> bool {
    o.preserve
        && sent.missing(size).is_empty()
        && old.is_some_and(|x| x.attrs.size == Some(size) && x.attrs.mtime == times_of(meta).mtime)
        && s.lstat(temp).await.is_err_and(|e| is_not_found(&e))
}

/// This upload is finished.
fn note(o: &Options, local: &Path, meta: &std::fs::Metadata, remote: &str) {
    if let Some(done) = &o.finished {
        done.add(local, meta.len(), times_of(meta).mtime, Path::new(remote));
    }
}

/// Only a temporary file of ours.
pub(crate) async fn remove_remote_part(s: &Session, temp: &str) {
    if temp.ends_with(crate::place::SUFFIX) {
        let _ = s.remove(temp).await;
    }
}

/// Write a file that the first of these channels has open.
#[allow(clippy::too_many_arguments)]
async fn write_file(pool: &Pool, (own, first): (Vec<Session>, Handle), remote: &str, file: &Arc<File>, size: u64, record: Option<Arc<Record>>, o: &Options, progress: &Arc<Progress>) -> Result<()> {
    let blocks = Blocks::new(size, chunk_for_write(&own[0], o) as u64, record);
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

/// A request on its way that belongs to an upload.
enum Sent {
    Block(u64, u64, Instant, Pending),
    /// These parts are on the server's disk with its answer.
    Sync(Ranges, Pending),
}

async fn write_blocks(s: &Session, h: &Handle, file: &File, blocks: &Blocks, o: &Options, progress: &Progress) -> Result<()> {
    let mut inflight = VecDeque::new();
    let r = write_on(s, h, file, blocks, o, progress, &mut inflight).await;
    if r.is_err() {
        blocks.give_back(inflight.iter().filter_map(|b| if let Sent::Block(at, len, ..) = b { Some((*at, *len)) } else { None }));
    }
    r
}

#[allow(clippy::too_many_arguments)]
async fn write_on(s: &Session, h: &Handle, file: &File, blocks: &Blocks, o: &Options, progress: &Progress, inflight: &mut VecDeque<Sent>) -> Result<()> {
    let mut pace = Pace::new(window_for(blocks.chunk, MAX_UP, o));
    loop {
        progress.gate().await?;
        while inflight.len() < pace.now
            && let Some((at, len)) = blocks.take()
        {
            match s.send_write_from(h, at, len as usize, |data| file.read_exact_at(data, at)) {
                Ok(p) => inflight.push_back(Sent::Block(at, len, Instant::now(), p)),
                Err(e) => {
                    blocks.give_back([(at, len)].into_iter());
                    return Err(e);
                }
            }
        }
        // It stays in the list until it has its answer.
        let Some(sent) = inflight.front_mut() else { return Ok(()) };
        let answer = match sent {
            Sent::Block(_, _, _, p) | Sent::Sync(_, p) => p.answer().await?,
        };
        let sent = inflight.pop_front().expect("it was there");
        match sent {
            Sent::Block(at, len, left, _) => {
                expect_ok(answer)?;
                pace.answered(left);
                progress.add(len);
                blocks.wrote(at, len);
                if let Some(r) = &blocks.record
                    && let Some(done) = r.due()
                {
                    match s.send_sync(h)? {
                        Some(p) => inflight.push_back(Sent::Sync(done, p)),
                        // This server does not say when: what it has acknowledged has to do.
                        None => r.save(&done),
                    }
                }
            }
            Sent::Sync(done, _) => {
                let synced = expect_ok(answer).is_ok();
                if let Some(r) = &blocks.record {
                    r.save(if synced { &done } else { const { &Ranges::none() } });
                }
            }
        }
    }
}

/// Is there a file on this computer that the rules do not let this one replace?
fn stays(local: &Path, new: &Attrs, o: &Options) -> bool {
    o.rules.replace != Replace::All && local.metadata().is_ok_and(|m| !o.rules.replaces_attrs(new, &Attrs { size: Some(m.len()), ..times_of(&m) }))
}

/// Exactly these permissions, whatever the server's umask is.
async fn set_mode(s: &Session, path: &str, mode: Option<u32>) -> Result<()> {
    let Some(m) = mode else { return Ok(()) };
    let a = Attrs { permissions: Some(m), ..Default::default() };
    expect_ok(s.send_setstat(path, &a)?.wait().await?).with_context(|| format!("the permissions of {path}"))
}

// ---- trees -------------------------------------------------------------------

/// Outcome of a tree transfer.
#[derive(Debug, Default)]
pub struct TreeStats {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    /// Symbolic links; the ones that could not be copied are in `errors`.
    pub links: u64,
    /// Files that the rules did not let replace the ones there.
    pub kept: u64,
    pub errors: Vec<String>,
}

struct RemoteFile {
    remote: String,
    local: PathBuf,
    /// Folders between it and the one that is copied.
    depth: usize,
    attrs: Attrs,
}

/// Where the entries of a server's folder go. A file system that `folds` takes
/// some of the names for the same one. The first in the order of
/// the names keeps its name then, and the others get a number.
fn local_names(entries: &[DirEntry], folds: impl FnOnce() -> bool, rules: &Rules) -> Vec<String> {
    let mut names: Vec<String> = entries.iter().map(|e| rules.local(&e.name).into_owned()).collect();
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by(|a, b| entries[*a].name.cmp(&entries[*b].name));
    let mut used = HashSet::with_capacity(names.len());
    let again: Vec<usize> = order.into_iter().filter(|i| !used.insert(fold(&names[*i]))).collect();
    if !again.is_empty() && folds() {
        for i in again {
            let (stem, ending) = match names[i].rsplit_once('.') {
                Some((s, e)) if !s.is_empty() && !entries[i].attrs.is_dir() => (s, format!(".{e}")),
                _ => (names[i].as_str(), String::new()),
            };
            let new = (2..).map(|n| format!("{stem} {n}{ending}")).find(|n| !used.contains(&fold(n)));
            names[i] = new.unwrap_or_default();
            used.insert(fold(&names[i]));
        }
    }
    names
}

/// What a file system compares that does not tell large from small letters.
#[must_use]
pub fn fold(name: &str) -> String {
    name.to_lowercase()
}

/// Can a server's names go into this folder as they are? A tar stream has to
/// store them unseen, so it can only be used where this is true.
pub fn keeps_names(folder: &Path) -> bool {
    !cfg!(windows) && !folds_case(folder)
}

/// Is a name in this folder, or the nearest one that is there, the same in
/// small letters? The folder itself is the judge.
pub fn folds_case(folder: &Path) -> bool {
    let Some(folder) = folder.ancestors().find(|f| f.is_dir()) else { return cfg!(windows) };
    let name = format!(".shellship-{:016x}-", rand::random::<u64>());
    let (file, other) = (folder.join(format!("{name}a")), folder.join(format!("{name}A")));
    match crate::os::create(&file, crate::os::How::New, 0o600) {
        Ok(_) => {
            let same = other.symlink_metadata().is_ok();
            let _ = std::fs::remove_file(file);
            same
        }
        Err(_) => cfg!(any(windows, target_os = "macos")),
    }
}

/// Download a remote directory tree into `local_dir` (created if needed).
pub async fn get_tree(pool: &Pool, remote_dir: &str, local_dir: &Path, o: &Options, progress: &Arc<Progress>) -> Result<TreeStats> {
    let mut stats = TreeStats::default();
    std::fs::create_dir_all(local_dir)?;
    if o.any_link {
        links::remove_all(local_dir)?;
    }
    let rules = &o.rules;
    // Set at the end: each new file in a folder changes its time.
    let mut times = Vec::new();
    if rules.folder_times {
        times.push((local_dir.to_owned(), pool.session(0).stat(remote_dir).await?));
    }

    // Walk: list directories concurrently.
    let (mut files, mut links) = (Vec::new(), Vec::new());
    let mut listing = JoinSet::new();
    let walk_slots = Arc::new(Semaphore::new(o.files.max(1)));
    // A folder: its path from the first one, there and here, and how deep it is.
    let spawn_list = |listing: &mut JoinSet<_>, rel: String, remote: String, local: PathBuf, depth: usize| {
        let s = pool.any().clone();
        let slots = walk_slots.clone();
        listing.spawn(async move {
            let _slot = slots.acquire_owned().await;
            let entries = s.read_dir(&remote).await;
            (rel, remote, local, depth, entries)
        });
    };
    let folds = OnceLock::new();
    spawn_list(&mut listing, String::new(), remote_dir.into(), local_dir.into(), 0);
    while let Some(r) = listing.join_next().await {
        let (rel, folder, dir, depth, entries) = r?;
        let entries = match entries {
            Ok(e) => e,
            Err(e) if pool.is_closed() || has_lost(&e) => return Err(e),
            Err(e) => {
                stats.errors.push(format!("{folder}: {e:#}"));
                continue;
            }
        };
        let names = local_names(&entries, || *folds.get_or_init(|| folds_case(local_dir)), rules);
        for (e, name) in entries.into_iter().zip(names) {
            let child = if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) };
            if rules.leaves_out_text(&child, e.attrs.is_dir()) {
                continue;
            }
            let (remote, local) = (remote_child(&folder, &e.name), dir.join(name));
            if e.attrs.is_dir() {
                if rules.empty_folders {
                    std::fs::create_dir_all(&local)?;
                }
                if rules.folder_times {
                    times.push((local.clone(), e.attrs));
                }
                stats.dirs += 1;
                spawn_list(&mut listing, child, remote, local, depth + 1);
            } else if o.finished.as_ref().is_some_and(|f| f.has(&remote, e.attrs.size.unwrap_or(0), e.attrs.mtime)) {
                progress.skip(e.attrs.size.unwrap_or(0));
                stats.files += 1;
            } else if e.attrs.is_symlink() {
                links.push(RemoteFile { remote, local, depth, attrs: e.attrs });
            } else if stays(&local, &e.attrs, o) {
                progress.skip(e.attrs.size.unwrap_or(0));
                stats.kept += 1;
            } else {
                if !rules.empty_folders {
                    std::fs::create_dir_all(&dir)?;
                }
                files.push(RemoteFile { remote, local, depth, attrs: e.attrs });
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
        let (remote, local) = (f.remote, f.local);
        let (p, o, progress) = (pool.clone(), o.clone(), progress.clone());
        tasks.spawn(async move {
            let _permit = permit;
            let r = get_one(&p, &s, &remote, &local, &f.attrs, &o, &progress).await;
            if let (Ok(_), Some(done)) = (&r, &o.finished) {
                done.add(Path::new(&remote), f.attrs.size.unwrap_or(0), f.attrs.mtime, &local);
            }
            r.map_err(|e| e.context(remote))
        });
        // Reap finished tasks as we go to keep memory flat.
        while let Some(r) = tasks.try_join_next() {
            tally(&mut stats, r?, pool)?;
        }
    }
    while let Some(r) = tasks.join_next().await {
        tally(&mut stats, r?, pool)?;
    }
    if progress.is_cancelled() {
        return Err(Cancelled.into());
    }
    get_links(pool, links, o, progress, &mut stats).await?;
    for (dir, attrs) in times {
        // One that was left out as empty is not there.
        if let Ok(d) = File::open(dir) {
            set_times(&d, &attrs);
        }
    }
    Ok(stats)
}

/// The links of a downloaded tree, after all of its files.
async fn get_links(pool: &Pool, links: Vec<RemoteFile>, o: &Options, progress: &Progress, stats: &mut TreeStats) -> Result<()> {
    let slots = Arc::new(Semaphore::new(o.files.max(1)));
    let mut tasks = JoinSet::new();
    for RemoteFile { remote, local, depth, attrs } in links {
        let (s, slots) = (pool.any().clone(), slots.clone());
        tasks.spawn(async move {
            let _slot = slots.acquire_owned().await;
            let link = s.readlink(&remote).await.map(|target| Link { path: local, depth, target: target.into(), attrs });
            (remote, link)
        });
    }
    while let Some(r) = tasks.join_next().await {
        progress.gate().await?;
        let (path, link) = r?;
        tally_link(stats, link.and_then(|l| l.make(&o.rules, o.any_link)).context(path), pool)?;
    }
    Ok(())
}

fn tally_link(stats: &mut TreeStats, r: Result<bool>, pool: &Pool) -> Result<()> {
    match r {
        Ok(true) => stats.links += 1,
        Ok(false) => stats.kept += 1,
        Err(e) if pool.is_closed() || has_lost(&e) => return Err(e),
        Err(e) => stats.errors.push(format!("{e:#}")),
    }
    Ok(())
}

/// An error of one file does not stop the others, the end of the connection does.
pub(crate) fn tally(stats: &mut TreeStats, r: Result<u64>, pool: &Pool) -> Result<()> {
    match r {
        Ok(n) => {
            stats.files += 1;
            stats.bytes += n;
        }
        // One file can see the end before the session does.
        Err(e) if pool.is_closed() || has_lost(&e) => return Err(e),
        Err(e) => stats.errors.push(format!("{e:#}")),
    }
    Ok(())
}

/// One file of a tree: OPEN, then all READs and the CLOSE sent together.
async fn get_one(pool: &Pool, s: &Session, remote: &str, local: &Path, attrs: &Attrs, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    progress.gate().await?;
    let size = attrs.size.unwrap_or(0);
    let small = s.shell().is_none().then(|| chunk_for_read(s, o) as u64).filter(|chunk| size < parts::MIN_SIZE && size <= chunk * window_for(*chunk, MAX_DOWN, o) as u64);
    // The same for a shell: scp can't go on in the middle of a file.
    let ranges = size >= parts::MIN_SIZE && s.shell().is_some_and(|sh| sh.has_ranges());
    let opened = match small {
        Some(_) => Some(expect_handle(s.send_open(remote, SSH_FXF_READ, &Attrs::default())?.wait().await?)?),
        None => None,
    };
    let down = match s.shell() {
        Some(_) if !ranges => Download { local: LocalFile::create(local, o.temporary, mode_of(attrs))?, record: None },
        _ => Download::new(pool, remote, local, attrs, o, progress)?,
    };
    let file = down.local.file.clone();
    let work = async {
        let reached = match (s.shell(), opened) {
            (Some(_), _) if ranges => crate::ranges::get(pool, remote, file.clone(), attrs, 1, down.record.clone(), progress).await?,
            (Some(shell), _) => shell.get(remote, &file, progress).await?,
            (None, Some(h)) => read_small(pool, s, h, remote, &file, attrs, o, progress).await?,
            (None, None) => read_file(pool, vec![s.clone()], remote, attrs, &file, down.record.clone(), o, progress).await?,
        };
        if s.shell().is_none() || ranges {
            file.set_len(reached)?;
        }
        if o.preserve {
            set_times(&file, attrs);
            // Without set-user-ID and the like: a server does not decide that here.
            if let Some(p) = attrs.permissions {
                let _ = crate::os::set_file_mode(&file, p & 0o777);
            }
        }
        Ok(reached)
    };
    let r = work.await;
    let reached = down.finish(r, progress).await?;
    progress.finished_one();
    Ok(reached)
}

/// Every read plus the close in one round trip.
#[allow(clippy::too_many_arguments)]
async fn read_small(pool: &Pool, s: &Session, h: Handle, remote: &str, file: &Arc<File>, attrs: &Attrs, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    let size = attrs.size.unwrap_or(0);
    let chunk = chunk_for_read(s, o) as u64;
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
        reached = read_file(pool, vec![s.clone()], remote, attrs, file, None, o, progress).await?;
    }
    // A tree copy works from the listing's snapshot (like rsync): a file
    // that grew meanwhile is copied up to its listed size.
    Ok(reached)
}

/// Upload a local directory tree into `remote_dir` (created if needed).
pub async fn put_tree(pool: &Pool, local_dir: &Path, remote_dir: &str, o: &Options, progress: &Arc<Progress>) -> Result<TreeStats> {
    let mut stats = TreeStats::default();
    let mut dirs = vec![PathBuf::new()];
    let (mut files, mut links) = (Vec::new(), Vec::new());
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
            if o.rules.leaves_out(&child, ft.is_dir()) {
                continue;
            }
            if ft.is_dir() {
                dirs.push(child);
            } else if ft.is_symlink() {
                links.push(child);
            } else if ft.is_file() {
                files.push(child);
            }
        }
    }

    if !o.rules.empty_folders {
        let used: std::collections::HashSet<&Path> = files.iter().chain(&links).flat_map(|f| f.ancestors().skip(1)).collect();
        dirs.retain(|d| d.as_os_str().is_empty() || used.contains(d.as_path()));
    }
    let folders: Vec<(PathBuf, String)> = dirs.iter().map(|rel| (local_dir.join(rel), join_remote(remote_dir, rel))).collect();

    // Directories in order, all requests at once: the server handles them in
    // sequence, so parents exist before their children.
    let s0 = pool.session(0).clone();
    // Folders that were there: their files may have to be replaced.
    let (mut there, mut new) = (Vec::new(), Vec::new());
    if let Some(shell) = s0.shell() {
        let paths: Vec<String> = folders.iter().map(|(_, path)| path.clone()).collect();
        // Which of them are new.
        let old = if o.rules.folder_mode.is_some() || o.rules.replace != Replace::All { s0.stat_many(&paths).await? } else { Vec::new() };
        shell.mkdirs(&paths).await?;
        for (path, old) in paths.into_iter().zip(old) {
            if old.is_some() { there.push(path) } else { new.push(path) }
        }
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
                Ok(a) if a.is_dir() => there.push(path),
                Err(lost) if has_lost(&lost) => return Err(lost.context(format!("mkdir {path}"))),
                _ => bail!("mkdir {path}: {e:#}"),
            }
        } else {
            new.push(path);
        }
        stats.dirs += 1;
    }
    stats.dirs = stats.dirs.saturating_sub(1); // the root itself
    let old = Arc::new(list_files(pool, there, o).await?);

    let slots = Arc::new(Semaphore::new(o.files.max(1)));
    let mut tasks = JoinSet::new();
    for rel in files {
        let s = pool.any().clone();
        progress.gate().await?;
        let local = local_dir.join(&rel);
        if let Some(done) = o.finished.as_ref().filter(|f| !f.is_empty())
            && let Ok(m) = local.metadata()
            && done.has(&local.to_string_lossy(), m.len(), times_of(&m).mtime)
        {
            progress.skip(m.len());
            stats.files += 1;
            continue;
        }
        let permit = slots.clone().acquire_owned().await?;
        let remote = join_remote(remote_dir, &rel);
        if o.rules.replace != Replace::All
            && let (Some(old), Ok(m)) = (old.get(&remote), local.metadata())
            && !o.rules.replaces_attrs(&Attrs { size: Some(m.len()), ..times_of(&m) }, &old.attrs)
        {
            progress.skip(m.len());
            stats.kept += 1;
            continue;
        }
        let (p, o, progress, old) = (pool.clone(), o.clone(), progress.clone(), old.clone());
        tasks.spawn(async move {
            let _permit = permit;
            put_one(&p, &s, &local, &remote, old.get(&remote), &o, &progress).await.with_context(|| local.display().to_string())
        });
        while let Some(r) = tasks.try_join_next() {
            tally(&mut stats, r?, pool)?;
        }
    }
    while let Some(r) = tasks.join_next().await {
        tally(&mut stats, r?, pool)?;
    }
    if progress.is_cancelled() {
        return Err(Cancelled.into());
    }
    let new: Arc<std::collections::HashSet<String>> = Arc::new(new.into_iter().collect());
    let mut tasks = JoinSet::new();
    for rel in links {
        progress.gate().await?;
        let (slot, s) = (slots.clone().acquire_owned().await?, pool.any().clone());
        let (local, remote) = (local_dir.join(&rel), join_remote(remote_dir, &rel));
        let (o, old, new) = (o.clone(), old.clone(), new.clone());
        tasks.spawn(async move {
            let _slot = slot;
            let old = match old.get(&remote) {
                Some(old) => Some(old.attrs.clone()),
                None if new.contains(split_remote(&remote).0) => None,
                None => s.lstat(&remote).await.map(Some).or_else(|e| if is_not_found(&e) { Ok(None) } else { Err(e) })?,
            };
            put_link(&s, &local, &remote, old, &o).await.with_context(|| local.display().to_string())
        });
        while let Some(r) = tasks.try_join_next() {
            tally_link(&mut stats, r?, pool)?;
        }
    }
    while let Some(r) = tasks.join_next().await {
        tally_link(&mut stats, r?, pool)?;
    }
    // At the end: folders can lose the right to write, and each new file changes the time.
    let mut last = Vec::new();
    for (local, path) in folders.iter().rev() {
        let mut a = if o.rules.folder_times { local.metadata().map(|m| times_of(&m)).unwrap_or_default() } else { Attrs::default() };
        a.permissions = o.rules.folder_mode.filter(|_| new.contains(path));
        if a != Attrs::default() {
            last.push((path, a.permissions.is_some(), s0.send_setstat(path, &a)?));
        }
    }
    for (path, matters, p) in last {
        // A time that can't be set is no failure.
        if let (Err(e), true) = (expect_ok(p.wait().await?), matters) {
            stats.errors.push(format!("the permissions of {path}: {e:#}"));
        }
    }
    Ok(stats)
}

/// One link of a tree, as it is. False: the rules keep what is there.
async fn put_link(s: &Session, local: &Path, remote: &str, old: Option<Attrs>, o: &Options) -> Result<bool> {
    let target = std::fs::read_link(local)?;
    let target = target.to_str().context("the link leads to a name that is not UTF-8")?;
    if let Some(old) = &old {
        if old.is_dir() {
            bail!("a folder is there");
        }
        if old.is_symlink() && s.readlink(remote).await.is_ok_and(|t| t == target) {
            return Ok(true);
        }
        let meta = local.symlink_metadata()?;
        if !o.rules.replaces_attrs(&Attrs { size: Some(meta.len()), ..times_of(&meta) }, old) {
            return Ok(false);
        }
    }
    crate::ops::make_link(s, target, remote, old.is_some()).await.map(|()| true)
}

/// The files in these remote folders, by their paths.
async fn list_files(pool: &Pool, dirs: Vec<String>, o: &Options) -> Result<HashMap<String, Old>> {
    let mut out = HashMap::new();
    if !o.temporary && o.rules.replace == Replace::All {
        return Ok(out);
    }
    let slots = Arc::new(Semaphore::new(o.files.max(1)));
    let mut listing = JoinSet::new();
    for dir in dirs {
        let (s, slots) = (pool.any().clone(), slots.clone());
        listing.spawn(async move {
            let _slot = slots.acquire_owned().await;
            let list = s.read_dir(&dir).await;
            (dir, list)
        });
    }
    while let Some(r) = listing.join_next().await {
        let (dir, list) = r?;
        let list = match list {
            Ok(l) => l,
            Err(e) if pool.is_closed() || has_lost(&e) => return Err(e),
            // A folder that can be written and not read.
            Err(_) => continue,
        };
        for e in list {
            if !e.attrs.is_dir() {
                out.insert(remote_child(&dir, &e.name), Old::listed(&e));
            }
        }
    }
    Ok(out)
}

/// One file of a tree: OPEN, then all WRITEs and the CLOSE sent together, then
/// SETSTAT and RENAME.
async fn put_one(pool: &Pool, s: &Session, local: &Path, remote: &str, old: Option<&Old>, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    progress.gate().await?;
    let file = File::open(local)?;
    let meta = file.metadata()?;
    let size = meta.len();
    if let Some(shell) = s.shell().filter(|s| size < parts::MIN_SIZE || !s.has_ranges()) {
        shell.put(&file, size, o.rules.file_mode.unwrap_or(meta.mode()), mtime_of(&meta, o), remote, o.temporary, progress).await?;
        set_mode(s, remote, o.rules.file_mode).await?;
        progress.finished_one();
    } else if size >= parts::MIN_SIZE {
        // On its own it can go on after a break.
        put_from(pool, s.clone(), local, remote, &Options { channels: 1, ..o.clone() }, progress).await?;
    } else {
        let (up, h) = Upload::begin(s, pool, remote, old.cloned(), meta.mode(), o).await?;
        let r = write_small(pool, s, h, &up.path, file, size, o, progress).await;
        up.finish(r, o.preserve.then(|| times_of(&meta)), progress).await?;
        progress.finished_one();
    }
    note(o, local, &meta, remote);
    Ok(size)
}

#[allow(clippy::too_many_arguments)]
async fn write_small(pool: &Pool, s: &Session, h: Handle, path: &str, file: File, size: u64, o: &Options, progress: &Arc<Progress>) -> Result<()> {
    let chunk = chunk_for_write(s, o) as u64;
    if size > chunk * window_for(chunk, MAX_UP, o) as u64 {
        return write_file(pool, (vec![s.clone()], h), path, &Arc::new(file), size, None, o, progress).await;
    }
    let mut writes = Vec::new();
    let mut off = 0;
    while off < size {
        let len = chunk.min(size - off) as usize;
        writes.push((len as u64, s.send_write_from(&h, off, len, |data| file.read_exact_at(data, off))?));
        off += len as u64;
    }
    let close = s.send_close(&h)?;
    for (len, p) in writes {
        expect_ok(p.wait().await?)?;
        progress.add(len);
    }
    expect_ok(close.wait().await?)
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

/// The path of what a remote folder has under this name, whatever is in it.
pub fn remote_child(dir: &str, name: &str) -> String {
    match dir {
        "" | "." => name.into(),
        _ if dir.ends_with('/') => format!("{dir}{name}"),
        _ => format!("{dir}/{name}"),
    }
}

pub(crate) fn times_of(meta: &std::fs::Metadata) -> Attrs {
    let secs = |t: std::io::Result<SystemTime>| t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as u32);
    Attrs { atime: secs(meta.accessed()).or(Some(0)), mtime: secs(meta.modified()), ..Default::default() }
}

/// The time an upload keeps.
fn mtime_of(meta: &std::fs::Metadata, o: &Options) -> Option<u32> {
    o.preserve.then(|| times_of(meta).mtime).flatten()
}

/// For a new local file.
fn mode_of(attrs: &Attrs) -> u32 {
    attrs.permissions.unwrap_or(0o666)
}

fn set_times(file: &File, attrs: &Attrs) {
    if let Some(m) = attrs.mtime {
        let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(m as u64));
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
    fn a_pace_for_each_link() {
        let took = |p: &mut Pace, ms: u64| p.answered(Instant::now().checked_sub(Duration::from_millis(ms)).unwrap());
        // A long way does not slow it down.
        let mut p = Pace::new(64);
        (0..62).for_each(|_| took(&mut p, 600));
        assert_eq!(p.now, 64);
        // Answers that wait in a queue do.
        (0..100).for_each(|_| took(&mut p, 5000));
        assert_eq!(p.now, 2);
        (0..100).for_each(|_| took(&mut p, 1400));
        assert_eq!((p.now, Pace::new(1).now), (64, 1));
    }

    #[test]
    fn names_that_differ_in_case_only() {
        let entry = |name: &str, folder: bool| DirEntry { name: name.into(), raw_name: name.to_string().into(), long_name: String::new(), attrs: Attrs { permissions: Some(if folder { 0o040755 } else { 0o100644 }), ..Default::default() } };
        let all = [entry("read.me", false), entry("Read.me", false), entry("READ.ME", false), entry("a:b", false), entry("read 2.me", false), entry("d.x", true), entry("D.x", true)];
        let names = |folds: bool, safe_names: bool| local_names(&all, || folds, &Rules { safe_names, ..Rules::default() });
        assert_eq!(names(true, true), ["read 4.me", "Read 3.me", "READ.ME", "a%3Ab", "read 2.me", "d.x 2", "D.x"]);
        assert_eq!(names(false, false)[..3], ["read.me", "Read.me", "READ.ME"]);
        assert_eq!(folds_case(&std::env::temp_dir().join("not/there")), cfg!(any(windows, target_os = "macos")));
        assert_eq!(keeps_names(&std::env::temp_dir().join("not/there")), !cfg!(any(windows, target_os = "macos")));
    }

    #[test]
    fn blocks_of_a_file() {
        let b = Blocks::new(25, 10, None);
        assert_eq!([b.take(), b.take(), b.take()], [Some((0, 10)), Some((10, 10)), Some((20, 5))]);
        assert!(!*b.taken.borrow());
        assert!(b.take().is_none() && *b.taken.borrow());
        // It was shorter.
        let b = Blocks::new(100, 10, None);
        b.take();
        b.end_at(10);
        b.end_at(20);
        assert!(b.take().is_none());
        assert_eq!(b.end(), 10);
        assert!(Blocks::new(0, 10, None).take().is_none());
    }

    #[test]
    fn what_is_replaced() {
        assert_eq!(links_of("-rw-r--r--    1 u        g    12 Jan  1 00:00 a"), (Some(1), false));
        assert_eq!(links_of("-rw-rw-r--+ 2 1000 1000 12 Jan 1 00:00 a"), (Some(2), true));
        assert_eq!(links_of("-rw-r--r--. 1 0 0 1 x"), (Some(1), false));
        assert_eq!((links_of("rw a b c"), links_of("")), ((None, false), (None, false)));
        let old = |mode, names| Old { attrs: Attrs { permissions: Some(mode), uid: Some(5), ..Default::default() }, names, access_list: false };
        assert!(old(0o100644, Some(1)).can_go(None) && old(0o100644, None).can_go(Some(&5)));
        assert!(!old(0o100644, Some(1)).can_go(Some(&0)) && !old(0o100644, Some(2)).can_go(None) && !old(0o120777, Some(1)).can_go(None));
        assert_eq!((split_remote("/a"), split_remote("/a/b"), split_remote("b")), (("/", "a"), ("/a", "b"), (".", "b")));
        assert_eq!((beside("/a", "x"), beside("/a/b", "x"), beside("b", "x")), ("/x".into(), "/a/x".into(), "x".into()));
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
