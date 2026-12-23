//! shellship-cli as a script uses it, against a real server. The settings are
//! those of `shellship-core/tests/sftp_server.rs`; the server must be this
//! computer, because its files are compared directly.
//! `scripts/test-integration.sh` runs it.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Setup {
    host: String,
    engine: String,
    here: PathBuf,
    there: PathBuf,
}

/// None: there is no server.
fn setup(name: &str) -> Option<Setup> {
    let (Ok(host), Ok(there)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST and SHELLSHIP_TEST_DIR");
        return None;
    };
    let here = std::env::temp_dir().join(format!("shellship-cli-{name}-{}", std::process::id()));
    let there = Path::new(&there).join(format!("cli-{name}"));
    for d in [&here, &there] {
        let _ = std::fs::remove_dir_all(d);
        std::fs::create_dir_all(d).unwrap();
    }
    Some(Setup { host, engine: std::env::var("SHELLSHIP_TEST_ENGINE").unwrap_or_else(|_| "auto".into()), here, there })
}

/// Without a terminal, as cron starts it.
fn cli() -> Command {
    let mut c = Command::new(std::env::var("SHELLSHIP_CLI").unwrap_or_else(|_| env!("CARGO_BIN_EXE_shellship-cli").into()));
    c.stdin(Stdio::null());
    // SAFETY: setsid can be called between fork and exec.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    c
}

impl Setup {
    fn command(&self) -> Command {
        let mut c = cli();
        c.args(["--engine", &self.engine, &self.host]);
        c
    }

    /// The exit code, and what was printed.
    fn sync(&self, args: &[&str]) -> (i32, String) {
        let mut c = self.command();
        c.arg("sync").args([&self.here, &self.there]).args(args);
        ended(c)
    }

    fn end(self) {
        for d in [self.here, self.there] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }
}

fn ended(mut c: Command) -> (i32, String) {
    let out = c.output().unwrap();
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    (out.status.code().expect("no signal ended it"), String::from_utf8(out.stdout).unwrap())
}

fn read(p: PathBuf) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

fn mode(p: &Path, mode: u32) {
    std::fs::set_permissions(p, PermissionsExt::from_mode(mode)).unwrap();
}

#[test]
fn one_sync() {
    let Some(s) = setup("sync") else { return };
    std::fs::create_dir(s.here.join("sub")).unwrap();
    std::fs::write(s.here.join("a \"b\""), "1").unwrap();
    std::fs::write(s.here.join("sub/two"), "2").unwrap();
    std::fs::write(s.here.join("left.log"), "x").unwrap();
    std::fs::write(s.there.join("old"), "xyz").unwrap();
    let options = ["--json", "--delete", "--leave-out", "*.log"];

    let (code, text) = s.sync(&[&options[..], &["--dry-run"]].concat());
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(r#"{"event":"change","action":"copy","on":"server","path":"a \"b\"","folder":false,"size":1,"#), "{text}");
    assert!(text.contains(r#""action":"delete","on":"server","path":"old""#), "{text}");
    assert!(s.there.join("old").exists() && !s.there.join("sub").exists(), "it did something");

    let log = s.here.with_extension("log");
    let (code, text) = s.sync(&[&options[..], &["--log", log.to_str().unwrap()]].concat());
    assert_eq!(code, 0, "{text}");
    assert_eq!((read(s.there.join("a \"b\"")), read(s.there.join("sub/two"))), (Some("1".into()), Some("2".into())));
    assert!(!s.there.join("old").exists() && !s.there.join("left.log").exists());
    assert!(text.contains(r#""files_copied":2,"bytes_copied":2}"#), "{text}");
    assert!(text.ends_with("{\"event\":\"end\",\"code\":0}\n"), "{text}");
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(logged.contains("Connected in") && logged.contains("Deleted"), "{logged}");
    std::fs::remove_file(log).unwrap();

    // Nothing is left to do.
    let (code, text) = s.sync(&options);
    assert_eq!((code, text.contains("\"change\"")), (0, false), "{text}");
    // For people.
    std::fs::write(s.here.join("sub/three"), "3").unwrap();
    let (code, text) = s.sync(&["--leave-out", "*.log"]);
    assert_eq!((code, text.as_str()), (0, "copy     server  sub/three\n"));
    // The other way.
    std::fs::write(s.there.join("back"), "b").unwrap();
    assert_eq!(s.sync(&["--direction", "to-local"]).0, 0);
    assert_eq!(read(s.here.join("back")).as_deref(), Some("b"));

    // A name that is a file here and a folder there is for a person to decide.
    std::fs::create_dir(s.here.join("both")).unwrap();
    std::fs::write(s.there.join("both"), "x").unwrap();
    let (code, text) = s.sync(&["--json"]);
    assert_eq!((code, text.contains(r#""action":"conflict","path":"both""#)), (4, true), "{text}");
    s.end();
}

#[test]
fn what_went_wrong() {
    let Some(s) = setup("wrong") else { return };
    std::fs::write(s.there.join("keep"), "another size").unwrap();
    // An empty folder is more likely a missing disk.
    assert_eq!(s.sync(&["--delete"]).0, 1);
    assert!(s.there.join("keep").exists());
    for wrong in [&["--delete", "--direction", "both"][..], &["--watch", "--direction", "to-local"], &["--watch", "--dry-run"], &["--nonsense"]] {
        assert_eq!(s.sync(wrong).0, 2, "{wrong:?}");
    }
    for (path, code) in [("/no/such/folder", 1), (s.there.to_str().unwrap(), 0)] {
        let mut c = s.command();
        c.args(["ls", path, "--json"]);
        let (got, text) = ended(c);
        assert_eq!((got, text.contains("\"error\"")), (code, code != 0), "{text}");
    }
    // One file can not be read. The others are copied, and nothing is deleted.
    std::fs::write(s.here.join("good"), "1").unwrap();
    std::fs::write(s.here.join("secret"), "12").unwrap();
    mode(&s.here.join("secret"), 0);
    let (code, text) = s.sync(&["--json", "--delete"]);
    assert_eq!((code, text.contains(r#"{"event":"error","text":"#)), (1, true), "{text}");
    assert!(s.there.join("good").exists());
    assert!(s.there.join("keep").exists(), "it deleted after an error");
    // Nobody listens on port 1.
    for command in [vec!["ls", "/"], vec!["sync", s.here.to_str().unwrap(), "/tmp"]] {
        let mut c = cli();
        c.args(["--engine", &s.engine, "-p", "1", "127.0.0.1"]).args(command);
        assert_eq!(ended(c).0, 3);
    }
    s.end();
}

/// The key of the server is not known: a person would be asked.
#[test]
fn no_questions() {
    let Some(s) = setup("questions") else { return };
    let (asked, askpass) = (s.here.join("asked"), s.here.join("askpass"));
    std::fs::write(&askpass, format!("#!/bin/sh\necho x >> {}\necho yes\n", asked.display())).unwrap();
    mode(&askpass, 0o755);
    for command in [vec!["ls", "/"], vec!["sync", s.here.to_str().unwrap(), s.there.to_str().unwrap()]] {
        let mut c = cli();
        c.args(["--engine", &s.engine]);
        for o in ["StrictHostKeyChecking=ask", "UserKnownHostsFile=/dev/null", "ControlPath=none", "ControlMaster=no"] {
            c.args(["-o", o]);
        }
        c.arg(&s.host).args(command).env("SSH_ASKPASS", &askpass).env("SSH_ASKPASS_REQUIRE", "prefer").env("DISPLAY", ":0");
        let begun = Instant::now();
        assert_eq!(ended(c).0, 3);
        assert!(begun.elapsed() < Duration::from_secs(20));
        assert!(!asked.exists(), "it asked");
    }
    s.end();
}

#[test]
fn watched_folder() {
    let Some(s) = setup("watch") else { return };
    std::fs::write(s.here.join("one"), "1").unwrap();
    let mut c = s.command();
    c.arg("sync").args([&s.here, &s.there]).args(["--watch", "--delete", "--json"]).stdout(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    // Read until it is in sync and this is true.
    let mut until = |what: &str, point: &dyn Fn() -> bool| {
        for l in lines.by_ref() {
            let l = l.unwrap();
            assert!(!l.contains("problem"), "{what}: {l}");
            if l.contains(r#""state":"in-sync""#) && point() {
                return;
            }
        }
        panic!("{what}: it ended");
    };
    until("the first comparison", &|| read(s.there.join("one")).as_deref() == Some("1"));
    std::fs::write(s.here.join("two"), "2").unwrap();
    until("a new file", &|| read(s.there.join("two")).as_deref() == Some("2"));
    std::fs::remove_file(s.here.join("one")).unwrap();
    until("a deleted file", &|| !s.there.join("one").exists());
    // SAFETY: it is our own child, which was not waited for.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let last = lines.last().unwrap().unwrap();
    assert_eq!((child.wait().unwrap().code(), last.as_str()), (Some(0), r#"{"event":"end","code":0}"#));
    s.end();
}
