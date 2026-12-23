//! What a script gets from shellship-cli: exit codes with a fixed meaning, one
//! JSON object per line, and a log file.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use shellship_core::log::{CONNECTIONS, Level, TRANSFERS};
use shellship_core::transfer;
use shellship_model::log::{Kind, lines};

/// The README lists them. They never change.
pub mod code {
    pub const DONE: i32 = 0;
    /// Some of it, or all, could not be done.
    pub const FAILED: i32 = 1;
    /// The command line is wrong (also from clap).
    pub const USAGE: i32 = 2;
    /// No connection, no login, or the connection was lost.
    pub const CONNECTION: i32 = 3;
    /// All was done but the names that somebody has to decide about.
    pub const CONFLICTS: i32 = 4;
    pub const STOPPED: i32 = 130;
}

/// An error with its own exit code.
#[derive(Debug)]
pub struct Exit(pub i32, pub String);

impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

impl std::error::Error for Exit {}

pub fn code_of(e: &anyhow::Error) -> i32 {
    match e.downcast_ref::<Exit>() {
        Some(e) => e.0,
        None if transfer::is_cancelled(e) => code::STOPPED,
        None if transfer::has_lost(e) => code::CONNECTION,
        None => code::FAILED,
    }
}

/// An object with these names, in this order.
pub struct Json(String);

impl Json {
    pub fn event(name: &str) -> Json {
        Json("{".into()).text("event", name)
    }

    fn add(mut self, name: &str, value: &str) -> Json {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        quote(&mut self.0, name);
        self.0.push(':');
        self.0.push_str(value);
        self
    }

    pub fn text(self, name: &str, value: &str) -> Json {
        let mut v = String::new();
        quote(&mut v, value);
        self.add(name, &v)
    }

    pub fn number(self, name: &str, value: impl Into<i64>) -> Json {
        self.add(name, &value.into().to_string())
    }

    pub fn count(self, name: &str, value: u64) -> Json {
        self.add(name, &value.to_string())
    }

    pub fn on(self, name: &str, value: bool) -> Json {
        self.add(name, if value { "true" } else { "false" })
    }

    /// Left out when there is no value.
    pub fn maybe<T>(self, value: Option<T>, add: impl FnOnce(Json, T) -> Json) -> Json {
        match value {
            Some(v) => add(self, v),
            None => self,
        }
    }

    fn end(self) -> String {
        self.0 + "}"
    }
}

fn quote(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Names can come from the server: nothing in them reaches the terminal as a command.
pub fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

pub struct Out {
    pub json: bool,
    log: Option<Arc<LogFile>>,
}

impl Out {
    pub fn new(json: bool, log: Option<Arc<LogFile>>) -> Out {
        Out { json, log }
    }

    /// One line with the text, or the object.
    pub fn say(&self, text: impl FnOnce() -> String, json: impl FnOnce() -> Json) {
        print(&if self.json { json().end() } else { text() });
    }

    /// Only for programs.
    pub fn object(&self, json: impl FnOnce() -> Json) {
        if self.json {
            print(&json().end());
        }
    }

    /// Only for people.
    pub fn note(&self, text: &str) {
        if !self.json {
            let _ = writeln!(std::io::stderr(), "{text}");
        }
    }

    pub fn error(&self, text: &str) {
        self.object(|| Json::event("error").text("text", text));
        self.note(&format!("error: {}", text.lines().map(plain).collect::<Vec<_>>().join("\n")));
    }

    /// The program ends here, always.
    pub fn exit(&self, code: i32) -> ! {
        self.object(|| Json::event("end").number("code", code));
        if let Some(l) = &self.log {
            l.write();
        }
        std::process::exit(code)
    }
}

fn print(line: &str) {
    // Nobody reads any more ("| head").
    if writeln!(std::io::stdout(), "{line}").is_err() {
        std::process::exit(code::FAILED);
    }
}

/// What happened on the connections and in the transfers, as in ShellShip's log window.
pub struct LogFile {
    file: Mutex<(File, [u64; 2])>,
}

impl LogFile {
    /// Only the user can read a new one: there are names of files in it.
    pub fn open(path: &Path) -> std::io::Result<LogFile> {
        let mut options = File::options();
        options.append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Ok(LogFile { file: Mutex::new((options.open(path)?, [0; 2])) })
    }

    /// Add what is new.
    pub fn write(&self) {
        let mut f = self.file.lock().unwrap();
        let mut new = Vec::new();
        for (n, (kind, _)) in Kind::ALL.iter().enumerate() {
            let some = lines(*kind, f.1[n]);
            f.1[n] = some.last().map_or(f.1[n], |l| l.number);
            new.extend(some);
        }
        // They begin with the time.
        new.sort_by(|a, b| a.text.get(..19).cmp(&b.text.get(..19)));
        let text: String = new.into_iter().map(|l| l.text + "\n").collect();
        let _ = f.0.write_all(text.as_bytes());
    }

    /// Write whenever there is something.
    pub fn follow(self: Arc<Self>) {
        let (mut a, mut b) = (CONNECTIONS.watch(), TRANSFERS.watch());
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    r = a.changed() => if r.is_err() { return },
                    r = b.changed() => if r.is_err() { return },
                }
                self.write();
            }
        });
    }
}

/// For the log: a command that does not go over the transfer queue.
pub fn done(error: bool, text: String) {
    TRANSFERS.add(if error { Level::Error } else { Level::Normal }, "", || text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_lines() {
        let j = Json::event("x").text("path", "a \"b\"\\\n\u{1b}é").count("size", u64::MAX).on("folder", false).maybe(None::<i64>, |j, n| j.number("no", n)).maybe(Some(-1), |j, n| j.number("yes", n));
        assert_eq!(j.end(), r#"{"event":"x","path":"a \"b\"\\\n\u001bé","size":18446744073709551615,"folder":false,"yes":-1}"#);
        assert_eq!(plain("a\u{1b}[31m"), "a?[31m");
    }

    #[test]
    fn codes() {
        use anyhow::Context;
        let lost = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::BrokenPipe)).context("sending");
        assert_eq!(code_of(&lost), code::CONNECTION);
        assert_eq!(code_of(&anyhow::anyhow!("no such file")), code::FAILED);
        assert_eq!(code_of(&anyhow::Error::from(Exit(code::USAGE, "x".into())).context("y")), code::USAGE);
        let r: anyhow::Result<()> = Err(Exit(code::CONFLICTS, "x".into())).context("z");
        assert_eq!(code_of(&r.unwrap_err()), code::CONFLICTS);
    }

    #[test]
    fn log_file() {
        let path = std::env::temp_dir().join(format!("shellship-cli-log-{}", std::process::id()));
        for text in ["one", "two"] {
            let l = LogFile::open(&path).unwrap();
            l.write();
            done(false, format!("Copied {text}"));
            l.write();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // The second file goes on after the first one, and the log is new in each program.
        assert_eq!((text.matches("Copied one").count(), text.matches("Copied two").count()), (2, 1), "{text}");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&path.metadata().unwrap().permissions()) & 0o777, 0o600);
        std::fs::remove_file(path).unwrap();
    }
}
