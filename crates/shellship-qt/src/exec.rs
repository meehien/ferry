//! The executor of shellship_ui on Qt's event loop: a small single-threaded task
//! set polled from `poll_tasks`, and timers through the host's QTimer.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::task::{Context, Wake, Waker};
use std::time::Duration;

use shellship_ui::Executor;
use shellship_ui::system::LocalFuture;

use crate::host;

thread_local! {
    static TASKS: RefCell<HashMap<u64, LocalFuture<()>>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static TIMERS: RefCell<HashMap<u64, Timer>> = RefCell::new(HashMap::new());
}

/// Tasks that can make progress; filled from any thread by wakers.
static READY: Mutex<Vec<u64>> = Mutex::new(Vec::new());

enum Timer {
    Once(Box<dyn FnOnce()>),
    Every(Duration, Box<dyn FnMut() -> bool>),
}

fn next_id() -> u64 {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

struct TaskWaker(u64);

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        READY.lock().unwrap_or_else(|e| e.into_inner()).push(self.0);
        (host().wake)();
    }
}

fn ms(d: Duration) -> u32 {
    d.as_millis().min(u32::MAX as u128) as u32
}

pub struct QtLoop;

impl Executor for QtLoop {
    fn spawn_local(&self, f: LocalFuture<()>) {
        let id = next_id();
        TASKS.with(|t| t.borrow_mut().insert(id, f));
        Arc::new(TaskWaker(id)).wake_by_ref();
    }
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
        let id = next_id();
        TIMERS.with(|t| t.borrow_mut().insert(id, Timer::Once(f)));
        (host().timer)(id, ms(d));
    }
    fn every(&self, d: Duration, f: Box<dyn FnMut() -> bool>) {
        let id = next_id();
        TIMERS.with(|t| t.borrow_mut().insert(id, Timer::Every(d, f)));
        (host().timer)(id, ms(d));
    }
}

/// Poll the tasks that were woken. One round per call: a task that wakes
/// itself again is polled on the next call, so Qt keeps processing events.
#[unsafe(no_mangle)]
pub extern "C" fn poll_tasks() {
    let ready = std::mem::take(&mut *READY.lock().unwrap_or_else(|e| e.into_inner()));
    for id in ready {
        // Not borrowed while polling: the task may spawn others.
        let Some(mut f) = TASKS.with(|t| t.borrow_mut().remove(&id)) else { continue };
        let waker = Waker::from(Arc::new(TaskWaker(id)));
        if f.as_mut().poll(&mut Context::from_waker(&waker)).is_pending() {
            TASKS.with(|t| t.borrow_mut().insert(id, f));
        }
    }
}

/// A timer the host started with `timer(id, ms)` is due.
#[unsafe(no_mangle)]
pub extern "C" fn timer_fired(id: u64) {
    let Some(t) = TIMERS.with(|t| t.borrow_mut().remove(&id)) else { return };
    match t {
        Timer::Once(f) => f(),
        Timer::Every(d, mut f) => {
            if f() {
                TIMERS.with(|t| t.borrow_mut().insert(id, Timer::Every(d, f)));
                (host().timer)(id, ms(d));
            }
        }
    }
}
