//! The bridge between GTK's main loop and tokio: network and disk work runs on
//! a small tokio runtime; the UI awaits the results from GLib futures.

use std::future::Future;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::runtime::Runtime;

fn rt() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("shellship-io")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// Start `f` on the runtime without waiting for it.
pub fn spawn<F>(f: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    rt().spawn(f)
}

/// How much work the interface waits for. The tests go on when there is none.
static WAITED: AtomicUsize = AtomicUsize::new(0);

struct Waiting;

impl Waiting {
    fn new() -> Waiting {
        WAITED.fetch_add(1, Ordering::Relaxed);
        Waiting
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        WAITED.fetch_sub(1, Ordering::Relaxed);
    }
}

#[doc(hidden)]
pub fn waited() -> usize {
    WAITED.load(Ordering::Relaxed)
}

/// Run `f` on the runtime and await its result from the GTK side.
pub async fn run<F, T>(f: F) -> T
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let _waiting = Waiting::new();
    match rt().spawn(f).await {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// Wait for `f` on a thread that may block (see [`blocking`]).
pub fn block_on<F, T>(f: F) -> T
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    spawn(async move {
        let _ = tx.send(f.await);
    });
    rx.recv().expect("the runtime runs until the program ends")
}

/// Run blocking work (local file system) off the main thread.
pub async fn blocking<F, T>(f: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let _waiting = Waiting::new();
    match rt().spawn_blocking(f).await {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// For a process that only does `f`: no thread is made for it.
pub(crate) fn alone<T>(f: impl Future<Output = std::io::Result<T>>) -> std::io::Result<T> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(f)
}
