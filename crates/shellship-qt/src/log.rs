//! The C interface, continued: the log window, and what follows when all
//! transfers are done. A log is 0 (transfers) or 1 (connections).

use std::cell::Cell;
use std::ffi::{CString, c_char};
use std::path::Path;

use shellship_model::afterwards::{self, Then};
use shellship_model::conn;
use shellship_model::log::{self, Kind};

use crate::ffi::{EVENT_ENDED, EVENT_FAILED, EVENT_LOG, arg, browsers, host, out};
use crate::options::{FIELD, ROW};

thread_local! {
    /// Which round of following each log is in; an older one ends.
    static ROUND: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
}

fn kind(n: i32) -> Kind {
    if n == 1 { Kind::Connections } else { Kind::Transfers }
}

fn event(id: u64, kind: i32, text: &str) {
    let t = CString::new(text.replace('\0', "")).unwrap_or_default();
    (host().event)(id, kind, t.as_ptr());
}

/// Called from shellship_init.
pub(crate) fn start() {
    log::start();
    afterwards::listen(|e| {
        let then = Then::ALL.iter().position(|t| *t == e.then).unwrap_or(0);
        event(0, EVENT_ENDED, &format!("{}\t{then}\t{}", e.failed as i32, e.text));
    });
}

// ---- the log --------------------------------------------------------------------------------

/// The lines after number `after`: number, 1 for an error, text.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_log_lines(which: i32, after: u64) -> *mut c_char {
    out(log::lines(kind(which), after).iter().map(|l| format!("{}{FIELD}{}{FIELD}{}", l.number, l.error as i32, l.text)).collect::<Vec<_>>().join(ROW))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_log_text(which: i32) -> *mut c_char {
    out(log::text(kind(which)))
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_log_is_empty(which: i32) -> bool {
    log::is_empty(kind(which))
}

/// What to show while it is empty.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_log_note(which: i32) -> *mut c_char {
    out(kind(which).empty())
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_log_clear(which: i32) {
    log::clear(kind(which));
}

/// Null when it was saved, else why not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_log_save(which: i32, file: *const c_char) -> *mut c_char {
    log::save(kind(which), Path::new(&unsafe { arg(file) })).map_or_else(out, |()| std::ptr::null_mut())
}

/// EVENT_LOG for new lines from now on, or no more.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_log_follow(which: i32, on: bool) {
    let n = (which == 1) as usize;
    let round = ROUND.with(|r| {
        r[n].set(r[n].get() + 1);
        r[n].get()
    });
    if on {
        log::follow(kind(which), move || {
            let current = ROUND.with(|r| r[n].get() == round);
            if current {
                event(0, EVENT_LOG, if n == 1 { "1" } else { "0" });
            }
            current
        });
    }
}

// ---- when all transfers are done ------------------------------------------------------------

/// What can be chosen, one per line, in the order of the numbers.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_then_labels() -> *mut c_char {
    out(Then::ALL.map(Then::label).join("\n"))
}

/// What is chosen for the next time.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_then() -> i32 {
    Then::ALL.iter().position(|t| *t == afterwards::next()).unwrap_or(0) as i32
}

fn then(n: i32) -> Then {
    Then::ALL.get(n as usize).copied().unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_then_choose(n: i32) {
    afterwards::choose(then(n));
}

/// The seconds in which the user can say no; 0: none are given.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_then_seconds(n: i32) -> u32 {
    if then(n).waits() { afterwards::SECONDS } else { 0 }
}

/// The question with so many seconds left: title, text, button.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_then_question(n: i32, left: u32) -> *mut c_char {
    let (title, text, button) = then(n).question(left);
    out([title.as_str(), &text, button].join(FIELD))
}

/// Close the connection; its tabs say so.
fn disconnect(s: &shellship_model::vfs::Server) {
    conn::disconnect(s);
    for (id, b) in browsers() {
        if b.location().server() == Some(s) {
            event(id, EVENT_FAILED, &format!("Disconnected from {}.", s.label()));
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_disconnect(server: *const c_char) {
    let server = unsafe { arg(server) };
    if let Some(s) = conn::online().into_iter().find(|s| s.label() == server) {
        disconnect(&s);
    }
}

/// Disconnect the servers, or let the computer sleep or shut down.
#[unsafe(no_mangle)]
pub extern "C" fn shellship_then_do(n: i32) {
    let then = then(n);
    if then == Then::Disconnect {
        for s in conn::online() {
            disconnect(&s);
        }
    } else if then.waits() {
        shellship_model::exec::spawn_local(async move {
            if let Err(e) = afterwards::power(then).await {
                crate::ops::toast(&e);
            }
        });
    }
}
