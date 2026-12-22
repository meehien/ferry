//! The transfer queue against a real server whose connection ends in between.
//! The settings are those of `shellship-core/tests/sftp_server.rs`; the server must
//! be this computer, because its files are compared directly.
//! `scripts/test-integration.sh` runs it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use shellship_core::rules::{Masks, Replace, Rules};
use shellship_model::exec::{self, Executor, LocalFuture};
use shellship_model::jobs::{self, Item, Job, Op, State};
use shellship_model::vfs::{Location, Server};

/// The main loop of a front end.
struct TestLoop;

impl Executor for TestLoop {
    fn spawn_local(&self, f: LocalFuture) {
        tokio::task::spawn_local(f);
    }
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
        tokio::task::spawn_local(async move {
            tokio::time::sleep(d).await;
            f();
        });
    }
    fn every(&self, d: Duration, mut f: Box<dyn FnMut() -> bool>) {
        tokio::task::spawn_local(async move {
            while f() {
                tokio::time::sleep(d).await;
            }
        });
    }
}

const SPEED: u64 = 60 << 20;

/// Wait until the job is at this point; false when it ended before.
async fn reach(job: &Job, point: impl Fn(&Job) -> bool) -> bool {
    let mut limited = None;
    while !point(job) {
        if job.state.borrow().finished() {
            return false;
        }
        // Each try has its own counters.
        let now = job.progress.borrow().clone();
        if !limited.as_ref().is_some_and(|l| Arc::ptr_eq(l, &now)) {
            now.set_limit(SPEED);
            limited = Some(now);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    true
}

async fn close(server: &Server) {
    let conn = shellship_model::conn::peek(server).expect("connected");
    shellship_model::rt::run(async move { conn.master.close().await }).await.unwrap();
}

fn assert_same(a: &Path, b: &Path) {
    let out = std::process::Command::new("diff").arg("-r").args([a, b]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn lost_connections() {
    let (Ok(host), Ok(there), Ok(port)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR"), std::env::var("SHELLSHIP_TEST_PORT")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST, SHELLSHIP_TEST_DIR and SHELLSHIP_TEST_PORT");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, async {
        exec::install(TestLoop);
        let base = std::env::temp_dir().join(format!("shellship-queue-{}", std::process::id()));
        let there = PathBuf::from(there).join("queue");
        for d in [&base, &there] {
            let _ = std::fs::remove_dir_all(d);
        }
        // A large file, and a folder with many small ones and a large one.
        let from = base.join("from");
        std::fs::create_dir_all(from.join("tree")).unwrap();
        let data: Vec<u8> = (0..150u32 << 18).flat_map(|n| n.wrapping_mul(0x9E37_79B1).to_le_bytes()).collect();
        std::fs::write(from.join("large"), &data).unwrap();
        for d in 0..20 {
            std::fs::create_dir_all(from.join(format!("tree/{d}"))).unwrap();
            for f in 0..100 {
                std::fs::write(from.join(format!("tree/{d}/{f}")), &data[f * 100..f * 700]).unwrap();
            }
        }
        std::fs::write(from.join("tree/large"), &data[..100 << 20]).unwrap();

        let server = Server::new(&host);
        let other = Server { port: Some(port.parse().unwrap()), ..Server::new(&host) };
        let on = |s: &Server, d: &str| Location::Remote { server: s.clone(), path: there.join(d).to_string_lossy().into_owned() };
        for d in [there.join("up"), there.join("second"), base.join("back")] {
            std::fs::create_dir_all(d).unwrap();
        }
        for (source, target, breaks) in [
            (Location::Local(from.clone()), on(&server, "up"), [(90, &server), (160, &server), (170, &server)]),
            (on(&server, "up"), Location::Local(base.join("back")), [(90, &server), (160, &server), (170, &server)]),
            (on(&server, "up"), on(&other, "second"), [(90, &server), (200, &other), (400, &server)]),
        ] {
            let items = vec![
                Item { src: source.join("large"), is_dir: false, size: data.len() as u64, target_name: "large".into() },
                Item { src: source.join("tree"), is_dir: true, size: 0, target_name: "tree".into() },
            ];
            println!("{} to {}", source.display(), target.display());
            let job = jobs::add(Op::Copy, items, Some(target.clone()), false);
            let there = |j: &Job| j.progress.borrow().bytes.load(Relaxed) + j.progress.borrow().skipped.load(Relaxed);
            // With a copy between two servers, first from the one and then to the other.
            for (point, breaks) in breaks {
                assert!(reach(&job, |j| there(j) >= point << 20 && shellship_model::conn::peek(breaks).is_some()).await, "{:?}", job.state.borrow());
                let now = job.progress.borrow().clone();
                close(breaks).await;
                assert!(reach(&job, |j| !Arc::ptr_eq(&now, &j.progress.borrow())).await, "{:?}", job.state.borrow());
                println!("  broke at {} MiB", point);
            }
            job.progress.borrow().set_limit(0);
            while !job.state.borrow().finished() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            println!("  {}; {} MiB in the last try", jobs::status(&job), job.bytes() >> 20);
            assert_eq!(*job.state.borrow(), State::Done);
            assert_eq!(jobs::fraction(&job), Some(1.0));
            assert!(there(&job) - job.bytes() >= 150 << 20, "the first file again");
            assert_same(&from, &match &target {
                Location::Local(p) => p.clone(),
                Location::Remote { path, .. } => path.into(),
            });
        }
        for d in [&base, &there] {
            std::fs::remove_dir_all(d).unwrap();
        }
    });
}

#[test]
fn copies_on_one_server() {
    let (Ok(host), Ok(there)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST and SHELLSHIP_TEST_DIR");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, async {
        exec::install(TestLoop);
        let base = PathBuf::from(there).join("one-server");
        let _ = std::fs::remove_dir_all(&base);
        let write = |p: &str, text: &str, day: u64| {
            let p = base.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            std::fs::File::open(&p).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(day * 86_400)).unwrap();
        };
        for (p, text, day) in [("from/tree/a", "new", 9000), ("from/tree/b", "new", 9000), ("from/tree/x.log", "log", 9000), ("to/tree/a", "old", 8000), ("to/tree/b", "later", 9500), ("to/tree/c", "stays", 1)] {
            write(p, text, day);
        }
        std::os::unix::fs::symlink("tree", base.join("from/link")).unwrap();
        let server = Server::new(&host);
        let on = |d: &str| Location::Remote { server: server.clone(), path: base.join(d).to_string_lossy().into_owned() };
        let copy = async |name: &str, to: &str, rules: Rules| {
            let job = jobs::add_with(Op::Copy, vec![Item { src: on("from").join(name), is_dir: true, size: 0, target_name: name.into() }], on(to), rules);
            while !job.state.borrow().finished() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(*job.state.borrow(), State::Done);
        };
        let read = |p: &str| std::fs::read_to_string(base.join(p)).unwrap_or_default();
        // Into the folder that is there, and only over what is older.
        copy("tree", "to", Rules { replace: Replace::Older, ..Rules::default() }).await;
        assert!(!base.join("to/tree/tree").exists());
        assert_eq!([read("to/tree/a"), read("to/tree/b"), read("to/tree/c"), read("to/tree/x.log")], ["new", "later", "stays", "log"]);
        copy("tree", "to", Rules::default()).await;
        assert_eq!([read("to/tree/b"), read("to/tree/c")], ["new", "stays"]);
        // Something is left out, so that it goes through this computer.
        std::fs::create_dir_all(base.join("some")).unwrap();
        copy("tree", "some", Rules { masks: Masks::parse("*.log"), ..Rules::default() }).await;
        assert!(read("some/tree/a") == "new" && !base.join("some/tree/x.log").exists());
        // A link stays a link.
        copy("link", "to", Rules::default()).await;
        assert_eq!(std::fs::read_link(base.join("to/link")).unwrap(), Path::new("tree"));
        std::fs::remove_dir_all(&base).unwrap();
    });
}
