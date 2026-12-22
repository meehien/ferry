//! What happened, for the user to read: on the connections and in the
//! transfers. It is kept in memory only.
//!
//! Passwords, passphrases, keys and one-time codes never go in, and neither
//! does the text of the user's own commands, which can have one in it. The
//! test `log_without_secrets` looks for them.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use tokio::sync::watch;

/// So many lines are kept.
pub const KEPT: usize = 5000;
/// Of a line, in characters.
const LONGEST: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// What went wrong.
    Error,
    /// Logins, the ways that were tried, connections that end.
    Normal,
    /// Each command and each channel.
    Detail,
    /// Each request for a file, and what OpenSSH says with `-v`.
    Debug,
}

#[derive(Clone, Debug)]
pub struct Line {
    /// Counts from 1, for [`Log::after`].
    pub number: u64,
    pub time: SystemTime,
    pub level: Level,
    /// Empty: no server in particular.
    pub server: String,
    pub text: String,
}

pub struct Log {
    level: AtomicU8,
    lines: Mutex<VecDeque<Line>>,
    last: watch::Sender<u64>,
}

pub static CONNECTIONS: LazyLock<Log> = LazyLock::new(Log::new);
pub static TRANSFERS: LazyLock<Log> = LazyLock::new(Log::new);

/// Add a line about a connection. `text` is made only when somebody wants it.
pub fn log(level: Level, server: &str, text: impl FnOnce() -> String) {
    CONNECTIONS.add(level, server, text);
}

impl Log {
    fn new() -> Log {
        Log { level: AtomicU8::new(Level::Normal as u8), lines: Mutex::default(), last: watch::Sender::new(0) }
    }

    pub fn set_level(&self, level: Level) {
        self.level.store(level as u8, Ordering::Relaxed);
    }

    pub fn wants(&self, level: Level) -> bool {
        level as u8 <= self.level.load(Ordering::Relaxed)
    }

    pub fn add(&self, level: Level, server: &str, text: impl FnOnce() -> String) {
        if !self.wants(level) {
            return;
        }
        // Some of it comes from the server.
        let text: String = text().trim().chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).take(LONGEST).collect();
        if text.is_empty() {
            return;
        }
        let mut lines = self.lines.lock().unwrap();
        let number = *self.last.borrow() + 1;
        if lines.len() == KEPT {
            lines.pop_front();
        }
        lines.push_back(Line { number, time: SystemTime::now(), level, server: server.into(), text });
        self.last.send_replace(number);
    }

    /// The lines after this number (0: all).
    pub fn after(&self, number: u64) -> Vec<Line> {
        let lines = self.lines.lock().unwrap();
        lines.iter().skip(lines.partition_point(|l| l.number <= number)).cloned().collect()
    }

    pub fn clear(&self) {
        self.lines.lock().unwrap().clear();
        self.last.send_modify(|_| ());
    }

    pub fn is_empty(&self) -> bool {
        self.lines.lock().unwrap().is_empty()
    }

    /// Tells when there is something new.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.last.subscribe()
    }
}

/// A command for a server on one line.
pub(crate) fn one_line(command: &[u8]) -> String {
    String::from_utf8_lossy(command).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect()
}

/// A line of `ssh -v` without the commands and variables of the user's
/// configuration. None: it is not one of its lines.
pub(crate) fn from_ssh(line: &str) -> Option<&str> {
    let text = line.strip_prefix("debug").and_then(|l| l.strip_prefix(['1', '2', '3'])).and_then(|l| l.strip_prefix(": "));
    let text = text.or_else(|| line.starts_with("OpenSSH_").then_some(line))?;
    let lower = text.to_ascii_lowercase();
    let end = match (lower.find("command"), lower.find("env ")) {
        (Some(at), _) => text[at..].find([':', '\'', '"', '=']).map(|n| at + n),
        (None, Some(at)) => text[at..].find('=').map(|n| at + n),
        _ => None,
    };
    Some(text[..end.unwrap_or(text.len())].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_a_log() {
        let l = Log::new();
        l.add(Level::Detail, "box", || unreachable!("nobody wants it"));
        l.add(Level::Normal, "box", || "one\u{1b}[31m\n".into());
        l.set_level(Level::Detail);
        l.add(Level::Detail, "", || "two".into());
        let all = l.after(0);
        assert_eq!(all.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["one[31m", "two"]);
        assert_eq!(l.after(all[0].number).len(), 1);
        for n in 0..KEPT {
            l.add(Level::Error, "", || n.to_string());
        }
        let all = l.after(0);
        assert_eq!((all.len(), all[0].number, all[KEPT - 1].text.clone()), (KEPT, 3, (KEPT - 1).to_string()));
        l.clear();
        l.add(Level::Error, "", || "x".into());
        assert_eq!(l.after(all[KEPT - 1].number).len(), 1);
    }

    #[test]
    fn what_ssh_says() {
        for (line, text) in [
            ("debug1: Authenticating to box:22 as 'me'", Some("Authenticating to box:22 as 'me'")),
            ("OpenSSH_10.2p1, OpenSSL 3.6.0", Some("OpenSSH_10.2p1, OpenSSL 3.6.0")),
            ("debug1: Executing proxy command: exec nc -x user:secret@proxy box 22", Some("Executing proxy command")),
            ("debug3: command 'secret' ", Some("command")),
            ("debug1: Sending command: x secret", Some("Sending command")),
            ("debug1: channel 0: setting env TOKEN = \"secret\"", Some("channel 0: setting env TOKEN")),
            ("me@box: Permission denied (publickey).", None),
        ] {
            assert_eq!(from_ssh(line), text);
        }
    }
}
