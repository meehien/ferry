//! One tab's browsing: where it is, its history, and its listing, loaded in
//! the background. A server tab without a path starts in the login folder.
//! The front end listens for [`Event`]s and draws the listing. (The GTK tab
//! still does this itself; the Qt front end uses this.)

use std::cell::{Cell, Ref, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use crate::history::History;
use crate::sizes::Sizes;
use crate::vfs::{self, FileEntry, Location};

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The location changed (navigation, or the login folder became known).
    Moved,
    /// A listing started and is taking a moment (show a spinner).
    Loading,
    /// The listing is ready; select `select` if given.
    Loaded { select: Option<String> },
    /// Something changed in the folder, and this is the new listing.
    Changed,
    /// There are more sizes of folders in the listing.
    Sizes,
    /// Listing failed.
    Failed { message: String, remote: bool },
}

type Listener = Rc<dyn Fn(Event)>;

pub struct Browser {
    loc: RefCell<Location>,
    history: RefCell<History>,
    entries: RefCell<Vec<FileEntry>>,
    sizes: Rc<Sizes>,
    generation: Cell<u64>,
    loading: Cell<bool>,
    waiting: Waiting,
    listener: RefCell<Option<Listener>>,
    /// Of the folder that is shown, if it is on this computer.
    watch: RefCell<Option<(PathBuf, shellship_core::watch::Watch)>>,
}

/// So long after a change the folder is read again, with all that came since.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

/// A server that has not sent a listing in this time may be out of reach.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// Since when a pane has been waiting for a listing.
#[derive(Default)]
pub struct Waiting(Cell<Option<std::time::Instant>>);

impl Waiting {
    /// A listing is asked for. `loading`: another one was, and has not come.
    pub fn begin(&self, loading: bool) {
        if !loading || self.0.get().is_none() {
            self.0.set(Some(std::time::Instant::now()));
        }
    }

    /// Before the user's own Reload. After a long wait the next listing gets a new connection.
    pub fn renew_if_late(&self, loc: &Location, loading: bool) {
        if loading
            && self.0.get().is_some_and(|t| t.elapsed() >= PATIENCE)
            && let Some(server) = loc.server()
        {
            self.0.set(None);
            crate::conn::renew(server);
        }
    }
}

impl Browser {
    pub fn new(loc: Location) -> Rc<Browser> {
        Rc::new(Browser {
            loc: RefCell::new(loc),
            history: RefCell::default(),
            entries: RefCell::default(),
            sizes: Rc::default(),
            generation: Cell::new(0),
            loading: Cell::new(false),
            waiting: Waiting::default(),
            listener: RefCell::new(None),
            watch: RefCell::new(None),
        })
    }

    /// Receive events (one listener; a new one replaces the old).
    pub fn listen(&self, f: impl Fn(Event) + 'static) {
        *self.listener.borrow_mut() = Some(Rc::new(f));
    }

    fn emit(&self, e: Event) {
        let l = self.listener.borrow().clone();
        if let Some(l) = l {
            l(e);
        }
    }

    pub fn location(&self) -> Location {
        self.loc.borrow().clone()
    }

    /// The current listing (everything, hidden files included).
    pub fn entries(&self) -> Ref<'_, Vec<FileEntry>> {
        self.entries.borrow()
    }

    /// Count the sizes of the folders, see [`Sizes::begin`].
    pub fn count_sizes(self: &Rc<Self>, wanted: bool, again: bool) {
        let weak = Rc::downgrade(self);
        self.sizes.begin(&self.location(), wanted, again, &mut self.entries.borrow_mut(), move || {
            if let Some(b) = weak.upgrade()
                && b.sizes.fill(&mut b.entries.borrow_mut())
            {
                b.emit(Event::Sizes);
            }
        });
    }

    pub fn can_go_back(&self) -> bool {
        self.history.borrow().can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.history.borrow().can_go_forward()
    }

    pub fn navigate(self: &Rc<Self>, to: Location) {
        self.go_to(to, None);
    }

    /// Go to `to` and select `name` there.
    pub fn navigate_selecting(self: &Rc<Self>, to: Location, name: &str) {
        self.go_to(to, Some(name.to_string()));
    }

    fn go_to(self: &Rc<Self>, to: Location, select: Option<String>) {
        let from = self.loc.replace(to);
        self.history.borrow_mut().visit(from, &self.loc.borrow());
        self.load(select);
    }

    pub fn back(self: &Rc<Self>) {
        let current = self.location();
        let Some(prev) = self.history.borrow_mut().back(current) else { return };
        let from = self.loc.replace(prev);
        self.load(Some(from.name()));
    }

    pub fn forward(self: &Rc<Self>) {
        let current = self.location();
        let Some(next) = self.history.borrow_mut().forward(current) else { return };
        self.loc.replace(next);
        self.load(None);
    }

    /// To the parent, selecting the folder left (as Finder and ForkLift do).
    pub fn up(self: &Rc<Self>) {
        let (parent, name) = {
            let l = self.loc.borrow();
            (l.parent(), l.name())
        };
        if let Some(p) = parent {
            self.go_to(p, Some(name));
        }
    }

    /// Reload and select `name` (after creating or renaming it).
    pub fn reload_selecting(self: &Rc<Self>, name: &str) {
        self.load(Some(name.to_string()));
    }

    pub fn reload(self: &Rc<Self>) {
        self.load(None);
    }

    /// The user wants to see the folder as it is now. When the server has not
    /// answered for a while, this takes a new connection: the old one would
    /// notice only later that the network has changed.
    pub fn reload_now(self: &Rc<Self>) {
        self.waiting.renew_if_late(&self.location(), self.loading.get());
        self.load(None);
    }

    /// Open entry `i` of the listing: folders are entered. Returns the entry's
    /// location when it is a file (the front end decides what opening means).
    pub fn open(self: &Rc<Self>, i: usize) -> Option<Location> {
        let (is_dir, target) = {
            let entries = self.entries.borrow();
            let e = entries.get(i)?;
            (e.is_dir, self.loc.borrow().join(&e.name))
        };
        if is_dir {
            self.navigate(target);
            None
        } else {
            Some(target)
        }
    }

    /// Hear of changes in the folder that is shown from now on.
    async fn follow(self: &Rc<Self>, loc: &Location) {
        let Location::Local(path) = loc else {
            self.watch.take();
            return;
        };
        if self.watch.borrow().as_ref().is_some_and(|(p, _)| p == path) {
            return;
        }
        self.watch.take();
        let (tx, mut heard) = tokio::sync::mpsc::unbounded_channel();
        let (at, path) = (path.clone(), path.clone());
        // A folder that cannot be watched is shown as it is now.
        let Ok(watch) = crate::rt::blocking(move || shellship_core::watch::list(&at, move || _ = tx.send(()))).await else { return };
        if !self.shows(&path) {
            return;
        }
        *self.watch.borrow_mut() = Some((path.clone(), watch));
        let weak = Rc::downgrade(self);
        crate::exec::spawn_local(async move {
            // It ends with the watch.
            while heard.recv().await.is_some() {
                crate::exec::sleep(PAUSE).await;
                while heard.try_recv().is_ok() {}
                let Some(generation) = weak.upgrade().map(|b| b.generation.get()) else { return };
                let result = vfs::list(&Location::Local(path.clone())).await;
                let Some(b) = weak.upgrade() else { return };
                // The user went elsewhere or reloaded.
                if b.generation.get() != generation || !b.shows(&path) {
                    continue;
                }
                match result {
                    Ok(entries) => {
                        *b.entries.borrow_mut() = entries;
                        b.emit(Event::Changed);
                    }
                    Err(message) => {
                        b.watch.take();
                        b.emit(Event::Failed { message, remote: false });
                    }
                }
            }
        });
    }

    fn shows(&self, path: &std::path::Path) -> bool {
        matches!(&*self.loc.borrow(), Location::Local(p) if p == path)
    }

    pub fn load(self: &Rc<Self>, select: Option<String>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.waiting.begin(self.loading.replace(true));
        self.emit(Event::Moved);
        // A spinner only if the listing takes a moment.
        let weak = Rc::downgrade(self);
        crate::exec::after(std::time::Duration::from_millis(250), move || {
            if let Some(b) = weak.upgrade()
                && b.generation.get() == generation && b.loading.get() {
                    b.emit(Event::Loading);
                }
        });
        let weak = Rc::downgrade(self);
        let mut loc = self.location();
        crate::exec::spawn_local(async move {
            if let Location::Remote { server, path } = &mut loc
                && path.is_empty() {
                    match crate::conn::get(server).await {
                        Ok(c) => {
                            *path = crate::sites::start_folder(server, &c.home);
                            if let Some(b) = weak.upgrade()
                                && b.generation.get() == generation {
                                    *b.loc.borrow_mut() = loc.clone();
                                    b.emit(Event::Moved);
                                }
                        }
                        Err(e) => {
                            if let Some(b) = weak.upgrade()
                                && b.generation.get() == generation {
                                    b.loading.set(false);
                                    b.emit(Event::Failed { message: e, remote: true });
                                }
                            return;
                        }
                    }
                }
            // First the watch, so that no change is missed.
            if let Some(b) = weak.upgrade() {
                b.follow(&loc).await;
            }
            let result = vfs::list(&loc).await;
            let Some(b) = weak.upgrade() else { return };
            if b.generation.get() != generation {
                return;
            }
            b.loading.set(false);
            match result {
                Ok(entries) => {
                    *b.entries.borrow_mut() = entries;
                    crate::places::remember_recent(&loc);
                    b.emit(Event::Loaded { select });
                }
                Err(message) => b.emit(Event::Failed { message, remote: loc.server().is_some() }),
            }
        });
    }
}

/// The name a tab shows: "Local" for this computer, or the server's.
pub fn device_name(loc: &Location) -> String {
    match loc.server() {
        Some(s) => crate::sites::title(s),
        None => "Local".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Here;

    impl crate::exec::Executor for Here {
        fn spawn_local(&self, f: crate::exec::LocalFuture) {
            tokio::task::spawn_local(f);
        }
        fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
            tokio::task::spawn_local(async move {
                tokio::time::sleep(d).await;
                f();
            });
        }
        fn every(&self, _: Duration, _: Box<dyn FnMut() -> bool>) {}
    }

    #[test]
    fn follows_the_folder() {
        crate::options::tests::in_a_file(|_| {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            tokio::task::LocalSet::new().block_on(&rt, async {
                crate::exec::install(Here);
                let base = std::env::temp_dir().join(format!("shellship-test-browser-{}", std::process::id()));
                std::fs::create_dir_all(base.join("in")).unwrap();
                let b = Browser::new(Location::Local(base.clone()));
                let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
                b.listen(move |e| drop(tx.send(e)));
                let mut until = async |wanted: fn(&Event) -> bool| {
                    while !wanted(&tokio::time::timeout(Duration::from_secs(10), events.recv()).await.expect("nothing was heard").unwrap()) {}
                };
                let names = || b.entries().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
                b.reload();
                until(|e| matches!(e, Event::Loaded { .. })).await;
                assert_eq!(names(), ["in"]);
                std::fs::write(base.join("new"), "x").unwrap();
                until(|e| *e == Event::Changed).await;
                assert!(names().contains(&"new".to_string()));
                // The folder is gone.
                std::fs::remove_dir_all(&base).unwrap();
                until(|e| matches!(e, Event::Failed { .. })).await;
            });
        });
    }
}
