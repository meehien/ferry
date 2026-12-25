//! The transfer queue: copy, move and delete jobs, run a few at a time, with
//! pause/resume, stop, retry (automatic for dropped connections) and live
//! progress. The transfers panel and the activity bar show it.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::Context;
use shellship_core::archive::{self, Format};
use shellship_core::os::{self, MetadataExt};
use shellship_core::place::LocalFile;
use shellship_core::rules::{Replace, Rules};
use shellship_core::sftp::says_lost;
use shellship_core::transfer::{self, Finished, Options, Pool, Progress};

use crate::afterwards;
use crate::log;
use crate::properties::Properties;
use crate::queuefile;
use crate::settings;
use crate::vfs::Location;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Copy,
    Move,
    Delete,
    /// Permissions and owners, of everything in folders too.
    Properties,
    /// All items into one archive, which is the destination itself.
    Compress,
    /// Each item is an archive, and the destination the folder for what is in it.
    Extract,
}

impl Op {
    /// A command does it, which tells little about how far it is.
    fn archive(self) -> bool {
        matches!(self, Op::Compress | Op::Extract)
    }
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
    /// What [`Op::Properties`] changes.
    properties: Option<Properties>,
    /// Which files are copied, and what they get.
    rules: Arc<Rules>,
    /// One of those that keep a folder in sync: it is compared again at the next start.
    quiet: bool,
    /// Every single thing that went wrong, when there are several.
    pub errors: RefCell<Vec<String>>,
    pub state: RefCell<State>,
    pub progress: RefCell<Arc<Progress>>,
    /// Total bytes, once known.
    pub total: Cell<Option<u64>>,
    pub attempts: Cell<u32>,
    pub started: Cell<Option<Instant>>,
    pub finished: Cell<Option<Instant>>,
    /// Smoothed bytes per second, and the last sample it was computed from.
    pub speed: Cell<f64>,
    /// A task is at work on it. A paused job without one waits for the user.
    live: Cell<bool>,
    /// KB/s for this job alone; 0: none. None: as in the settings.
    own_limit: Cell<Option<u32>>,
    /// For the queue's file, see [`queuefile::fixed`].
    text: OnceCell<Option<String>>,
    done: RefCell<Done>,
    sample: Cell<Option<(Instant, u64)>>,
}

/// What the next try of a job does not need to do again.
#[derive(Default)]
struct Done {
    /// So many items had their turn.
    items: usize,
    /// Of the ones that are complete.
    bytes: u64,
    files: u64,
    /// The items that are complete in part. One before `items` had errors, and
    /// is tried again.
    parts: BTreeMap<usize, Part>,
    /// The connection was lost before.
    broke: bool,
}

#[derive(Default)]
struct Part {
    /// Its files that are complete.
    within: Arc<Finished>,
    /// On its way from one server to another.
    relay: Option<Relay>,
    /// It is all there. What is left of a move is the original.
    copied: bool,
}

impl Done {
    fn again(&self) -> Vec<usize> {
        self.parts.range(..self.items).map(|p| *p.0).collect()
    }

    fn part(&mut self, item: usize) -> &mut Part {
        self.parts.entry(item).or_default()
    }
}

/// The copy on this computer; removed when this is dropped.
struct Relay {
    folder: PathBuf,
    /// It is complete.
    fetched: bool,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Job {
    pub fn title(&self) -> String {
        match self.items.as_slice() {
            _ if self.op == Op::Compress => self.dest.as_ref().map(Location::name).unwrap_or_default(),
            [one] => one.target_name.clone(),
            many => format!("{} items", many.len()),
        }
    }

    /// "to prod-web:/var/www", "from staging:/srv", "in /home/u".
    pub fn route(&self) -> String {
        let src_dir = self.items.first().and_then(|i| i.src.parent()).map(|l| l.display()).unwrap_or_default();
        match (&self.op, &self.dest) {
            (Op::Delete, _) => format!("from {src_dir}"),
            (Op::Properties | Op::Compress | Op::Extract, _) => format!("in {src_dir}"),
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
            Op::Properties => "document-properties-symbolic",
            Op::Compress | Op::Extract => "package-x-generic-symbolic",
            _ if dest_remote && !src_remote => "shellship-upload-symbolic",
            _ if src_remote && !dest_remote => "shellship-download-symbolic",
            Op::Move => "edit-cut-symbolic",
            Op::Copy => "edit-copy-symbolic",
        }
    }

    /// Before the title, for all but plain copies.
    pub fn verb(&self) -> &'static str {
        match self.op {
            Op::Copy => "",
            Op::Move => "Move · ",
            Op::Delete => "Delete · ",
            Op::Properties => "Permissions · ",
            Op::Compress => "Compress · ",
            Op::Extract => "Extract · ",
        }
    }

    /// A single command at work on the server goes on or stops.
    pub fn can_pause(&self) -> bool {
        !self.op.archive() && self.op != Op::Properties
    }

    pub fn bytes(&self) -> u64 {
        self.progress.borrow().bytes.load(Ordering::Relaxed)
    }

    /// With what earlier tries have left.
    fn there(&self) -> u64 {
        self.bytes() + self.progress.borrow().skipped.load(Ordering::Relaxed)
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
        if self.op.archive() {
            return 0;
        }
        if let Some(kb) = self.own_limit.get() {
            return kb as u64 * 1000;
        }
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

    /// Waiting for its turn or for the user.
    pub fn waits(&self) -> bool {
        !self.live.get() && matches!(*self.state.borrow(), State::Queued | State::Paused)
    }

    fn uses_a_server(&self) -> bool {
        self.dest.iter().chain(self.items.iter().map(|i| &i.src)).any(|l| l.server().is_some())
    }

    /// Locations whose listings change when the job runs.
    fn touched(&self) -> Vec<Location> {
        let mut out: Vec<Location> = self.dest.iter().filter_map(|d| if self.op == Op::Compress { d.parent() } else { Some(d.clone()) }).collect();
        if matches!(self.op, Op::Move | Op::Delete | Op::Properties) {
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
    /// The queue is kept for the next start.
    static KEPT: Cell<bool> = const { Cell::new(false) };
    static SAVING: Cell<bool> = const { Cell::new(false) };
    /// It changed since it was saved.
    static UNSAVED: Cell<bool> = const { Cell::new(false) };
    static SAVED: Cell<u64> = const { Cell::new(0) };
    static CLOSING: Cell<bool> = const { Cell::new(false) };
}

pub fn jobs() -> Vec<Rc<Job>> {
    JOBS.with(|j| j.borrow().clone())
}

/// In the order for a list: at work, waiting (the next one first), finished
/// (the last one first).
pub fn shown() -> Vec<Rc<Job>> {
    let (waiting, rest): (Vec<_>, Vec<_>) = jobs().into_iter().partition(|j| j.waits());
    let (finished, mut all): (Vec<_>, Vec<_>) = rest.into_iter().partition(|j| j.state.borrow().finished());
    all.extend(waiting);
    all.extend(finished.into_iter().rev());
    all
}

/// Call `f` whenever jobs are added, removed or change state, and every
/// few hundred milliseconds while something runs. It returns false to stop.
pub fn listen(f: impl Fn() -> bool + 'static) {
    LISTENERS.with(|l| l.borrow_mut().push(Box::new(f)));
}

/// Something changed that the next start should know.
fn changed() {
    save();
    announce();
}

/// Something else that the main window shows is different, too.
pub(crate) fn announce() {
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

/// All of the items; uploads get the permissions of the settings.
pub fn add(op: Op, items: Vec<Item>, dest: Option<Location>, trash: bool) -> Rc<Job> {
    let rules = match (&dest, items.first()) {
        (Some(d), Some(i)) => crate::copying::everything(crate::copying::normal(i.src.server(), d)),
        _ => Rules::default(),
    };
    enqueue(op, items, dest, trash, None, rules)
}

/// A part of what keeps a folder in sync. It is not in the queue's file, and no
/// notification tells of its end.
pub async fn quietly(op: Op, items: Vec<Item>, dest: Option<Location>, trash: bool, rules: Rules) -> Ended {
    let mut job = new_job(op, items, dest, trash, None, rules);
    Rc::get_mut(&mut job).expect("nobody else has it yet").quiet = true;
    put(&job);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (j, tx) = (job.clone(), Cell::new(Some(tx)));
    listen(move || {
        let state = j.state.borrow().clone();
        // A job that was removed from the list ends as well.
        if !state.finished() && jobs().iter().any(|other| other.id == j.id) {
            return true;
        }
        if let Some(tx) = tx.take() {
            let _ = tx.send(state);
        }
        false
    });
    let state = rx.await.unwrap_or(State::Stopped);
    remove(&job);
    let why = match state {
        State::Failed(why) => Some(why),
        State::Stopped => Some("It was stopped".into()),
        _ => None,
    };
    let mut errors = job.errors.take();
    if errors.is_empty() {
        errors.extend(why.clone());
    }
    Ended { files: job.files(), bytes: job.bytes(), why, errors }
}

/// How a job of [`quietly`] ended.
pub struct Ended {
    pub files: u64,
    /// That were sent or received.
    pub bytes: u64,
    /// None: it went well.
    pub why: Option<String>,
    /// Every single thing that went wrong.
    pub errors: Vec<String>,
}

pub fn add_with(op: Op, items: Vec<Item>, dest: Location, rules: Rules) -> Rc<Job> {
    enqueue(op, items, Some(dest), false, None, rules)
}

/// Pack `items`, which are in one folder, into the new file `archive` there.
pub fn compress(items: Vec<Item>, archive: Location) -> Rc<Job> {
    enqueue(Op::Compress, items, Some(archive), false, None, Rules::default())
}

/// Extract these archives into the folder `dest` of the same computer.
pub fn extract(items: Vec<Item>, dest: Location) -> Rc<Job> {
    enqueue(Op::Extract, items, Some(dest), false, None, Rules::default())
}

pub fn add_properties(items: Vec<Item>, properties: Properties) -> Rc<Job> {
    enqueue(Op::Properties, items, None, false, Some(properties), Rules::default())
}

fn enqueue(op: Op, items: Vec<Item>, dest: Option<Location>, trash: bool, properties: Option<Properties>, rules: Rules) -> Rc<Job> {
    let job = new_job(op, items, dest, trash, properties, rules);
    put(&job);
    job
}

fn put(job: &Rc<Job>) {
    JOBS.with(|j| j.borrow_mut().push(job.clone()));
    changed();
    schedule();
}

fn new_job(op: Op, items: Vec<Item>, dest: Option<Location>, trash: bool, properties: Option<Properties>, rules: Rules) -> Rc<Job> {
    let id = NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    Rc::new(Job {
        id,
        op,
        items,
        dest,
        trash,
        properties,
        rules: Arc::new(rules),
        quiet: false,
        errors: RefCell::default(),
        state: RefCell::new(State::Queued),
        progress: RefCell::new(Arc::new(Progress::default())),
        total: Cell::new(None),
        attempts: Cell::new(0),
        started: Cell::new(None),
        finished: Cell::new(None),
        speed: Cell::new(0.0),
        live: Cell::new(false),
        own_limit: Cell::new(None),
        text: OnceCell::new(),
        done: RefCell::default(),
        sample: Cell::new(None),
    })
}

fn running() -> usize {
    jobs().iter().filter(|j| j.live.get()).count()
}

/// Start queued jobs while fewer than the limit run.
fn schedule() {
    // Nothing starts any more, so that one that waits would be the next for ever.
    if CLOSING.get() {
        return;
    }
    let limit = settings::get().transfers_at_once.max(1) as usize;
    while running() < limit {
        let Some(next) = jobs().into_iter().find(|j| *j.state.borrow() == State::Queued) else { break };
        start(&next);
    }
    tick();
}

fn start(job: &Rc<Job>) {
    if CLOSING.get() {
        return;
    }
    job.live.set(true);
    *job.state.borrow_mut() = State::Running;
    *job.progress.borrow_mut() = Arc::new(Progress::default());
    job.progress.borrow().set_limit(job.limit());
    if job.attempts.get() == 0 {
        job.started.set(Some(Instant::now()));
    }
    job.finished.set(None);
    job.errors.take();
    job.speed.set(0.0);
    job.sample.set(None);
    job.attempts.set(job.attempts.get() + 1);
    changed();
    let job = job.clone();
    crate::exec::spawn_local(async move {
        let progress = job.progress.borrow().clone();
        let stopped = async {
            // What only this computer does ends by itself.
            if !job.uses_a_server() {
                std::future::pending().await
            }
            progress.stopped().await;
            crate::exec::sleep(TIDY).await;
        };
        let result = tokio::select! {
            r = execute(&job) => r,
            // The server does not answer, and what is left to do goes on until the connection has ended.
            () = stopped => Err(Failure::Stopped),
        };
        job.live.set(false);
        if CLOSING.get() {
            return;
        }
        let retries = settings::get().transfer_retries;
        let state = match result {
            Ok(()) => State::Done,
            Err(Failure::Stopped) => State::Stopped,
            Err(Failure::Several(errors)) => {
                let e = FileErrors(errors);
                let short = e.to_string();
                *job.errors.borrow_mut() = e.0;
                State::Failed(short)
            }
            Err(Failure::Error(e, retryable)) => {
                // Only tries that came no further count.
                if progress.has_kept() {
                    job.attempts.set(1);
                }
                job.done.borrow_mut().broke |= retryable;
                if retryable && job.attempts.get() <= retries && *job.state.borrow() != State::Stopped {
                    // Dropped connections are worth another try, after a pause.
                    log::transfer(true, format!("Lost the connection, and tries again: {}{} {}\n{e}", job.verb(), job.title(), job.route()));
                    *job.state.borrow_mut() = State::Queued;
                    changed();
                    crate::exec::sleep(before_next(job.attempts.get())).await;
                    if *job.state.borrow() == State::Queued {
                        start(&job);
                    }
                    return;
                }
                State::Failed(e)
            }
        };
        if !matches!(state, State::Failed(_)) {
            job.done.take();
        }
        write_down(&job, &state);
        let failed = match state {
            State::Failed(_) => Some(true),
            State::Stopped => None,
            _ => Some(false),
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
        if !job.quiet {
            afterwards::count(failed, busy() == 0);
        }
    });
}

/// The user took the last job out of the queue: nothing follows.
fn none_left() {
    if busy() == 0 {
        afterwards::count(None, true);
    }
}

/// How a job ended, for the log. Items that went well have their own lines.
fn write_down(job: &Job, state: &State) {
    let what = format!("{}{} {}", job.verb(), job.title(), job.route());
    match state {
        State::Failed(e) => {
            let errors = job.errors.borrow();
            log::transfer(true, format!("Failed: {what}\n{e}"));
            for e in errors.iter().skip(1) {
                log::transfer(true, e.clone());
            }
        }
        State::Stopped => log::transfer(false, format!("Stopped: {what}")),
        State::Done if job.op == Op::Compress => log::transfer(false, format!("Packed {} into {}", names(&job.items), job.dest.as_ref().map(Location::display).unwrap_or_default())),
        State::Done if job.op == Op::Properties => log::transfer(false, format!("Changed: {what}")),
        _ => {}
    }
}

fn names(items: &[Item]) -> String {
    match items {
        [one] => one.src.display(),
        many => format!("{} items", many.len()),
    }
}

/// Jobs that run, or wait for their turn.
pub fn busy() -> usize {
    jobs().iter().filter(|j| j.live.get() || *j.state.borrow() == State::Queued).count()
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
        announce();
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
    let state = job.state.borrow().clone();
    match state {
        State::Running if job.can_pause() => job.progress.borrow().pause(),
        State::Queued => {}
        _ => return,
    }
    *job.state.borrow_mut() = State::Paused;
    changed();
    schedule();
    none_left();
}

pub fn resume(job: &Job) {
    if job.waits() {
        *job.state.borrow_mut() = State::Queued;
        changed();
        schedule();
    } else if *job.state.borrow() == State::Paused {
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
        State::Running | State::Paused if job.live.get() => job.progress.borrow().cancel(),
        State::Queued | State::Paused => {
            *job.state.borrow_mut() = State::Stopped;
            job.done.take();
            changed();
            schedule();
            none_left();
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
    if job.waits() {
        start(job);
        tick();
    }
}

pub fn remove(job: &Job) {
    if job.waits() {
        stop(job);
    }
    if job.state.borrow().finished() || *job.state.borrow() == State::Stopped {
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

// ---- a waiting job's menu --------------------------------------------------------------

/// Limits to choose from, in KB/s.
const LIMITS: [u32; 8] = [100, 500, 1000, 2000, 5000, 10_000, 50_000, 0];

/// An entry of a job's menu.
#[derive(Debug, PartialEq)]
pub struct Entry {
    /// For [`act`]. Those that begin with "limit:" belong in a submenu "Speed Limit".
    pub id: String,
    pub label: String,
    /// One of the limits: is it the present one?
    pub chosen: Option<bool>,
}

/// What can be done with a job besides the buttons of its row.
pub fn menu(job: &Job) -> Vec<Entry> {
    let mut all = Vec::new();
    if job.waits() {
        let (before, after) = beside(job);
        for (id, label, possible) in [("first", "Move to the Top", before.is_some()), ("up", "Move Up", before.is_some()), ("down", "Move Down", after.is_some()), ("last", "Move to the Bottom", after.is_some())] {
            if possible {
                all.push(Entry { id: id.into(), label: label.into(), chosen: None });
            }
        }
    }
    let far = job.items.iter().map(|i| &i.src).chain(&job.dest).any(|l| l.server().is_some());
    if far && matches!(job.op, Op::Copy | Op::Move) && !job.state.borrow().finished() {
        let now = job.own_limit.get();
        all.push(Entry { id: "limit:".into(), label: "As in the Settings".into(), chosen: Some(now.is_none()) });
        all.extend(LIMITS.map(|kb| Entry { id: format!("limit:{kb}"), label: limit_label(kb), chosen: Some(now == Some(kb)) }));
    }
    all
}

fn limit_label(kb: u32) -> String {
    match kb {
        0 => "No Limit".into(),
        kb if kb >= 1000 => format!("{} MB/s", kb / 1000),
        kb => format!("{kb} KB/s"),
    }
}

/// The places in the queue of the waiting jobs before and after this one.
fn beside(job: &Job) -> (Option<usize>, Option<usize>) {
    let all = jobs();
    let Some(at) = all.iter().position(|j| j.id == job.id) else { return (None, None) };
    (all[..at].iter().rposition(|j| j.waits()), all[at + 1..].iter().position(|j| j.waits()).map(|n| at + 1 + n))
}

pub fn act(job: &Job, id: &str) {
    if let Some(kb) = id.strip_prefix("limit:") {
        job.own_limit.set(kb.parse().ok());
        job.progress.borrow().set_limit(job.limit());
        changed();
        return;
    }
    let (before, after) = beside(job);
    if !job.waits() {
        return;
    }
    JOBS.with(|all| {
        let mut all = all.borrow_mut();
        let Some(at) = all.iter().position(|j| j.id == job.id) else { return };
        let to = match id {
            "first" => Some(0),
            "up" => before,
            "down" => after,
            "last" => Some(all.len() - 1),
            _ => None,
        };
        if let Some(to) = to {
            let j = all.remove(at);
            all.insert(to, j);
        }
    });
    changed();
}

// ---- from one start to the next ---------------------------------------------------------

/// Take over what an earlier ShellShip left, paused, and keep the queue for the
/// next one from now on. Returns how many there are. (Once, at startup.)
pub fn restore() -> usize {
    let (saved, left) = queuefile::take_over();
    let count = saved.len();
    for s in saved {
        let mut rules = s.rules;
        // What the last run has copied is there with its size and time. (On one
        // server a command copies, which knows no such rule.)
        let one_server = s.dest.as_ref().and_then(Location::server).is_some_and(|d| s.items.iter().any(|i| i.src.server() == Some(d)));
        if s.begun && s.op != Op::Delete && !one_server && rules.replace == Replace::All {
            rules.replace = Replace::Different;
        }
        let job = new_job(s.op, s.items, s.dest, s.trash, None, rules);
        job.own_limit.set(s.limit);
        *job.done.borrow_mut() = Done { items: s.done, parts: s.again.into_iter().map(|n| (n, Part::default())).collect(), ..Done::default() };
        *job.state.borrow_mut() = s.error.map_or(State::Paused, State::Failed);
        JOBS.with(|j| j.borrow_mut().push(job));
    }
    KEPT.set(true);
    if count > 0 && write(&queue_text()).is_ok() {
        left.forget();
        announce();
    }
    count
}

/// All that is not finished, for the file. Changes of permissions are left out:
/// what they had done cannot be told later.
fn queue_text() -> String {
    let mut out = String::new();
    for (n, j) in jobs().iter().enumerate() {
        let state = j.state.borrow().clone();
        if matches!(state, State::Done | State::Stopped) || j.op == Op::Properties || j.quiet {
            continue;
        }
        let Some(fixed) = j.text.get_or_init(|| queuefile::fixed(j.op, &j.items, j.dest.as_ref(), j.trash, &j.rules)) else { continue };
        let error = if let State::Failed(e) = &state { Some(e.as_str()) } else { None };
        // It may have begun in an earlier run, too.
        let begun = j.attempts.get() > 0 || j.done.borrow().items > 0 || j.rules.replace == Replace::Different;
        out.push_str(&format!("[{n}]\n{fixed}{}\n", queuefile::changing(j.done.borrow().items, &j.done.borrow().again(), begun, j.own_limit.get(), error)));
    }
    out
}

fn next_number() -> u64 {
    SAVED.set(SAVED.get() + 1);
    SAVED.get()
}

fn write(text: &str) -> std::io::Result<()> {
    queuefile::write(next_number(), text)
}

/// One write at a time; what changes meanwhile goes in the next one.
fn save() {
    if !KEPT.get() {
        return;
    }
    UNSAVED.set(true);
    if SAVING.replace(true) {
        return;
    }
    crate::exec::spawn_local(async {
        while UNSAVED.replace(false) && KEPT.get() {
            let (number, text) = (next_number(), queue_text());
            if let Err(e) = crate::rt::blocking(move || queuefile::write(number, &text)).await {
                log::transfer(true, format!("The queue was not saved: {e}"));
            }
        }
        SAVING.set(false);
    });
}

/// What to ask before quitting: a title and a text. None: nothing runs or waits.
pub fn quit_question() -> Option<(String, String)> {
    let n = busy();
    let properties = jobs().iter().filter(|j| j.op == Op::Properties && (j.live.get() || *j.state.borrow() == State::Queued)).count();
    let kept = "At the next start they are in the transfers again, paused.";
    let text = match properties {
        _ if !KEPT.get() => "They will be stopped.".into(),
        0 => kept.into(),
        p if p == n => "Changes of permissions and owners are stopped, and not done again.".into(),
        _ => format!("{kept} Changes of permissions and owners are stopped, and not done again."),
    };
    (n > 0).then(|| (format!("Quit During {n} Transfer{}?", if n == 1 { "" } else { "s" }), text))
}

/// At quit: save the queue, then let the transfers break off, so that large
/// files can go on from there. Waits up to two seconds for them.
pub fn quit() {
    if CLOSING.replace(true) {
        return;
    }
    if KEPT.replace(false) {
        let _ = write(&queue_text());
    }
    for j in jobs().iter().filter(|j| j.live.get()) {
        if !j.can_pause() {
            j.progress.borrow().cancel();
        }
        j.progress.borrow().leave();
    }
    let at_work = WORK.0.lock().unwrap();
    let _ = WORK.1.wait_timeout_while(at_work, Duration::from_secs(2), |n| *n > 0);
}

/// After a test has closed the program.
#[doc(hidden)]
pub fn goes_on() {
    CLOSING.set(false);
}

/// Parts of transfers that run now.
static WORK: (std::sync::Mutex<usize>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

struct Work;

impl Work {
    fn begin() -> Work {
        *WORK.0.lock().unwrap() += 1;
        Work
    }

    /// Like [`crate::rt::run`].
    async fn run<T: Send + 'static>(f: impl Future<Output = T> + Send + 'static) -> T {
        crate::rt::run(async move {
            let _work = Work::begin();
            f.await
        })
        .await
    }

    /// Like [`crate::rt::blocking`].
    async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        crate::rt::blocking(move || {
            let _work = Work::begin();
            f()
        })
        .await
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        *WORK.0.lock().unwrap() -= 1;
        WORK.1.notify_all();
    }
}

// ---- running a job -------------------------------------------------------------------

/// Before the next try: short at first, and long enough together for a router that restarts.
pub(crate) fn before_next(attempt: u32) -> Duration {
    Duration::from_secs(1u64.checked_shl(attempt).unwrap_or(u64::MAX).min(60))
}

/// A stopped transfer has this time to take away its temporary files.
const TIDY: Duration = Duration::from_secs(1);

enum Failure {
    Stopped,
    /// Message, and whether a retry may help (the connection dropped).
    Error(String, bool),
    /// Some files or folders, while the others went well.
    Several(Vec<String>),
}

/// What went wrong with one item. The others still have their turn, unless they
/// would end in the same way.
fn fail(e: anyhow::Error) -> Failure {
    let full = |c: &(dyn std::error::Error + 'static)| {
        use std::io::ErrorKind::*;
        c.downcast_ref::<std::io::Error>().is_some_and(|e| matches!(e.kind(), StorageFull | QuotaExceeded | ReadOnlyFilesystem))
    };
    let all = transfer::has_lost(&e) || e.chain().any(full);
    match fail_all(e) {
        Failure::Error(message, false) if !all && !says_lost(&message) => Failure::Several(vec![message]),
        other => other,
    }
}

/// The whole job ends with this.
fn fail_all(e: anyhow::Error) -> Failure {
    if transfer::is_cancelled(&e) {
        return Failure::Stopped;
    }
    let e = match e.downcast::<FileErrors>() {
        Ok(several) => return Failure::Several(several.0),
        Err(e) => e,
    };
    let msg = format!("{e:#}");
    let retryable = (transfer::has_lost(&e) || says_lost(&msg)) && transfer::broke_off(&e);
    Failure::Error(msg, retryable)
}

/// The server's connection; it is opened again when it was lost.
async fn connect(server: &crate::vfs::Server) -> Result<Arc<crate::conn::Conn>, Failure> {
    crate::conn::get(server).await.map_err(|e| {
        let lost = says_lost(&e);
        Failure::Error(e, lost)
    })
}

fn options(server: Option<&crate::vfs::Server>, within: &Arc<Finished>, rules: &Arc<Rules>) -> Options {
    Options { files: 128, rules: rules.clone(), temporary: crate::options::on_server(server, "temporary-names"), finished: Some(within.clone()), ..Options::default() }
}

async fn execute(job: &Rc<Job>) -> Result<(), Failure> {
    let progress = job.progress.borrow().clone();
    if let Some(p) = &job.properties {
        let errors = p.run(&progress).await.map_err(fail_all)?;
        return if errors.is_empty() { Ok(()) } else { Err(Failure::Several(errors)) };
    }
    if job.op == Op::Compress {
        return compress_all(job, &progress).await;
    }
    let (done, mut work) = { let d = job.done.borrow(); (d.items, d.again()) };
    work.extend(done..job.items.len());
    // Totals for the progress bar. Items that were moved have no size any more.
    if done == 0 || job.total.get().is_none() {
        // An archive is read once for its list and once to extract it.
        let twice = job.op == Op::Extract || job.dest.as_ref().is_some_and(|d| job.items.iter().any(|i| i.src.server().is_some() && d.server().is_some() && i.src.server() != d.server()));
        let before = job.done.borrow().bytes;
        if job.op != Op::Extract || job.items.iter().all(|i| Format::of(&i.src.name()).is_some_and(|f| f.0.counts())) {
            job.total.set(size_of(&work.iter().map(|n| job.items[*n].clone()).collect::<Vec<_>>(), &job.rules).await.map(|t| before + if twice { 2 * t } else { t }));
        }
    }
    progress.skip(job.done.borrow().bytes);
    progress.files.fetch_add(job.done.borrow().files, Ordering::Relaxed);
    let mut errors = Vec::new();
    for n in work {
        let item = &job.items[n];
        let before = (job.there(), job.files());
        // (The gate itself runs on the I/O runtime: its speed limit sleeps on a tokio timer.)
        if progress.is_cancelled() {
            return Err(Failure::Stopped);
        }
        let result = execute_item(job, n, &progress).await;
        {
            let mut d = job.done.borrow_mut();
            match result {
                Ok(()) => {
                    log::transfer(false, item_text(job, item, job.there() - before.0));
                    d.parts.remove(&n);
                    d.bytes += job.there() - before.0;
                    d.files += job.files() - before.1;
                    progress.keep();
                }
                Err(Failure::Several(some)) => {
                    let name = item.src.name();
                    errors.extend(some.into_iter().map(|e| if job.items.len() == 1 || e.contains(&name) { e } else { format!("{name}: {e}") }));
                    d.part(n);
                }
                Err(e) => return Err(e),
            }
            d.items = d.items.max(n + 1);
        }
        save();
    }
    if errors.is_empty() { Ok(()) } else { Err(Failure::Several(errors)) }
}

/// The server where a job with archives works, and paths there.
async fn place_of(l: &Location) -> Result<(Option<Arc<crate::conn::Conn>>, PathBuf), Failure> {
    match l {
        Location::Local(p) => Ok((None, p.clone())),
        Location::Remote { server, path } => Ok((Some(connect(server).await?), path.into())),
    }
}

async fn compress_all(job: &Job, progress: &Arc<Progress>) -> Result<(), Failure> {
    let archive = job.dest.as_ref().expect("it has a destination");
    let format = Format::of(&archive.name()).ok_or_else(|| Failure::Error("This is no name for an archive".into(), false))?.0;
    if format.counts() {
        job.total.set(size_of(&job.items, &job.rules).await);
    }
    let dir = job.items.first().and_then(|i| i.src.parent()).ok_or_else(|| Failure::Error("There is nothing to pack".into(), false))?;
    let (conn, dir) = place_of(&dir).await?;
    let (names, file, progress) = (job.items.iter().map(|i| PathBuf::from(i.src.name())).collect::<Vec<_>>(), PathBuf::from(archive.path_string()), progress.clone());
    let missing = Work::run(async move {
        let names: Vec<&Path> = names.iter().map(PathBuf::as_path).collect();
        archive::pack(conn.as_ref().map(|c| &c.master), &dir, &names, &file, format, &progress).await
    })
    .await
    .map_err(fail_all)?;
    if missing.is_empty() { Ok(()) } else { Err(Failure::Several(missing)) }
}

async fn extract_one(item: &Item, dest: &Location, progress: &Arc<Progress>) -> Result<(), Failure> {
    let name = item.src.name();
    let Some((format, stem)) = Format::of(&name) else { return Err(Failure::Several(vec!["This is no archive that ShellShip knows".into()])) };
    let (conn, dir) = place_of(dest).await?;
    let (file, stem, progress) = (PathBuf::from(item.src.path_string()), stem.to_string(), progress.clone());
    let missing = Work::run(async move { archive::extract(conn.as_ref().map(|c| &c.master), &file, &dir, &stem, format, &progress).await }).await.map_err(fail)?;
    if missing.is_empty() { Ok(()) } else { Err(Failure::Several(missing)) }
}

async fn execute_item(job: &Job, n: usize, progress: &Arc<Progress>) -> Result<(), Failure> {
    let item = &job.items[n];
    // An earlier try may have done more than it heard of.
    let broke = job.done.borrow().broke;
    match job.op {
        Op::Properties | Op::Compress => unreachable!("see execute"),
        Op::Extract => extract_one(item, job.dest.as_ref().expect("it has a destination"), progress).await,
        Op::Delete => delete(item, job.trash, broke, progress).await,
        Op::Copy | Op::Move => {
            let dest = job.dest.clone().expect("copy and move have a destination");
            let target = dest.join(&item.target_name);
            let within = job.done.borrow_mut().part(n).within.clone();
            let rules = &rules_of(item, &job.rules);
            let is_move = job.op == Op::Move;
            if !job.done.borrow_mut().part(n).copied {
                match (&item.src, &target) {
                    (Location::Remote { server: a, path: from }, Location::Remote { server: b, path: to }) => {
                        if a == b && is_move && renamed(a, from, to, item, broke, progress).await? {
                            return Ok(());
                        }
                        if a != b || !on_server(a, from, to, rules, &within, progress).await? {
                            relay(job, n, &target, rules, progress).await?;
                        }
                    }
                    (Location::Local(from), Location::Local(to)) => {
                        let (from, to, rules, progress) = (from.clone(), to.clone(), rules.clone(), progress.clone());
                        let temporary = crate::options::on_server(None, "temporary-names");
                        return Work::blocking(move || local_copy_or_move(&from, &to, is_move, temporary, &rules, &progress)).await.map_err(fail);
                    }
                    _ => transfer_item(item, &target, false, broke, rules, &within, progress).await?,
                }
                job.done.borrow_mut().part(n).copied = true;
            }
            if is_move { delete(item, false, broke, progress).await } else { Ok(()) }
        }
    }
}

/// An item with a target such as "a/b" is in the folder "a" of what a sync
/// compared, and its masks count from there.
fn rules_of(item: &Item, rules: &Arc<Rules>) -> Arc<Rules> {
    if item.is_dir && item.target_name.contains('/') && !rules.masks.is_empty() { Arc::new(rules.within(&item.target_name)) } else { rules.clone() }
}

/// An item that is done, for the log.
fn item_text(job: &Job, item: &Item, bytes: u64) -> String {
    let from = item.src.display();
    let size = if bytes > 0 { format!(" ({})", crate::fmt::human_size(bytes)) } else { String::new() };
    match (&job.dest, job.op) {
        (Some(d), Op::Extract) => format!("Extracted {from} in {}", d.display()),
        (Some(d), Op::Move) => format!("Moved {from} to {}{size}", d.join(&item.target_name).display()),
        (Some(d), _) => format!("Copied {from} to {}{size}", d.join(&item.target_name).display()),
        (None, _) if job.trash => format!("Moved {from} to the {}", crate::fileops::TRASH),
        (None, _) => format!("Deleted {from}"),
    }
}

/// Move within one server by the name alone. False: it has to be copied there.
async fn renamed(server: &crate::vfs::Server, from: &str, to: &str, item: &Item, broke: bool, progress: &Arc<Progress>) -> Result<bool, Failure> {
    let conn = connect(server).await?;
    let (from, to) = (from.to_owned(), to.to_owned());
    let done = Work::run(async move {
        let s = &conn.session;
        let Err(e) = s.rename(&from, &to).await else { return Ok(true) };
        if shellship_core::onserver::needs_copy(&e) {
            return Ok(false);
        }
        // The connection may have ended between the move and its answer.
        if broke && s.lstat(&from).await.is_err_and(|e| transfer::is_not_found(&e)) && s.lstat(&to).await.is_ok() {
            return Ok(true);
        }
        Err(e)
    });
    let done = done.await.map_err(fail)?;
    if done {
        progress.bytes.fetch_add(if item.is_dir { 0 } else { item.size }, Ordering::Relaxed);
    }
    Ok(done)
}

/// Copy within one server, where nothing goes over the network. False:
/// this server can only do it through this computer.
async fn on_server(server: &crate::vfs::Server, from: &str, to: &str, rules: &Arc<Rules>, within: &Arc<Finished>, progress: &Arc<Progress>) -> Result<bool, Failure> {
    let pool = pool_for(server).await?;
    let o = options(Some(server), within, rules);
    let (from, to, progress2) = (from.to_owned(), to.to_owned(), progress.clone());
    let copied = Work::run(async move {
        let Some(stats) = shellship_core::onserver::copy(&pool, &from, &to, &o, &progress2).await? else { return Ok(false) };
        checked(Some(&pool), Some(&pool), &o, &progress2, tree_result(Ok(stats))).await.map(|()| true)
    });
    copied.await.map_err(fail)
}

/// Compare the new copies with their sources, if that is wanted. `result`: of the transfer.
async fn checked(from: Option<&Pool>, to: Option<&Pool>, o: &Options, progress: &Arc<Progress>, result: anyhow::Result<()>) -> anyhow::Result<()> {
    let Some(done) = o.finished.as_ref().filter(|_| o.rules.verify) else { return result };
    let mut errors = match result {
        Ok(()) => Vec::new(),
        Err(e) => e.downcast::<FileErrors>()?.0,
    };
    errors.extend(shellship_core::sums::verify(from, to, done, progress).await?);
    without(errors)
}

/// Between two servers: through a temporary folder on this computer.
async fn relay(job: &Job, n: usize, target: &Location, rules: &Arc<Rules>, progress: &Arc<Progress>) -> Result<(), Failure> {
    let item = &job.items[n];
    let (within, folder, fetched, broke) = {
        let mut done = job.done.borrow_mut();
        let broke = done.broke;
        let part = done.part(n);
        if part.relay.is_none() {
            let folder = shellship_core::private::new_temp_dir("shellship-relay").map_err(|e| fail_all(e.into()))?;
            part.relay = Some(Relay { folder, fetched: false });
        }
        let r = part.relay.as_ref().expect("set above");
        (part.within.clone(), r.folder.clone(), r.fetched, broke)
    };
    let here = Item { src: Location::Local(folder.join(item.src.name())), ..item.clone() };
    if fetched {
        progress.skip(size_of(std::slice::from_ref(&here), rules).await.unwrap_or(0));
    } else {
        // What is already at the target counts there.
        let first = Arc::new(Rules { replace: Replace::All, ..(**rules).clone() });
        transfer_item(item, &here.src, true, broke, &first, &within, progress).await?;
        if let Some(r) = &mut job.done.borrow_mut().part(n).relay {
            r.fetched = true;
        }
    }
    transfer_item(&here, target, false, broke, rules, &within, progress).await
}

/// None if it can't be known before: a server counts only whole folders.
async fn size_of(items: &[Item], rules: &Arc<Rules>) -> Option<u64> {
    let some_stay = !rules.masks.is_empty() || !rules.hidden;
    let mut total = 0u64;
    let mut local: Vec<(PathBuf, Arc<Rules>)> = Vec::new();
    let mut remote: std::collections::HashMap<crate::vfs::Server, Vec<String>> = Default::default();
    for i in items {
        match (&i.src, i.is_dir) {
            (_, false) => total += i.size,
            (Location::Local(p), true) => local.push((p.clone(), rules_of(i, rules))),
            (Location::Remote { .. }, true) if some_stay => return None,
            (Location::Remote { server, path }, true) => remote.entry(server.clone()).or_default().push(path.clone()),
        }
    }
    if !local.is_empty() {
        total += crate::rt::blocking(move || local.iter().map(|(p, rules)| size_with(p, Path::new(""), rules)).sum::<u64>()).await;
    }
    for (server, paths) in remote {
        let conn = crate::conn::get(&server).await.ok()?;
        total += crate::rt::run(async move { shellship_core::ops::remote_size(&conn.master, &paths).await }).await?;
    }
    Some(total)
}

/// Of a folder, without what the rules leave out; `rel` is the path from there.
fn size_with(folder: &Path, rel: &Path, rules: &Rules) -> u64 {
    let Ok(list) = std::fs::read_dir(folder.join(rel)) else { return 0 };
    list.flatten()
        .map(|e| {
            let child = rel.join(e.file_name());
            match e.metadata() {
                Ok(m) if rules.leaves_out(&child, m.is_dir()) => 0,
                Ok(m) if m.is_dir() => size_with(folder, &child, rules),
                Ok(m) => m.len(),
                Err(_) => 0,
            }
        })
        .sum()
}

/// `broke`: an earlier try lost the connection, maybe before the answer came.
async fn delete(item: &Item, trash: bool, broke: bool, progress: &Arc<Progress>) -> Result<(), Failure> {
    match &item.src {
        Location::Local(p) => {
            let (p, progress) = (p.clone(), progress.clone());
            Work::blocking(move || -> anyhow::Result<()> {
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
            let conn = connect(server).await?;
            let (path, progress) = (path.clone(), progress.clone());
            let removed = Work::run(async move {
                let mut tries = 10;
                loop {
                    let r = shellship_core::ops::remove_tree(&conn.session, &path, &progress).await;
                    let Err(e) = &r else { return r };
                    if !broke || tries == 0 || !transfer::is_not_found(e) {
                        return r;
                    }
                    if conn.session.lstat(&path).await.is_err_and(|e| transfer::is_not_found(&e)) {
                        return Ok(());
                    }
                    // Only a part of it is gone: the server was still busy with the requests of the lost connection.
                    tries -= 1;
                }
            });
            removed.await.map_err(fail)
        }
    }
}

async fn pool_for(server: &crate::vfs::Server) -> Result<Pool, Failure> {
    let conn = connect(server).await?;
    crate::rt::run(async move { Pool::open(conn.master.clone(), 4).await }).await.map_err(fail_all)
}

/// What went wrong with single files of a folder.
#[derive(Debug)]
struct FileErrors(Vec<String>);

impl std::fmt::Display for FileErrors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.as_slice() {
            [first, rest @ ..] if !rest.is_empty() => write!(f, "{first} (and {} more errors)", rest.len()),
            errors => f.write_str(&errors.concat()),
        }
    }
}

impl std::error::Error for FileErrors {}

fn tree_result(stats: anyhow::Result<transfer::TreeStats>) -> anyhow::Result<()> {
    without(stats?.errors)
}

fn without(errors: Vec<String>) -> anyhow::Result<()> {
    if errors.is_empty() { Ok(()) } else { Err(FileErrors(errors).into()) }
}

/// Between this computer and a server.
async fn transfer_item(item: &Item, target: &Location, any_link: bool, broke: bool, rules: &Arc<Rules>, within: &Arc<Finished>, progress: &Arc<Progress>) -> Result<(), Failure> {
    let server = item.src.server().or(target.server());
    let o = Options { any_link, ..options(server, within, rules) };
    // A stream of a whole folder has no rules.
    // It also begins again from nothing, so a lost connection ends its use.
    let (streams, tar) = (rules.plain() && !broke, crate::options::on_server(server, "tar-folders"));
    match (&item.src, target) {
        (Location::Local(src), Location::Remote { server, path }) => {
            let pool = pool_for(server).await?;
            let (src, path, progress2, dir) = (src.clone(), path.clone(), progress.clone(), item.is_dir);
            Work::run(async move {
                if dir && streams && (tar && !pool.master.has_own_sftp() || pool.prefers_tar()) {
                    shellship_core::tarstream::put_tree(&pool.master, &src, &path, progress2).await
                } else {
                    let r = if dir {
                        tree_result(transfer::put_tree(&pool, &src, &path, &o, &progress2).await)
                    } else {
                        transfer::put_file(&pool, &src, &path, &o, &progress2).await.map(|_| ())
                    };
                    checked(None, Some(&pool), &o, &progress2, r).await
                }
            })
            .await
            .map_err(fail)
        }
        (Location::Remote { server, path }, Location::Local(dst)) => {
            let pool = pool_for(server).await?;
            let (path, dst, progress2, dir) = (path.clone(), dst.clone(), progress.clone(), item.is_dir);
            Work::run(async move {
                if dir && streams && (tar && !pool.master.has_own_sftp() || pool.prefers_tar()) && transfer::keeps_names(&dst) {
                    without(shellship_core::tarstream::get_tree(&pool.master, &path, &dst, o.any_link, progress2).await?)
                } else {
                    let r = if dir {
                        tree_result(transfer::get_tree(&pool, &path, &dst, &o, &progress2).await)
                    } else {
                        transfer::get_file(&pool, &path, &dst, &o, &progress2).await.map(|_| ())
                    };
                    checked(Some(&pool), None, &o, &progress2, r).await
                }
            })
            .await
            .map_err(fail)
        }
        _ => unreachable!("see execute_item"),
    }
}

/// Copy (or move) a local file or tree, keeping times and permissions.
fn local_copy_or_move(src: &Path, dst: &Path, is_move: bool, temporary: bool, rules: &Rules, progress: &Arc<Progress>) -> anyhow::Result<()> {
    if is_move {
        match std::fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            // Another file system: copy, then delete.
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
            Err(e) => return Err(anyhow::anyhow!("{}: {e}", src.display())),
        }
    }
    copy_tree(src, dst, Path::new(""), temporary, rules, progress)?;
    if is_move {
        if src.symlink_metadata()?.is_dir() {
            std::fs::remove_dir_all(src)?;
        } else {
            std::fs::remove_file(src)?;
        }
    }
    Ok(())
}

/// Wait while the job is paused; Err when it is stopped.
pub(crate) fn gate(progress: &Arc<Progress>) -> anyhow::Result<()> {
    if progress.is_paused() || progress.is_cancelled() || progress.is_leaving() {
        let p = progress.clone();
        crate::rt::block_on(async move { p.gate().await })?;
    }
    Ok(())
}

/// `rel` is the path from the folder that is copied.
fn copy_tree(src: &Path, dst: &Path, rel: &Path, temporary: bool, rules: &Rules, progress: &Arc<Progress>) -> anyhow::Result<()> {
    gate(progress)?;
    let meta = src.symlink_metadata().map_err(|e| anyhow::anyhow!("{}: {e}", src.display()))?;
    let there = || dst.symlink_metadata().ok().filter(|_| rules.replace != Replace::All);
    let time = |m: &std::fs::Metadata| u32::try_from(m.mtime()).ok();
    if !meta.is_dir() && there().is_some_and(|old| !rules.replaces((meta.len(), time(&meta)), (old.len(), time(&old)))) {
        progress.skip(meta.len());
        return Ok(());
    }
    if !meta.is_dir() && !rel.as_os_str().is_empty() && !rules.empty_folders {
        std::fs::create_dir_all(dst.parent().unwrap_or(dst))?;
    }
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        let _ = std::fs::remove_file(dst);
        os::make_link(&target, dst)?;
    } else if meta.is_dir() {
        if rules.empty_folders || rel.as_os_str().is_empty() {
            std::fs::create_dir_all(dst)?;
        }
        for e in std::fs::read_dir(src)? {
            let e = e?;
            let rel = rel.join(e.file_name());
            if !rules.leaves_out(&rel, e.file_type()?.is_dir()) {
                copy_tree(&e.path(), &dst.join(e.file_name()), &rel, temporary, rules, progress)?;
            }
        }
        // One without files may not be there.
        if dst.is_dir() {
            if rules.folder_times
                && let Ok(t) = meta.modified()
            {
                let _ = os::set_folder_time(dst, t);
            }
            #[cfg(unix)]
            std::fs::set_permissions(dst, meta.permissions())?;
        }
    } else {
        copy_file(src, dst, &meta, temporary, progress).with_context(|| format!("{} → {}", src.display(), dst.display()))?;
        if rules.verify {
            let sum = |p| shellship_core::sums::local(p, shellship_core::sums::Kind::Sha256, progress);
            anyhow::ensure!(sum(src)? == sum(dst)?, "{}: the copy differs from the original", dst.display());
        }
        progress.files.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

fn copy_file(src: &Path, dst: &Path, meta: &std::fs::Metadata, temporary: bool, progress: &Arc<Progress>) -> anyhow::Result<()> {
    anyhow::ensure!(meta.is_file(), "not a file, folder or link");
    let from = std::fs::File::open(src)?;
    anyhow::ensure!(!os::same_file(src, dst), "the same file");
    let new = dst.symlink_metadata().is_err();
    let to = LocalFile::create(dst, temporary, meta.mode())?;
    let linux = cfg!(target_os = "linux");
    let mut buf = vec![0; if linux { 0 } else { 1 << 20 }];
    let mut piece = || -> std::io::Result<u64> {
        if linux {
            // The kernel copies, or shares the blocks where the file system can.
            return std::io::copy(&mut (&from).take(16 << 20), &mut &*to.file);
        }
        let n = (&from).read(&mut buf)?;
        std::io::Write::write_all(&mut &*to.file, &buf[..n])?;
        Ok(n as u64)
    };
    let mut copy = || -> anyhow::Result<()> {
        loop {
            gate(progress)?;
            match piece()? {
                0 => break,
                n => progress.bytes.fetch_add(n, Ordering::Relaxed),
            };
        }
        if new {
            to.file.set_permissions(meta.permissions())?;
        }
        if let Ok(t) = meta.modified() {
            let _ = to.file.set_modified(t);
        }
        Ok(())
    };
    match copy() {
        Ok(()) => to.finish(),
        Err(e) => {
            to.discard();
            Err(e)
        }
    }
}

/// "m:ss" or "h:mm:ss".
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The status line of a job.
pub fn status(job: &Job) -> String {
    let bytes = job.there();
    let files = job.files();
    let amount = match job.total.get() {
        Some(_) if job.op.archive() => format!("{:.0}%", 100.0 * fraction(job).unwrap_or(0.0)),
        None if job.op.archive() => "Working…".into(),
        Some(t) if t > 0 => format!("{} of {}", crate::fmt::human_size(bytes.min(t)), crate::fmt::human_size(t)),
        _ if job.op == Op::Delete => format!("{files} deleted"),
        _ if job.op == Op::Properties => format!("{files} item{}", if files == 1 { "" } else { "s" }),
        _ => crate::fmt::human_size(bytes),
    };
    match &*job.state.borrow() {
        State::Queued if job.attempts.get() > 0 => format!("Waiting to retry (attempt {} failed)", job.attempts.get()),
        State::Queued => "Waiting".into(),
        State::Paused if job.waits() => "Paused".into(),
        State::Running => {
            if job.op == Op::Properties || job.op.archive() && job.total.get().is_none() {
                return amount;
            }
            if job.total.get().is_none() && bytes == 0 && job.op != Op::Delete {
                return "Preparing…".into();
            }
            if job.progress.borrow().checking.load(Ordering::Relaxed) {
                return format!("Checking the copies · {amount}");
            }
            let mut s = amount;
            let speed = job.speed.get();
            if speed > 1.0 && job.op != Op::Delete {
                if !job.op.archive() {
                    s.push_str(&format!(" · {}/s", crate::fmt::human_size(speed as u64)));
                }
                if let Some(t) = job.total.get() {
                    s.push_str(&format!(" · {} left", duration(t.saturating_sub(bytes) as f64 / speed)));
                }
            }
            if files > 1 {
                s.push_str(&format!(" · {files} files"));
            }
            if let Some(kb) = job.own_limit.get().filter(|kb| *kb > 0) {
                s.push_str(&format!(" · limited to {}", limit_label(kb)));
            }
            s
        }
        State::Paused => format!("Paused · {amount}"),
        State::Done => {
            let took = match (job.started.get(), job.finished.get()) {
                (Some(a), Some(b)) => format!(" in {}", duration(b.duration_since(a).as_secs_f64())),
                _ => String::new(),
            };
            if job.op.archive() {
                return format!("Done{took}");
            }
            let what = if matches!(job.op, Op::Delete | Op::Properties) { amount } else { crate::fmt::human_size(bytes) };
            format!("Done · {what}{took}")
        }
        State::Failed(e) => format!("Failed: {e}"),
        State::Stopped => "Stopped".into(),
    }
}

/// How far the job is, when its total is known.
pub fn fraction(job: &Job) -> Option<f64> {
    let t = job.total.get()?;
    (t > 0).then(|| (job.there() as f64 / t as f64).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transfer_that_comes_while_the_program_ends() {
        crate::sites::tests::alone("", |_| {
            quit();
            let j = enqueue(Op::Copy, Vec::new(), None, false, None, Rules::default());
            assert!(!j.live.get() && *j.state.borrow() == State::Queued);
            goes_on();
        });
    }

    #[test]
    fn what_is_tried_again() {
        assert_eq!([1, 2, 5, 6, 10, 200].map(|n| before_next(n).as_secs()), [2, 4, 32, 60, 60, 60]);
        let again = |e: anyhow::Error| matches!(fail(e), Failure::Error(_, true));
        assert!(again(anyhow::anyhow!("SFTP channel closed: connection closed")));
        assert!(again(anyhow::Error::from(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "early eof")).context("/srv/x")));
        assert!(!again(anyhow::anyhow!("/srv/x is a directory")));
        assert!(!again(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into()));
        // Names of files must not count.
        assert!(matches!(fail(FileErrors(vec!["/srv/connection: Permission denied".into()]).into()), Failure::Several(_)));
        assert!(says_lost("ssh: Could not resolve hostname box: Temporary failure in name resolution"));
        assert!(!says_lost("dev@box: Permission denied (publickey). Connection closed"));
        assert_eq!(FileErrors(vec!["a".into(), "b".into(), "c".into()]).to_string(), "a (and 2 more errors)");
    }

    #[test]
    fn local_copy_and_move() {
        let base = std::env::temp_dir().join(format!("shellship-jobs-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), b"hello").unwrap();
        std::fs::write(src.join("sub/b.bin"), vec![7u8; 1000]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        let p = Arc::new(Progress::default());
        let all = Rules::default();
        local_copy_or_move(&src, &base.join("copy"), false, true, &all, &p).unwrap();
        assert_eq!(std::fs::read(base.join("copy/sub/b.bin")).unwrap().len(), 1000);
        #[cfg(unix)]
        assert_eq!(std::fs::read_link(base.join("copy/link")).unwrap(), PathBuf::from("a.txt"));
        assert_eq!(p.bytes.load(Ordering::Relaxed), 1005);
        local_copy_or_move(&base.join("copy"), &base.join("moved"), true, true, &all, &p).unwrap();
        assert!(!base.join("copy").exists());
        assert!(base.join("moved/a.txt").exists());
        // The old file is replaced by a complete one, also under its other name.
        let (new, old) = (base.join("new"), base.join("old"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&old, "old").unwrap();
        std::fs::hard_link(&old, base.join("same")).unwrap();
        local_copy_or_move(&new, &old, false, true, &all, &p).unwrap();
        assert_eq!(std::fs::read(base.join("same")).unwrap(), b"new");
        assert!(local_copy_or_move(&old, &base.join("same"), false, true, &all, &p).is_err(), "onto itself");
        assert_eq!(std::fs::read(&old).unwrap(), b"new");
        // With rules.
        std::fs::create_dir_all(src.join("empty/deep")).unwrap();
        std::fs::write(src.join(".hidden"), "h").unwrap();
        std::fs::write(src.join("sub/x.log"), "l").unwrap();
        let day = std::time::UNIX_EPOCH + Duration::from_secs(86_400);
        os::set_folder_time(&src.join("sub"), day).unwrap();
        let some = Rules { masks: shellship_core::rules::Masks::parse("*.log"), hidden: false, empty_folders: false, folder_times: true, ..Rules::default() };
        let to = base.join("some");
        let link = if cfg!(unix) { 5 } else { 0 };
        assert_eq!(size_with(&src, Path::new(""), &some), 5 + 1000 + link);
        local_copy_or_move(&src, &to, false, true, &some, &p).unwrap();
        assert!(to.join("sub/b.bin").exists() && !to.join("sub/x.log").exists() && !to.join(".hidden").exists() && !to.join("empty").exists());
        assert_eq!(to.join("sub").metadata().unwrap().modified().unwrap(), day);
        // Only files that are older are replaced.
        std::fs::write(to.join("a.txt"), "changed later").unwrap();
        let old = std::fs::File::options().write(true).open(to.join("sub/b.bin")).unwrap();
        old.set_len(1).unwrap();
        old.set_modified(day).unwrap();
        local_copy_or_move(&src, &to, false, true, &Rules { replace: Replace::Older, ..Rules::default() }, &p).unwrap();
        assert_eq!(std::fs::read(to.join("a.txt")).unwrap(), b"changed later");
        assert!(to.join("sub/b.bin").metadata().unwrap().len() == 1000 && to.join("empty/deep").is_dir());
        // Stopped before the end: the target is as it was.
        std::fs::write(base.join("other"), "other").unwrap();
        p.cancel();
        let meta = new.symlink_metadata().unwrap();
        assert!(transfer::is_cancelled(&copy_file(&new, &base.join("other"), &meta, true, &p).unwrap_err()));
        assert_eq!(std::fs::read(base.join("other")).unwrap(), b"other");
        std::fs::remove_dir_all(base).unwrap();
    }
}
