//! The transfer queue: copy, move and delete jobs, run a few at a time, with
//! pause/resume, stop, retry (automatic for dropped connections) and live
//! progress. The transfers panel and the activity bar show it.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use shellship_core::transfer::{self, Options, Pool, Progress};

use crate::settings;
use crate::vfs::Location;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Copy,
    Move,
    Delete,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum State {
    Queued,
    Running,
    Paused,
    Done,
    Failed(String),
    Stopped,
}

impl State {
    pub fn finished(&self) -> bool {
        matches!(self, State::Done | State::Failed(_) | State::Stopped)
    }
}

/// One top-level item of a job.
#[derive(Clone, Debug)]
pub struct Item {
    pub src: Location,
    pub is_dir: bool,
    pub size: u64,
    /// Name in the destination folder (differs from the source for "Keep Both").
    pub target_name: String,
}

pub struct Job {
    pub id: u64,
    pub op: Op,
    pub items: Vec<Item>,
    /// Destination folder (copy and move).
    pub dest: Option<Location>,
    /// Local deletes go to the trash unless this is false.
    pub trash: bool,
    pub state: RefCell<State>,
    pub progress: RefCell<Arc<Progress>>,
    /// Total bytes, once known.
    pub total: Cell<Option<u64>>,
    pub attempts: Cell<u32>,
    pub started: Cell<Option<Instant>>,
    pub finished: Cell<Option<Instant>>,
    /// Smoothed bytes per second, and the last sample it was computed from.
    pub speed: Cell<f64>,
    /// Index of the item being worked on (its partial file is removed on Stop).
    current: Cell<usize>,
    sample: Cell<Option<(Instant, u64)>>,
}

impl Job {
    pub fn title(&self) -> String {
        match self.items.as_slice() {
            [one] => one.target_name.clone(),
            many => format!("{} items", many.len()),
        }
    }

    /// "to prod-web:/var/www", "from staging:/srv", "in /home/u".
    pub fn route(&self) -> String {
        let src_dir = self.items.first().and_then(|i| i.src.parent()).map(|l| l.display()).unwrap_or_default();
        match (&self.op, &self.dest) {
            (Op::Delete, _) => format!("from {src_dir}"),
            (_, Some(d)) => match (self.items.first().map(|i| i.src.server().is_some()), d.server().is_some()) {
                (Some(true), false) => format!("from {src_dir} to {}", d.display()),
                _ => format!("to {}", d.display()),
            },
            (_, None) => String::new(),
        }
    }

    pub fn icon(&self) -> &'static str {
        let src_remote = self.items.first().is_some_and(|i| i.src.server().is_some());
        let dest_remote = self.dest.as_ref().is_some_and(|d| d.server().is_some());
        match self.op {
            Op::Delete => "user-trash-symbolic",
            _ if dest_remote && !src_remote => "shellship-upload-symbolic",
            _ if src_remote && !dest_remote => "shellship-download-symbolic",
            Op::Move => "edit-cut-symbolic",
            Op::Copy => "edit-copy-symbolic",
        }
    }

    pub fn bytes(&self) -> u64 {
        self.progress.borrow().bytes.load(Ordering::Relaxed)
    }

    pub fn files(&self) -> u64 {
        self.progress.borrow().files.load(Ordering::Relaxed)
    }

    /// Update the smoothed speed (called by the UI timer).
    pub fn sample_speed(&self) {
        let now = Instant::now();
        let bytes = self.bytes();
        if let Some((t, b)) = self.sample.get() {
            let dt = now.duration_since(t).as_secs_f64();
            if dt >= 0.2 {
                let v = bytes.saturating_sub(b) as f64 / dt;
                let s = self.speed.get();
                self.speed.set(if s == 0.0 { v } else { s * 0.7 + v * 0.3 });
                self.sample.set(Some((now, bytes)));
            }
        } else {
            self.sample.set(Some((now, bytes)));
        }
    }


    /// The speed limit that applies (bytes per second; 0 = none).
    fn limit(&self) -> u64 {
        let s = settings::get();
        let src_remote = self.items.first().is_some_and(|i| i.src.server().is_some());
        let dest_remote = self.dest.as_ref().is_some_and(|d| d.server().is_some());
        let kb = match (src_remote, dest_remote) {
            (false, true) => s.upload_limit,
            (true, false) => s.download_limit,
            (true, true) => s.upload_limit.max(s.download_limit),
            (false, false) => 0,
        };
        kb as u64 * 1000
    }
    /// Locations whose listings change when the job runs.
    fn touched(&self) -> Vec<Location> {
        let mut out: Vec<Location> = self.dest.iter().cloned().collect();
        if matches!(self.op, Op::Move | Op::Delete) {
            out.extend(self.items.iter().filter_map(|i| i.src.parent()));
        }
        out.dedup();
        out
    }
}

// ---- the queue ---------------------------------------------------------------------

type Listener = Box<dyn Fn() -> bool>;
type Refresher = Box<dyn Fn(&Location)>;

thread_local! {
    static JOBS: RefCell<Vec<Rc<Job>>> = const { RefCell::new(Vec::new()) };
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
    static TICKING: Cell<bool> = const { Cell::new(false) };
    static REFRESH: RefCell<Option<Refresher>> = const { RefCell::new(None) };
}

pub fn jobs() -> Vec<Rc<Job>> {
    JOBS.with(|j| j.borrow().clone())
}

/// Call `f` whenever jobs are added, removed or change state, and every
/// few hundred milliseconds while something runs. It returns false to stop.
pub fn listen(f: impl Fn() -> bool + 'static) {
    LISTENERS.with(|l| l.borrow_mut().push(Box::new(f)));
}

fn changed() {
    let listeners = LISTENERS.with(|l| std::mem::take(&mut *l.borrow_mut()));
    let kept: Vec<Listener> = listeners.into_iter().filter(|l| l()).collect();
    LISTENERS.with(|l| {
        let mut l = l.borrow_mut();
        let added = std::mem::take(&mut *l);
        *l = kept;
        l.extend(added);
    });
}

/// How the window reloads folders a finished job changed.
pub fn on_refresh(f: impl Fn(&Location) + 'static) {
    REFRESH.with(|r| *r.borrow_mut() = Some(Box::new(f)));
}


/// Apply changed speed limits to running jobs.
pub fn watch_settings() {
    settings::listen(|change| {
        if change == settings::Change::Transfers {
            for j in jobs() {
                j.progress.borrow().set_limit(j.limit());
            }
            changed();
            schedule();
        }
        true
    });
}
pub fn add(op: Op, items: Vec<Item>, dest: Option<Location>, trash: bool) -> Rc<Job> {
    let id = NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    let job = Rc::new(Job {
        id,
        op,
        items,
        dest,
        trash,
        state: RefCell::new(State::Queued),
        progress: RefCell::new(Arc::new(Progress::default())),
        total: Cell::new(None),
        attempts: Cell::new(0),
        started: Cell::new(None),
        finished: Cell::new(None),
        speed: Cell::new(0.0),
        current: Cell::new(0),
        sample: Cell::new(None),
    });
    JOBS.with(|j| j.borrow_mut().push(job.clone()));
    changed();
    schedule();
    job
}

fn running() -> usize {
    jobs().iter().filter(|j| matches!(*j.state.borrow(), State::Running | State::Paused)).count()
}

/// Start queued jobs while fewer than the limit run.
fn schedule() {
    let limit = settings::get().transfers_at_once.max(1) as usize;
    while running() < limit {
        let Some(next) = jobs().into_iter().find(|j| *j.state.borrow() == State::Queued) else { break };
        start(&next);
    }
    tick();
}

fn start(job: &Rc<Job>) {
    *job.state.borrow_mut() = State::Running;
    *job.progress.borrow_mut() = Arc::new(Progress::default());
    job.progress.borrow().set_limit(job.limit());
    job.started.set(Some(Instant::now()));
    job.finished.set(None);
    job.speed.set(0.0);
    job.sample.set(None);
    job.attempts.set(job.attempts.get() + 1);
    changed();
    let job = job.clone();
    crate::exec::spawn_local(async move {
        let result = execute(&job).await;
        let retries = settings::get().transfer_retries;
        let state = match result {
            Ok(()) => State::Done,
            Err(Failure::Stopped) => {
                remove_partial(&job).await;
                State::Stopped
            }
            Err(Failure::Error(e, retryable)) => {
                if retryable && job.attempts.get() <= retries && *job.state.borrow() != State::Stopped {
                    // Dropped connections are worth another try, after a pause.
                    *job.state.borrow_mut() = State::Queued;
                    changed();
                    crate::exec::sleep(Duration::from_secs(2 * job.attempts.get() as u64)).await;
                    if *job.state.borrow() == State::Queued {
                        start(&job);
                    }
                    return;
                }
                State::Failed(e)
            }
        };
        *job.state.borrow_mut() = state;
        job.finished.set(Some(Instant::now()));
        REFRESH.with(|r| {
            if let Some(f) = r.borrow().as_ref() {
                for loc in job.touched() {
                    f(&loc);
                }
            }
        });
        changed();
        schedule();
    });
}

/// While anything runs, tell the listeners a few times a second.
fn tick() {
    if TICKING.with(|t| t.replace(true)) {
        return;
    }
    crate::exec::every(Duration::from_millis(300), || {
        let active = jobs().iter().any(|j| *j.state.borrow() == State::Running);
        for j in jobs() {
            if *j.state.borrow() == State::Running {
                j.sample_speed();
            }
        }
        changed();
        if active {
            true
        } else {
            TICKING.with(|t| t.set(false));
            false
        }
    });
}

// ---- controls ------------------------------------------------------------------------

pub fn pause(job: &Job) {
    if *job.state.borrow() == State::Running {
        job.progress.borrow().pause();
        *job.state.borrow_mut() = State::Paused;
        changed();
    }
}

pub fn resume(job: &Job) {
    if *job.state.borrow() == State::Paused {
        job.progress.borrow().resume();
        *job.state.borrow_mut() = State::Running;
        job.sample.set(None);
        changed();
        tick();
    }
}

pub fn stop(job: &Job) {
    let st = job.state.borrow().clone();
    match st {
        State::Running | State::Paused => job.progress.borrow().cancel(),
        State::Queued => {
            *job.state.borrow_mut() = State::Stopped;
            changed();
        }
        _ => {}
    }
}

pub fn retry(job: &Rc<Job>) {
    if job.state.borrow().finished() {
        job.attempts.set(0);
        *job.state.borrow_mut() = State::Queued;
        changed();
        schedule();
    }
}

/// Start a waiting job now, even above the limit.
pub fn start_now(job: &Rc<Job>) {
    if *job.state.borrow() == State::Queued {
        start(job);
        tick();
    }
}

pub fn remove(job: &Job) {
    if job.state.borrow().finished() || *job.state.borrow() == State::Queued {
        JOBS.with(|j| j.borrow_mut().retain(|x| x.id != job.id));
        changed();
    }
}

pub fn pause_all() {
    for j in jobs() {
        pause(&j);
    }
}

pub fn resume_all() {
    for j in jobs() {
        resume(&j);
    }
}

pub fn clear_finished() {
    JOBS.with(|j| j.borrow_mut().retain(|x| !x.state.borrow().finished()));
    changed();
}

// ---- running a job -------------------------------------------------------------------

enum Failure {
    Stopped,
    /// Message, and whether a retry may help (the connection dropped).
    Error(String, bool),
}

fn fail(e: anyhow::Error) -> Failure {
    if transfer::is_cancelled(&e) {
        return Failure::Stopped;
    }
    let msg = format!("{e:#}");
    let lower = msg.to_ascii_lowercase();
    let retryable = ["connection", "broken pipe", "closed", "timed out", "reset"].iter().any(|w| lower.contains(w));
    Failure::Error(msg, retryable)
}

fn options() -> Options {
    Options { files: 128, ..Options::default() }
}

async fn execute(job: &Rc<Job>) -> Result<(), Failure> {
    let progress = job.progress.borrow().clone();
    // Totals for the progress bar.
    let total = size_of(&job.items).await;
    job.total.set(total);
    for (n, item) in job.items.iter().enumerate() {
        job.current.set(n);
        // (The gate itself runs on the I/O runtime: its speed limit sleeps on a tokio timer.)
        if progress.is_cancelled() {
            return Err(Failure::Stopped);
        }
        match job.op {
            Op::Delete => delete(item, job.trash, &progress).await?,
            Op::Copy | Op::Move => {
                let dest = job.dest.clone().expect("copy and move have a destination");
                let target = dest.join(&item.target_name);
                transfer_item(item, &target, job.op == Op::Move, &progress).await?;
            }
        }
    }
    Ok(())
}


/// After Stop: remove the half-written copy of the file that was being
/// transferred. Folders are left as they are (their finished files are fine).
async fn remove_partial(job: &Job) {
    let (Some(dest), Some(item)) = (&job.dest, job.items.get(job.current.get())) else { return };
    if item.is_dir || (job.op == Op::Move && item.src.server() == dest.server()) {
        return;
    }
    match dest.join(&item.target_name) {
        Location::Local(p) => {
            let _ = std::fs::remove_file(p);
        }
        Location::Remote { server, path } => {
            if let Ok(c) = crate::conn::get(&server).await {
                let _ = crate::rt::run(async move { c.session.remove(&path).await }).await;
            }
        }
    }
}
async fn size_of(items: &[Item]) -> Option<u64> {
    let mut total = 0u64;
    let mut local: Vec<PathBuf> = Vec::new();
    let mut remote: std::collections::HashMap<crate::vfs::Server, Vec<String>> = Default::default();
    for i in items {
        match (&i.src, i.is_dir) {
            (_, false) => total += i.size,
            (Location::Local(p), true) => local.push(p.clone()),
            (Location::Remote { server, path }, true) => remote.entry(server.clone()).or_default().push(path.clone()),
        }
    }
    if !local.is_empty() {
        total += crate::rt::blocking(move || shellship_core::ops::local_size(&local.iter().map(PathBuf::as_path).collect::<Vec<_>>())).await;
    }
    for (server, paths) in remote {
        let conn = crate::conn::get(&server).await.ok()?;
        total += crate::rt::run(async move { shellship_core::ops::remote_size(&conn.master, &paths).await }).await?;
    }
    Some(total)
}

async fn delete(item: &Item, trash: bool, progress: &Arc<Progress>) -> Result<(), Failure> {
    match &item.src {
        Location::Local(p) => {
            let (p, progress) = (p.clone(), progress.clone());
            crate::rt::blocking(move || -> anyhow::Result<()> {
                if trash {
                    crate::platform::get().trash(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?;
                } else if p.symlink_metadata()?.is_dir() {
                    std::fs::remove_dir_all(&p)?;
                } else {
                    std::fs::remove_file(&p)?;
                }
                progress.files.fetch_add(1, Ordering::Relaxed);
                Ok(())
            })
            .await
            .map_err(fail)
        }
        Location::Remote { server, path } => {
            let conn = crate::conn::get(server).await.map_err(|e| Failure::Error(e, true))?;
            let (path, progress) = (path.clone(), progress.clone());
            crate::rt::run(async move { shellship_core::ops::remove_tree(&conn.session, &path, &progress).await }).await.map_err(fail)
        }
    }
}

async fn pool_for(server: &crate::vfs::Server) -> Result<Pool, Failure> {
    let conn = crate::conn::get(server).await.map_err(|e| Failure::Error(e, true))?;
    crate::rt::run(async move { Pool::open(conn.master.clone(), 4).await }).await.map_err(fail)
}

fn tree_result(stats: anyhow::Result<transfer::TreeStats>) -> anyhow::Result<()> {
    let stats = stats?;
    match stats.errors.as_slice() {
        [] => Ok(()),
        [one] => anyhow::bail!("{one}"),
        [first, rest @ ..] => anyhow::bail!("{first} (and {} more errors)", rest.len()),
    }
}

async fn transfer_item(item: &Item, target: &Location, is_move: bool, progress: &Arc<Progress>) -> Result<(), Failure> {
    let o = options();
    let tar = settings::get().tar_folders;
    match (&item.src, target) {
        (Location::Local(src), Location::Local(dst)) => {
            let (src, dst, progress) = (src.clone(), dst.clone(), progress.clone());
            crate::rt::blocking(move || local_copy_or_move(&src, &dst, is_move, &progress)).await.map_err(fail)
        }
        (Location::Local(src), Location::Remote { server, path }) => {
            let pool = pool_for(server).await?;
            let (src, path, progress2, dir) = (src.clone(), path.clone(), progress.clone(), item.is_dir);
            crate::rt::run(async move {
                if dir && tar {
                    shellship_core::tarstream::put_tree(&pool.master, &src, &path, progress2).await
                } else if dir {
                    tree_result(transfer::put_tree(&pool, &src, &path, &o, &progress2).await)
                } else {
                    transfer::put_file(&pool, &src, &path, &o, &progress2).await.map(|_| ())
                }
            })
            .await
            .map_err(fail)?;
            if is_move {
                delete(item, false, progress).await?;
            }
            Ok(())
        }
        (Location::Remote { server, path }, Location::Local(dst)) => {
            let pool = pool_for(server).await?;
            let (path, dst, progress2, dir) = (path.clone(), dst.clone(), progress.clone(), item.is_dir);
            crate::rt::run(async move {
                if dir && tar {
                    shellship_core::tarstream::get_tree(&pool.master, &path, &dst, progress2).await
                } else if dir {
                    tree_result(transfer::get_tree(&pool, &path, &dst, &o, &progress2).await)
                } else {
                    transfer::get_file(&pool, &path, &dst, &o, &progress2).await.map(|_| ())
                }
            })
            .await
            .map_err(fail)?;
            if is_move {
                delete(item, false, progress).await?;
            }
            Ok(())
        }
        (Location::Remote { server: a, path: from }, Location::Remote { server: b, path: to }) if a == b => {
            let conn = crate::conn::get(a).await.map_err(|e| Failure::Error(e, true))?;
            let (from, to) = (from.clone(), to.clone());
            crate::rt::run(async move {
                if is_move {
                    conn.session.rename(&from, &to).await
                } else {
                    // Server-side copy: nothing crosses the network.
                    let cmd = format!("cp -a -- {} {}", shellship_core::ssh::shell_quote(&from), shellship_core::ssh::shell_quote(&to));
                    conn.master.exec(&cmd).await.map(|_| ())
                }
            })
            .await
            .map_err(fail)?;
            if let Some(size) = (!item.is_dir).then_some(item.size) {
                progress.bytes.fetch_add(size, Ordering::Relaxed);
            }
            Ok(())
        }
        (Location::Remote { .. }, Location::Remote { .. }) => {
            // Between two servers: through a temporary local folder.
            let tmp = std::env::temp_dir().join(format!("shellship-relay-{}-{}", std::process::id(), crate::util::unique()));
            std::fs::create_dir_all(&tmp).map_err(|e| fail(e.into()))?;
            let local = Location::Local(tmp.join(&item.target_name));
            let hop = Item { src: item.src.clone(), is_dir: item.is_dir, size: item.size, target_name: item.target_name.clone() };
            let r = async {
                Box::pin(transfer_item(&hop, &local, false, progress)).await?;
                let back = Item { src: local.clone(), ..hop.clone() };
                Box::pin(transfer_item(&back, target, false, progress)).await?;
                if is_move {
                    delete(item, false, progress).await?;
                }
                Ok(())
            }
            .await;
            let _ = std::fs::remove_dir_all(&tmp);
            r
        }
    }
}

/// Copy (or move) a local file or tree, keeping times and permissions.
fn local_copy_or_move(src: &Path, dst: &Path, is_move: bool, progress: &Progress) -> anyhow::Result<()> {
    if is_move {
        match std::fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            // Another file system: copy, then delete.
            Err(e) if e.raw_os_error() == Some(18) => {}
            Err(e) => return Err(anyhow::anyhow!("{}: {e}", src.display())),
        }
    }
    copy_tree(src, dst, progress)?;
    if is_move {
        if src.symlink_metadata()?.is_dir() {
            std::fs::remove_dir_all(src)?;
        } else {
            std::fs::remove_file(src)?;
        }
    }
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path, progress: &Progress) -> anyhow::Result<()> {
    // Pause and stop between files (blocking code cannot await the gate).
    while progress.is_paused() && !progress.is_cancelled() {
        std::thread::sleep(Duration::from_millis(100));
    }
    if progress.is_cancelled() {
        return Err(transfer::Cancelled.into());
    }
    let meta = src.symlink_metadata().map_err(|e| anyhow::anyhow!("{}: {e}", src.display()))?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        let _ = std::fs::remove_file(dst);
        std::os::unix::fs::symlink(target, dst)?;
    } else if meta.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()), progress)?;
        }
        std::fs::set_permissions(dst, meta.permissions())?;
    } else {
        let n = std::fs::copy(src, dst).map_err(|e| anyhow::anyhow!("{} → {}: {e}", src.display(), dst.display()))?;
        progress.bytes.fetch_add(n, Ordering::Relaxed);
        progress.files.fetch_add(1, Ordering::Relaxed);
        if let Ok(t) = meta.modified() {
            let _ = std::fs::File::options().write(true).open(dst).and_then(|f| f.set_modified(t));
        }
    }
    Ok(())
}

/// "name 2.ext", "name 3.ext"… the first that is not in `taken`.
pub fn keep_both_name(name: &str, taken: &std::collections::HashSet<String>) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2..).map(|n| format!("{stem} {n}{ext}")).find(|c| !taken.contains(c)).expect("some free name")
}

/// "m:ss" or "h:mm:ss".
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The status line of a job.
pub fn status(job: &Job) -> String {
    let bytes = job.bytes();
    let files = job.files();
    let amount = match job.total.get() {
        Some(t) if t > 0 => format!("{} of {}", crate::fmt::human_size(bytes.min(t)), crate::fmt::human_size(t)),
        _ if job.op == Op::Delete => format!("{files} deleted"),
        _ => crate::fmt::human_size(bytes),
    };
    match &*job.state.borrow() {
        State::Queued if job.attempts.get() > 0 => format!("Waiting to retry (attempt {} failed)", job.attempts.get()),
        State::Queued => "Waiting".into(),
        State::Running => {
            if job.total.get().is_none() && bytes == 0 && job.op != Op::Delete {
                return "Preparing…".into();
            }
            let mut s = amount;
            let speed = job.speed.get();
            if speed > 1.0 && job.op != Op::Delete {
                s.push_str(&format!(" · {}/s", crate::fmt::human_size(speed as u64)));
                if let Some(t) = job.total.get() {
                    s.push_str(&format!(" · {} left", duration(t.saturating_sub(bytes) as f64 / speed)));
                }
            }
            if files > 1 {
                s.push_str(&format!(" · {files} files"));
            }
            s
        }
        State::Paused => format!("Paused · {amount}"),
        State::Done => {
            let took = match (job.started.get(), job.finished.get()) {
                (Some(a), Some(b)) => format!(" in {}", duration(b.duration_since(a).as_secs_f64())),
                _ => String::new(),
            };
            let what = if job.op == Op::Delete { format!("{files} deleted") } else { crate::fmt::human_size(bytes) };
            format!("Done · {what}{took}")
        }
        State::Failed(e) => format!("Failed: {e}"),
        State::Stopped => "Stopped".into(),
    }
}

/// How far the job is, when its total is known.
pub fn fraction(job: &Job) -> Option<f64> {
    let t = job.total.get()?;
    (t > 0).then(|| (job.bytes() as f64 / t as f64).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_both() {
        let taken: std::collections::HashSet<String> = ["a.txt", "a 2.txt", "dir", ".env"].iter().map(|s| s.to_string()).collect();
        assert_eq!(keep_both_name("a.txt", &taken), "a 3.txt");
        assert_eq!(keep_both_name("dir", &taken), "dir 2");
        assert_eq!(keep_both_name(".env", &taken), ".env 2");
    }

    #[test]
    fn local_copy_and_move() {
        let base = std::env::temp_dir().join(format!("shellship-jobs-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), b"hello").unwrap();
        std::fs::write(src.join("sub/b.bin"), vec![7u8; 1000]).unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        let p = Progress::default();
        local_copy_or_move(&src, &base.join("copy"), false, &p).unwrap();
        assert_eq!(std::fs::read(base.join("copy/sub/b.bin")).unwrap().len(), 1000);
        assert_eq!(std::fs::read_link(base.join("copy/link")).unwrap(), PathBuf::from("a.txt"));
        assert_eq!(p.bytes.load(Ordering::Relaxed), 1005);
        local_copy_or_move(&base.join("copy"), &base.join("moved"), true, &p).unwrap();
        assert!(!base.join("copy").exists());
        assert!(base.join("moved/a.txt").exists());
        std::fs::remove_dir_all(base).unwrap();
    }
}
