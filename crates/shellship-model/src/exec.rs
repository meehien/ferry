//! The front end's main loop, as the model sees it.
//!
//! Model state lives on the UI thread (thread-locals, `Rc`), and its async code
//! awaits network and disk work that `rt` runs on tokio. Each front end
//! installs an [`Executor`] at startup that runs such futures and timers on its
//! own loop: GLib's for GTK, Qt's for Qt.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub type LocalFuture = Pin<Box<dyn Future<Output = ()>>>;

pub trait Executor {
    /// Run `f` on the UI thread's loop.
    fn spawn_local(&self, f: LocalFuture);
    /// Call `f` once after `d`, on the UI thread.
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>);
    /// Call `f` every `d` on the UI thread until it returns false.
    fn every(&self, d: Duration, f: Box<dyn FnMut() -> bool>);
}

thread_local! {
    static EXEC: RefCell<Option<Box<dyn Executor>>> = const { RefCell::new(None) };
}

/// Install the front end's executor (once, at startup, on the UI thread).
pub fn install(e: impl Executor + 'static) {
    EXEC.with(|x| *x.borrow_mut() = Some(Box::new(e)));
}

fn with<T>(f: impl FnOnce(&dyn Executor) -> T) -> T {
    EXEC.with(|x| f(x.borrow().as_deref().expect("shellship_model::exec::install was not called")))
}

pub fn spawn_local(f: impl Future<Output = ()> + 'static) {
    with(|e| e.spawn_local(Box::pin(f)));
}

pub fn after(d: Duration, f: impl FnOnce() + 'static) {
    with(|e| e.after(d, Box::new(f)));
}

pub fn every(d: Duration, f: impl FnMut() -> bool + 'static) {
    with(|e| e.every(d, Box::new(f)));
}

/// Wait `d` without blocking the UI thread.
pub async fn sleep(d: Duration) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    after(d, move || {
        let _ = tx.send(());
    });
    let _ = rx.await;
}
