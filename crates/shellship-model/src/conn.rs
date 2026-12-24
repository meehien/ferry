//! One shared connection per server (see `shellship_core::ssh::Master`) plus a
//! session for browsing. Tabs on the same server share it; a second tab that
//! asks while the first is still connecting waits for the same attempt (one
//! password prompt, not two).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use shellship_core::sftp::Session;
use shellship_core::ssh::{Master, Target};
use tokio::sync::oneshot;

use crate::vfs::Server;

pub struct Conn {
    pub master: Master,
    pub session: Session,
    /// The login directory, from `realpath(".")`.
    pub home: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Offline,
    Connecting,
    Online,
}

type Outcome = Result<Arc<Conn>, String>;

enum Slot {
    Ready(Arc<Conn>),
    /// The number of the attempt, and who else waits for it.
    Pending(u64, Vec<oneshot::Sender<Outcome>>),
}

type Watcher = Box<dyn Fn(&Server, Status) -> bool>;
type Targets = Box<dyn Fn(&Server) -> Target>;

thread_local! {
    static SLOTS: RefCell<HashMap<Server, Slot>> = RefCell::new(HashMap::new());
    static WATCHERS: RefCell<Vec<Watcher>> = const { RefCell::new(Vec::new()) };
    static ATTEMPTS: Cell<u64> = const { Cell::new(0) };
    static TARGETS: RefCell<Option<Targets>> = const { RefCell::new(None) };
    /// Their use is counted. A connection that breaks off and comes back is still the same use.
    static COUNTED: RefCell<HashSet<Server>> = RefCell::default();
}

pub fn status(server: &Server) -> Status {
    SLOTS.with(|m| match m.borrow().get(server) {
        Some(Slot::Ready(c)) if !c.session.is_closed() => Status::Online,
        Some(Slot::Pending(..)) => Status::Connecting,
        _ => Status::Offline,
    })
}

/// The server's connection, if it is up.
pub fn peek(server: &Server) -> Option<Arc<Conn>> {
    SLOTS.with(|m| match m.borrow().get(server) {
        Some(Slot::Ready(c)) if !c.session.is_closed() => Some(c.clone()),
        _ => None,
    })
}

pub fn watch(f: impl Fn(&Server, Status) -> bool + 'static) {
    WATCHERS.with(|w| w.borrow_mut().push(Box::new(f)));
}

fn notify(server: &Server, status: Status) {
    let watchers = WATCHERS.with(|w| std::mem::take(&mut *w.borrow_mut()));
    let kept: Vec<Watcher> = watchers.into_iter().filter(|w| w(server, status)).collect();
    WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        let added = std::mem::take(&mut *w);
        *w = kept;
        w.extend(added);
    });
}

/// Connect with these, and not with what is saved for a server.
pub fn targets(f: impl Fn(&Server) -> Target + 'static) {
    TARGETS.with(|t| *t.borrow_mut() = Some(Box::new(f)));
}

pub fn target_for(server: &Server) -> Target {
    if let Some(t) = TARGETS.with(|t| t.borrow().as_ref().map(|f| f(server))) {
        return t;
    }
    let mut t = Target::new(server.host.clone());
    t.port = server.port;
    t.env = crate::askpass::env(&server.label());
    t.codec = crate::encoding::codec_for(&server.label());
    t.options = crate::sites::ssh_options(&server.label());
    t.sftp_server = Some(crate::sites::value(&server.label(), "sftp-server")).filter(|c| !c.is_empty());
    t.protocol = crate::protocol::for_server(server);
    t.engine = crate::engine::for_server(&server.label());
    t
}

/// A place for a new attempt.
fn pending(waits: oneshot::Sender<Outcome>) -> (u64, Slot) {
    let number = ATTEMPTS.get() + 1;
    ATTEMPTS.set(number);
    (number, Slot::Pending(number, vec![waits]))
}

/// The server's connection, connecting (and prompting) if needed.
pub async fn get(server: &Server) -> Outcome {
    let (tx, rx) = oneshot::channel();
    let next = SLOTS.with(|m| {
        let mut m = m.borrow_mut();
        match m.get_mut(server) {
            Some(Slot::Ready(c)) if !c.session.is_closed() => Err(c.clone()),
            Some(Slot::Pending(_, waiters)) => {
                waiters.push(tx);
                Ok(None)
            }
            _ => {
                let (number, slot) = pending(tx);
                m.insert(server.clone(), slot);
                Ok(Some(number))
            }
        }
    });
    let number = match next {
        Ok(number) => number,
        Err(c) => return Ok(c),
    };
    if let Some(number) = number {
        // It goes on when the one who asked no longer waits.
        crate::exec::spawn_local(connect(server.clone(), number, None));
    }
    rx.await.unwrap_or_else(|_| Err("connection attempt was cancelled".into()))
}

/// A new connection in the place of one that does not answer. Transfers over the
/// old one break off, and go on over the new one by themselves.
pub fn renew(server: &Server) {
    SLOTS.with(|m| {
        let mut m = m.borrow_mut();
        // An attempt has its own time limit, and may be asking the user something.
        let Some(Slot::Ready(c)) = m.get(server) else { return };
        let c = c.clone();
        let (number, slot) = pending(oneshot::channel().0);
        m.insert(server.clone(), slot);
        crate::log::connection(true, &server.label(), || "The server does not answer. Connects again".into());
        crate::exec::spawn_local(connect(server.clone(), number, Some(c)));
    });
}

/// `old`: a connection that ends first.
async fn connect(server: Server, number: u64, old: Option<Arc<Conn>>) {
    let server = &server;
    notify(server, Status::Connecting);
    let target = target_for(server);
    let (label, begun) = (server.label(), std::time::Instant::now());
    crate::log::connection(false, &label, || format!("Connecting with {}", if target.engine.is_built_in() { "the built-in SSH" } else { "OpenSSH" }));
    let offer = crate::offer::Offer::of(&label);
    let result = crate::rt::run(async move {
        if let Some(old) = old {
            // The new one must not find its shared connection.
            let _ = old.master.close().await;
        }
        let mut many = false;
        let mut tries = offer.ready(target).await?.into_iter().enumerate().peekable();
        let (master, session) = loop {
            let Some((n, target)) = tries.next() else { anyhow::bail!("no way to log in") };
            let master = Master::new(target)?;
            match Session::open(&master).await {
                Ok(s) => break (master, s),
                Err(e) => {
                    let next = crate::offer::has_next(&format!("{e:#}"), n == 0);
                    many |= next;
                    if !next || tries.peek().is_none() {
                        return Err(crate::offer::advice(many, e));
                    }
                    let _ = master.close().await;
                }
            }
        };
        let home = session.realpath(".").await?;
        anyhow::Ok(Arc::new(Conn { master, session, home }))
    })
    .await
    .map_err(|e| format!("{e:#}"));
    match &result {
        Ok(c) => crate::log::connection(false, &label, || format!("Connected in {:.1} s: {}, login folder {}", begun.elapsed().as_secs_f32(), c.session.protocol(), c.home)),
        Err(e) => crate::log::connection(true, &label, || format!("No connection: {e}")),
    }
    let waiters = SLOTS.with(|m| {
        let mut m = m.borrow_mut();
        match m.remove(server) {
            Some(Slot::Pending(n, waiters)) if n == number => {
                if let Ok(c) = &result {
                    m.insert(server.clone(), Slot::Ready(c.clone()));
                }
                Ok(waiters)
            }
            // It was disconnected meanwhile, and what is there now belongs to a later attempt.
            other => {
                let gone = other.is_none();
                m.extend(other.map(|s| (server.clone(), s)));
                Err(gone)
            }
        }
    });
    let waiters = match waiters {
        Ok(w) => w,
        Err(gone) => {
            // Nobody wants this one any more. A later one may share its master.
            if let Ok(c) = result
                && gone
            {
                crate::rt::spawn(async move {
                    let _ = c.master.close().await;
                });
            }
            return;
        }
    };
    let own = TARGETS.with(|t| t.borrow().is_none());
    if result.is_ok() && own && COUNTED.with(|c| c.borrow_mut().insert(server.clone())) {
        crate::sites::visited(&label);
    }
    for w in waiters {
        let _ = w.send(result.clone());
    }
    notify(server, if result.is_ok() { Status::Online } else { Status::Offline });
}

/// After a failed request: forget the connection if its channel died, so the
/// next request reconnects. True if it had died.
pub fn check(server: &Server) -> bool {
    let dead = SLOTS.with(|m| {
        let mut m = m.borrow_mut();
        let dead = matches!(m.get(server), Some(Slot::Ready(c)) if c.session.is_closed());
        if dead {
            m.remove(server);
        }
        dead
    });
    if dead {
        crate::log::connection(true, &server.label(), || "The connection was lost".into());
        notify(server, Status::Offline);
    }
    dead
}

/// Close the server's connection.
pub fn disconnect(server: &Server) {
    COUNTED.with(|c| c.borrow_mut().remove(server));
    let slot = SLOTS.with(|m| m.borrow_mut().remove(server));
    if let Some(Slot::Ready(c)) = slot {
        crate::log::connection(false, &server.label(), || "Disconnected".into());
        crate::rt::spawn(async move {
            let _ = c.master.close().await;
        });
    }
    notify(server, Status::Offline);
}

/// Servers with a connection.
pub fn online() -> Vec<Server> {
    SLOTS.with(|m| m.borrow().iter().filter(|(_, s)| matches!(s, Slot::Ready(_))).map(|(s, _)| s.clone()).collect())
}

/// Close every connection, waiting up to two seconds (at quit).
pub fn close_all() {
    let all: Vec<Arc<Conn>> = SLOTS.with(|m| {
        m.borrow_mut()
            .drain()
            .filter_map(|(_, s)| match s {
                Slot::Ready(c) => Some(c),
                Slot::Pending(..) => None,
            })
            .collect()
    });
    if all.is_empty() {
        return;
    }
    let done = crate::rt::spawn(async move {
        for c in all {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), c.master.close()).await;
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !done.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
