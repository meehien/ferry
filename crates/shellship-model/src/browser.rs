//! One tab's browsing: where it is, its history, and its listing, loaded in
//! the background. A server tab without a path starts in the login folder.
//! The front end listens for [`Event`]s and draws the listing. (The GTK tab
//! still does this itself; the Qt front end uses this.)

use std::cell::{Cell, Ref, RefCell};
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
    listener: RefCell<Option<Listener>>,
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
            listener: RefCell::new(None),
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

    pub fn load(self: &Rc<Self>, select: Option<String>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.loading.set(true);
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

/// The name a tab shows: this computer's host name (as GLib's g_get_host_name
/// gives it), or the server's.
pub fn device_name(loc: &Location) -> String {
    match loc.server() {
        Some(s) => crate::sites::title(s),
        None => {
            let mut buf = [0u8; 256];
            // SAFETY: the buffer's length is passed; gethostname writes at most that much.
            let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
            let n = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            if ok && n > 0 { String::from_utf8_lossy(&buf[..n]).into_owned() } else { "localhost".into() }
        }
    }
}
