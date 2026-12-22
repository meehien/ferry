//! The log window: what was copied and what failed, and what happened on the
//! connections (see `shellship_core::log`, which has no secrets in it).

use std::time::UNIX_EPOCH;

use shellship_core::log::{self as core, CONNECTIONS, Level, TRANSFERS};

pub use shellship_core::log::KEPT;

use crate::settings::{self, Change};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Transfers,
    Connections,
}

impl Kind {
    pub const ALL: [(Kind, &'static str); 2] = [(Kind::Transfers, "Transfers"), (Kind::Connections, "Connections")];

    fn log(self) -> &'static core::Log {
        match self {
            Kind::Transfers => &TRANSFERS,
            Kind::Connections => &CONNECTIONS,
        }
    }

    /// While there is nothing in it.
    pub fn empty(self) -> &'static str {
        match self {
            Kind::Transfers => "Finished and failed transfers are listed here until ShellShip is closed.",
            Kind::Connections => "What happens on the connections is listed here until ShellShip is closed. Passwords and the text of your commands are left out.",
        }
    }
}

/// How much of the connections is written down: settings value and label.
pub const LEVELS: &[(&str, &str)] = &[("errors", "Errors"), ("normal", "Logins and errors"), ("details", "Every command"), ("debug", "Everything, for finding a fault")];

fn level(id: &str) -> Level {
    match id {
        "errors" => Level::Error,
        "details" => Level::Detail,
        "debug" => Level::Debug,
        _ => Level::Normal,
    }
}

pub struct Line {
    pub number: u64,
    pub error: bool,
    /// "2026-12-22 17:31:05  box  text".
    pub text: String,
}

/// The lines after this number (0: all that are kept).
pub fn lines(kind: Kind, after: u64) -> Vec<Line> {
    let line = |l: core::Line| {
        let time = l.time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let server = if l.server.is_empty() { String::new() } else { format!("{}  ", l.server) };
        Line { number: l.number, error: l.level == Level::Error, text: format!("{}  {server}{}", crate::fmt::stamp(time), l.text.replace('\n', "\n    ")) }
    };
    kind.log().after(after).into_iter().map(line).collect()
}

/// All of it, to copy or to save.
pub fn text(kind: Kind) -> String {
    lines(kind, 0).into_iter().map(|l| l.text + "\n").collect()
}

pub fn is_empty(kind: Kind) -> bool {
    kind.log().is_empty()
}

pub fn clear(kind: Kind) {
    kind.log().clear();
}

/// Only for the user: there are names of files in it.
pub fn save(kind: Kind, file: &std::path::Path) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let made = std::fs::File::options().write(true).create(true).truncate(true).mode(0o600).open(file);
    made.and_then(|mut f| f.write_all(text(kind).as_bytes())).map_err(|e| format!("{}: {e}", file.display()))
}

/// Call `f` on the UI thread whenever there are new lines, until it returns false.
pub fn follow(kind: Kind, f: impl Fn() -> bool + 'static) {
    let mut new = kind.log().watch();
    crate::exec::spawn_local(async move {
        while new.changed().await.is_ok() && f() {}
    });
}

/// Use the level of the settings, now and when it changes (once, at startup).
pub fn start() {
    let apply = || CONNECTIONS.set_level(level(&settings::peek(|s| s.log_level.clone())));
    apply();
    settings::listen(move |change| {
        if change == Change::Session {
            apply();
        }
        true
    });
}

pub(crate) fn transfer(error: bool, text: String) {
    TRANSFERS.add(if error { Level::Error } else { Level::Normal }, "", || text);
}

pub(crate) fn connection(error: bool, server: &str, text: impl FnOnce() -> String) {
    core::log(if error { Level::Error } else { Level::Normal }, server, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfers_in_the_log() {
        let last = lines(Kind::Transfers, 0).last().map_or(0, |l| l.number);
        transfer(false, "Copied a".into());
        transfer(true, "Failed: b\n/srv/b: No space left".into());
        let new = lines(Kind::Transfers, last);
        let (a, b) = (new.iter().find(|l| l.text.ends_with("Copied a")).unwrap(), new.iter().find(|l| l.text.contains("Failed: b")).unwrap());
        assert!(!a.error && b.error && b.text.ends_with("\n    /srv/b: No space left"), "{}", b.text);
        assert_eq!(a.text.find("  "), Some("2026-12-22 17:31:05".len()));
        let file = std::env::temp_dir().join(format!("shellship-log-{}", std::process::id()));
        save(Kind::Transfers, &file).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("Copied a\n"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_file(file).unwrap();
        assert!(LEVELS.windows(2).all(|l| level(l[0].0) < level(l[1].0)));
    }
}
