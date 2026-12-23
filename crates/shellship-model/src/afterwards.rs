//! What happens when the last transfer is done: a notification, the servers
//! are disconnected, or the computer sleeps or shuts down. The last two are
//! chosen for one time only and never saved.

use std::cell::{Cell, RefCell};

use crate::settings;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Then {
    #[default]
    Nothing,
    Disconnect,
    Sleep,
    ShutDown,
}

/// The front ends give this much time to say no before the computer goes.
pub const SECONDS: u32 = 60;

impl Then {
    pub const ALL: [Then; 4] = [Then::Nothing, Then::Disconnect, Then::Sleep, Then::ShutDown];

    pub fn label(self) -> &'static str {
        match self {
            Then::Nothing if settings::peek(|s| s.disconnect_after) => "As in the Settings",
            Then::Nothing => "Do Nothing",
            Then::Disconnect => "Disconnect",
            Then::Sleep => "Sleep",
            Then::ShutDown => "Shut Down",
        }
    }

    /// Does the user get time to stop it?
    pub fn waits(self) -> bool {
        matches!(self, Then::Sleep | Then::ShutDown)
    }

    /// With so many seconds left: a title, a text, and the button that does it now.
    pub fn question(self, left: u32) -> (String, String, &'static str) {
        let (what, now) = if self == Then::Sleep { ("goes to sleep", "Sleep Now") } else { ("shuts down", "Shut Down Now") };
        ("All Transfers Have Ended".into(), format!("The computer {what} in {left} second{}.", if left == 1 { "" } else { "s" }), now)
    }
}

/// All transfers have ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    /// For a notification; empty: none is wanted.
    pub text: String,
    pub failed: bool,
    pub then: Then,
}

type Listener = Box<dyn Fn(&Ended)>;

thread_local! {
    static NEXT: Cell<Then> = const { Cell::new(Then::Nothing) };
    /// Done and failed since the queue was empty.
    static COUNT: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

/// What was chosen for the next time.
pub fn next() -> Then {
    NEXT.get()
}

pub fn choose(then: Then) {
    NEXT.set(then);
}

/// How the front end shows the notification and does the rest.
pub fn listen(f: impl Fn(&Ended) + 'static) {
    LISTENER.with(|l| *l.borrow_mut() = Some(Box::new(f)));
}

/// A transfer has ended; `failed`: None when the user stopped it.
pub(crate) fn count(failed: Option<bool>, last: bool) {
    let (done, wrong) = COUNT.get();
    COUNT.set(match failed {
        Some(false) => (done + 1, wrong),
        Some(true) => (done, wrong + 1),
        None => (done, wrong),
    });
    if !last {
        return;
    }
    let (done, wrong) = COUNT.take();
    let chosen = NEXT.take();
    // Whoever stops the last one is there, and has other plans.
    if failed.is_none() {
        return;
    }
    let (notify, disconnect) = settings::peek(|s| (s.notify_after, s.disconnect_after));
    let many = |n: u32| format!("{n} transfer{}", if n == 1 { "" } else { "s" });
    let text = match (done, wrong) {
        (d, 0) => format!("{} done", many(d)),
        (0, w) => format!("{} failed", many(w)),
        (d, w) => format!("{} done, {w} failed", many(d)),
    };
    let ended = Ended {
        text: if notify { text } else { String::new() },
        failed: wrong > 0,
        then: if chosen == Then::Nothing && disconnect { Then::Disconnect } else { chosen },
    };
    LISTENER.with(|l| {
        if let Some(f) = l.borrow().as_ref() {
            f(&ended);
        }
    });
}

/// Let the computer sleep, or shut it down.
pub async fn power(then: Then) -> Result<(), String> {
    if !then.waits() {
        return Ok(());
    }
    let (program, args) = command(then)?;
    let out = crate::rt::blocking(move || crate::util::tool(program).args(args).stdin(std::process::Stdio::null()).output()).await;
    match out {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => Err(format!("{program}: {e}")),
    }
}

fn command(then: Then) -> Result<(&'static str, Vec<&'static str>), String> {
    let sleep = then == Then::Sleep;
    if cfg!(windows) {
        // `rundll32` would hibernate instead.
        let script = "Add-Type -AssemblyName System.Windows.Forms; if (-not [Windows.Forms.Application]::SetSuspendState('Suspend', $false, $false)) { exit 1 }";
        return Ok(if sleep { ("powershell.exe", vec!["-NoProfile", "-NonInteractive", "-Command", script]) } else { ("shutdown.exe", vec!["/s", "/t", "0"]) });
    }
    if cfg!(target_os = "macos") {
        return Ok(if sleep { ("pmset", vec!["sleepnow"]) } else { ("osascript", vec!["-e", "tell application \"System Events\" to shut down"]) });
    }
    // elogind has them in loginctl.
    let program = ["systemctl", "loginctl"].into_iter().find(|p| crate::util::find_program(p).is_some()).ok_or("Neither systemctl nor loginctl is installed.")?;
    Ok((program, vec![if sleep { "suspend" } else { "poweroff" }]))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn when_the_queue_ends() {
        crate::options::tests::in_a_file(|_| {
            let seen: Rc<RefCell<Vec<Ended>>> = Rc::default();
            let s = seen.clone();
            listen(move |e| s.borrow_mut().push(e.clone()));
            let last = || seen.borrow_mut().pop();
            count(Some(false), false);
            assert_eq!(last(), None);
            count(Some(true), true);
            assert_eq!(last(), Some(Ended { text: "1 transfer done, 1 failed".into(), failed: true, then: Then::Nothing }));
            choose(Then::ShutDown);
            count(Some(false), false);
            count(Some(false), true);
            assert_eq!(last(), Some(Ended { text: "2 transfers done".into(), failed: false, then: Then::ShutDown }));
            // Once only.
            count(Some(false), true);
            assert_eq!(last().unwrap().then, Then::Nothing);
            choose(Then::Sleep);
            count(None, true);
            assert_eq!((last(), next()), (None, Then::Nothing));
            settings::update(settings::Change::Transfers, |s| (s.notify_after, s.disconnect_after) = (false, true));
            count(Some(false), true);
            assert_eq!(last(), Some(Ended { text: String::new(), failed: false, then: Then::Disconnect }));
            choose(Then::Sleep);
            count(Some(false), true);
            assert_eq!(last().unwrap().then, Then::Sleep);
        });
    }
}
