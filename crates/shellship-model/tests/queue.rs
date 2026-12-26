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
fn errors_of_single_items() {
    let (Ok(host), Ok(there)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST and SHELLSHIP_TEST_DIR");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, async {
        exec::install(TestLoop);
        let base = std::env::temp_dir().join(format!("shellship-queue-errors-{}", std::process::id()));
        let there = PathBuf::from(there).join("errors-queue");
        for d in [&base, &there] {
            let _ = std::fs::remove_dir_all(d);
        }
        for d in [base.join("from/tree"), there.join("up"), base.join("down")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let closed = |p: &Path, yes: bool| std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(if yes { 0 } else { 0o644 })).unwrap();
        let names = ["file", "tree", "last"];
        for f in ["file", "tree/closed", "tree/open", "last"] {
            std::fs::write(base.join("from").join(f), f).unwrap();
        }
        let up = Location::Remote { server: Server::new(&host), path: there.join("up").to_string_lossy().into_owned() };
        let end = async |job: &Job| while !job.state.borrow().finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        for (from, from_path, to, to_path) in [(Location::Local(base.join("from")), base.join("from"), up.clone(), there.join("up")), (up, there.join("up"), Location::Local(base.join("down")), base.join("down"))] {
            closed(&from_path.join("file"), true);
            closed(&from_path.join("tree/closed"), true);
            let items = names.map(|n| Item { src: from.join(n), is_dir: n == "tree", size: 4, target_name: n.into() }).to_vec();
            let job = jobs::add(Op::Move, items, Some(to), false);
            end(&job).await;
            assert!(matches!(&*job.state.borrow(), State::Failed(why) if why.contains("1 more")), "{:?}", job.state.borrow());
            assert!(job.errors.borrow()[0].contains("file") && job.errors.borrow()[1].contains("closed"), "{:?}", job.errors.borrow());
            let is = |d: &Path| ["file", "tree/closed", "tree/open", "last"].map(|n| d.join(n).exists());
            assert_eq!((is(&from_path), is(&to_path)), ([true, true, true, false], [false, false, true, true]));
            // Only what had errors has another turn.
            let inode = || std::os::unix::fs::MetadataExt::ino(&to_path.join("tree/open").metadata().unwrap());
            let before = inode();
            closed(&from_path.join("file"), false);
            closed(&from_path.join("tree/closed"), false);
            jobs::retry(&job);
            end(&job).await;
            assert_eq!(*job.state.borrow(), State::Done);
            assert_eq!((is(&from_path), is(&to_path), inode()), ([false; 4], [true; 4], before));
        }
        for d in [&base, &there] {
            std::fs::remove_dir_all(d).unwrap();
        }
    });
}

#[test]
fn links_between_computers() {
    let (Ok(host), Ok(there), Ok(port)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR"), std::env::var("SHELLSHIP_TEST_PORT")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST, SHELLSHIP_TEST_DIR and SHELLSHIP_TEST_PORT");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, async {
        exec::install(TestLoop);
        let base = std::env::temp_dir().join(format!("shellship-queue-links-{}", std::process::id()));
        let there = PathBuf::from(there).join("links-queue");
        for d in [&base, &there] {
            let _ = std::fs::remove_dir_all(d);
        }
        for d in [base.join("from/tree"), base.join("back"), there.join("up"), there.join("second")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(base.join("from/tree/file"), "text").unwrap();
        for (target, name) in [("file", "in"), ("/etc/hostname", "out")] {
            std::os::unix::fs::symlink(target, base.join("from/tree").join(name)).unwrap();
        }
        let on = |s: Server, d: &str| Location::Remote { server: s, path: there.join(d).to_string_lossy().into_owned() };
        let first = |d: &str| on(Server::new(&host), d);
        let run = async |op: Op, from: Location, to: Location| {
            let job = jobs::add(op, vec![Item { src: from.join("tree"), is_dir: true, size: 0, target_name: "tree".into() }], Some(to), false);
            while !job.state.borrow().finished() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let state = job.state.borrow().clone();
            state
        };
        let leads = |d: &Path, name: &str| std::fs::read_link(d.join("tree").join(name)).ok().map(|t| t.to_string_lossy().into_owned());
        let both = (Some("file".to_owned()), Some("/etc/hostname".to_owned()));
        // Up, and from one server to another: each as it is.
        assert_eq!(run(Op::Move, Location::Local(base.join("from")), first("up")).await, State::Done);
        assert!(!base.join("from/tree").exists());
        let up = there.join("up");
        assert_eq!((leads(&up, "in"), leads(&up, "out")), both);
        let second = Server { port: Some(port.parse().unwrap()), ..Server::new(&host) };
        assert_eq!(run(Op::Copy, first("up"), on(second, "second")).await, State::Done);
        let second = there.join("second");
        assert_eq!((leads(&second, "in"), leads(&second, "out")), both);
        // Down: a move that leaves something out keeps the source.
        let state = run(Op::Move, first("up"), Location::Local(base.join("back"))).await;
        assert!(matches!(&state, State::Failed(why) if why.contains("/etc/hostname")), "{state:?}");
        let back = base.join("back");
        assert_eq!((leads(&back, "in"), leads(&back, "out")), (both.0.clone(), None));
        assert_eq!((leads(&up, "in"), leads(&up, "out")), both);
        for d in [&base, &there] {
            std::fs::remove_dir_all(d).unwrap();
        }
    });
}

#[test]
fn archives_in_the_queue() {
    let (Ok(host), Ok(there)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST and SHELLSHIP_TEST_DIR");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, async {
        exec::install(TestLoop);
        let local = std::env::temp_dir().join(format!("shellship-queue-archives-{}", std::process::id()));
        let there = PathBuf::from(there).join("archives-queue");
        for (dir, server) in [(&local, None), (&there, Some(Server::new(&host)))] {
            let _ = std::fs::remove_dir_all(dir);
            std::fs::create_dir_all(dir.join("tree/deep")).unwrap();
            std::fs::write(dir.join("tree/deep/file"), vec![7; 1 << 20]).unwrap();
            std::fs::write(dir.join("one"), "text").unwrap();
            let at = |p: &str| {
                let p = dir.join(p);
                match &server {
                    None => Location::Local(p),
                    Some(s) => Location::Remote { server: s.clone(), path: p.to_string_lossy().trim_end_matches('/').into() },
                }
            };
            let item = |n: &str, is_dir| Item { src: at(n), is_dir, size: dir.join(n).metadata().map_or(0, |m| m.len()), target_name: n.into() };
            let end = async |job: std::rc::Rc<Job>| {
                while !job.state.borrow().finished() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                job
            };
            for ending in ["zip", "tar.gz"] {
                let name = format!("packed.{ending}");
                let job = end(jobs::compress(vec![item("tree", true), item("one", false)], at(&name))).await;
                assert_eq!((job.title(), &*job.state.borrow()), (name.clone(), &State::Done));
                assert!(jobs::status(&job).starts_with("Done in "), "{}", jobs::status(&job));
                // The name is taken now.
                let job = end(jobs::compress(vec![item("one", false)], at(&name))).await;
                assert!(matches!(*job.state.borrow(), State::Failed(_)));
                std::fs::write(dir.join(format!("bad.{ending}")), "no archive").unwrap();
                let job = end(jobs::extract(vec![item(&format!("bad.{ending}"), false), item(&name, false)], at(""))).await;
                assert!(matches!(&*job.state.borrow(), State::Failed(why) if why.contains("bad.")), "{:?}", job.state.borrow());
                assert_eq!(std::fs::read_to_string(dir.join("packed/one")).unwrap(), "text");
                assert_eq!(std::fs::read(dir.join("packed/tree/deep/file")).unwrap().len(), 1 << 20);
                std::fs::remove_dir_all(dir.join("packed")).unwrap();
            }
            std::fs::remove_dir_all(dir).unwrap();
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
        // Something is left out.
        std::fs::create_dir_all(base.join("some")).unwrap();
        copy("tree", "some", Rules { masks: Masks::parse("*.log"), ..Rules::default() }).await;
        assert!(read("some/tree/a") == "new" && !base.join("some/tree/x.log").exists());
        // A link stays a link.
        copy("link", "to", Rules::default()).await;
        assert_eq!(std::fs::read_link(base.join("to/link")).unwrap(), Path::new("tree"));
        // Each copy is checked.
        std::fs::create_dir_all(base.join("checked")).unwrap();
        copy("tree", "checked", Rules { verify: true, ..Rules::default() }).await;
        assert_eq!([read("checked/tree/a"), read("checked/tree/x.log")], ["new", "log"]);
        // A move into a folder that is there puts them together, and one to a new place is a rename.
        let inode = |p: &str| std::os::unix::fs::MetadataExt::ino(&base.join(p).metadata().unwrap());
        let node = inode("some/tree/a");
        for (from, to) in [("checked", "to"), ("some", "checked")] {
            let job = jobs::add(Op::Move, vec![Item { src: on(from).join("tree"), is_dir: true, size: 0, target_name: "tree".into() }], Some(on(to)), false);
            while !job.state.borrow().finished() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(*job.state.borrow(), State::Done);
            assert!(!base.join(from).join("tree").exists() || from == "checked");
        }
        assert_eq!([read("to/tree/a"), read("to/tree/c")], ["new", "stays"]);
        assert_eq!(inode("checked/tree/a"), node);
        // A duplicate, whatever the settings leave out.
        let item = Item { src: on("from").join("tree"), is_dir: true, size: 0, target_name: "tree".into() };
        assert!(matches!(shellship_model::fileops::duplicate(vec![item], &on("from"), ["tree".to_string()].into()), shellship_model::fileops::Start::Queued));
        let job = jobs::jobs().into_iter().max_by_key(|j| j.id).unwrap();
        while !job.state.borrow().finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!((&*job.state.borrow(), read("from/tree 2/x.log")), (&State::Done, "log".to_string()));
        std::fs::remove_dir_all(&base).unwrap();
    });
}

/// Quitting (or a crash) in the middle: the next start has the transfers
/// again, paused and in their order, and goes on with them.
#[test]
fn after_a_restart() {
    let (Ok(host), Ok(there)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST and SHELLSHIP_TEST_DIR");
        return;
    };
    if let Ok(phase) = std::env::var("SHELLSHIP_TEST_PHASE") {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&rt, one_run(&phase, &host, &PathBuf::from(there).join("restart")));
        return;
    }
    let base = std::env::temp_dir().join(format!("shellship-queue-restart-{}", std::process::id()));
    let to = PathBuf::from(there).join("restart");
    for end in ["quit", "crash"] {
        for d in [&base, &to] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d).unwrap();
        }
        let data: Vec<u8> = (0..150u32 << 18).flat_map(|n| n.wrapping_mul(0x9E37_79B1).to_le_bytes()).collect();
        std::fs::create_dir_all(base.join("from/tree")).unwrap();
        std::fs::write(base.join("from/large"), &data).unwrap();
        for f in 0..300 {
            std::fs::write(base.join(format!("from/tree/{f}")), &data[f * 100..f * 700]).unwrap();
        }
        std::fs::write(base.join("from/second; one"), "2").unwrap();
        for phase in [end, "next"] {
            let me = std::env::current_exe().unwrap();
            let run = std::process::Command::new(me).args(["after_a_restart", "--exact", "--nocapture"]).env("SHELLSHIP_TEST_PHASE", phase).env("XDG_STATE_HOME", base.join("state")).env("SHELLSHIP_TEST_FROM", base.join("from")).output().unwrap();
            println!("{end}, {phase}: {}{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
            assert_eq!(run.status.success(), phase != "crash");
        }
        assert_same(&base.join("from"), &to);
        let left: Vec<_> = std::fs::read_dir(base.join("state/shellship/queue")).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }
    std::fs::remove_dir_all(base).unwrap();
    std::fs::remove_dir_all(to).unwrap();
}

async fn one_run(phase: &str, host: &str, to: &Path) {
    exec::install(TestLoop);
    let to = Location::Remote { server: Server::new(host), path: to.to_string_lossy().into_owned() };
    let waits = Duration::from_millis(5);
    let names = || jobs::shown().iter().map(|j| j.title()).collect::<Vec<_>>();
    let found = jobs::restore();
    if phase != "next" {
        assert_eq!(found, 0);
        let from = PathBuf::from(std::env::var("SHELLSHIP_TEST_FROM").unwrap());
        shellship_model::settings::update(shellship_model::settings::Change::Transfers, |s| s.transfers_at_once = 1);
        let add = |name: &str, is_dir: bool| {
            let src = Location::Local(from.join(name));
            jobs::add(Op::Copy, vec![Item { src, is_dir, size: 150 << 20, target_name: name.into() }], Some(to.clone()), false)
        };
        let (large, tree, second) = (add("large", false), add("tree", true), add("second; one", false));
        jobs::act(&large, "limit:50000");
        jobs::act(&second, "up");
        assert_eq!(names(), ["large", "second; one", "tree"]);
        assert_eq!(jobs::menu(&tree).iter().take(3).map(|e| e.id.as_str()).collect::<Vec<_>>(), ["first", "up", "limit:"]);
        // At a crash: when there is a record of what is safe on the disk.
        let parts = PathBuf::from(std::env::var("XDG_STATE_HOME").unwrap()).join("shellship/parts");
        let recorded = || std::fs::read_dir(&parts).into_iter().flatten().flatten().any(|f| std::fs::read_to_string(f.path()).unwrap_or_default().matches("\ndone ").count() > 1);
        while large.bytes() < 80 << 20 || phase == "crash" && !recorded() {
            assert!(!large.state.borrow().finished(), "{:?}", large.state.borrow());
            tokio::time::sleep(waits).await;
        }
        assert!(jobs::quit_question().unwrap().0.contains("3 Transfers"));
        if phase == "crash" {
            std::process::abort();
        }
        let begun = std::time::Instant::now();
        jobs::quit();
        println!("quit in {:?}", begun.elapsed());
        assert!(begun.elapsed() < Duration::from_secs(2));
        shellship_model::conn::close_all();
        return;
    }
    assert_eq!((found, names()), (3, vec!["large".into(), "second; one".into(), "tree".into()]));
    assert!(jobs::jobs().iter().all(|j| *j.state.borrow() == State::Paused) && jobs::quit_question().is_none());
    assert_eq!(jobs::menu(&jobs::jobs()[0]).iter().find(|e| e.id == "limit:50000").unwrap().chosen, Some(true));
    let ended = std::rc::Rc::new(std::cell::RefCell::new(None));
    let e = ended.clone();
    shellship_model::afterwards::listen(move |now| *e.borrow_mut() = Some(now.clone()));
    let large = jobs::jobs()[0].clone();
    jobs::act(&large, "limit:");
    jobs::resume_all();
    while ended.borrow().is_none() {
        tokio::time::sleep(waits).await;
    }
    assert_eq!(ended.borrow().as_ref().unwrap().text, "3 transfers done");
    let again = large.bytes() >> 20;
    println!("{again} MiB of the large file in the second run");
    assert!(again <= 100, "it did not go on");
    let log = shellship_model::log::text(shellship_model::log::Kind::Transfers);
    assert!(log.lines().count() == 3 && log.contains("Copied ") && log.contains("second; one"), "{log}");
    // The file goes when nothing is left; it is written in the background.
    let queue = PathBuf::from(std::env::var("XDG_STATE_HOME").unwrap()).join("shellship/queue");
    while std::fs::read_dir(&queue).unwrap().next().is_some() {
        tokio::time::sleep(waits).await;
    }
    shellship_model::conn::close_all();
}

/// The point is reached without anything else being done.
async fn until(what: &str, point: impl Fn() -> bool) {
    let wait = async {
        while !point() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let end = tokio::time::timeout(Duration::from_secs(30), wait).await;
    assert!(end.is_ok(), "{what}: {:?}", shellship_model::keeping::state("Test"));
}

#[test]
fn folder_kept_in_sync() {
    use shellship_core::sync::{Action, By, Mode, Opts, Scope};
    use shellship_model::sync::{self, Plan};
    use shellship_model::{keeping, saved};
    use std::os::unix::fs::MetadataExt;

    let (Ok(host), Ok(there)) = (std::env::var("SHELLSHIP_TEST_HOST"), std::env::var("SHELLSHIP_TEST_DIR")) else {
        eprintln!("skipped: set SHELLSHIP_TEST_HOST and SHELLSHIP_TEST_DIR");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, async {
        exec::install(TestLoop);
        let base = std::env::temp_dir().join(format!("shellship-queue-sync-{}", std::process::id()));
        let there = PathBuf::from(there).join("kept");
        for d in [&base, &there] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d.join("sub")).unwrap();
        }
        let write = |p: PathBuf, text: &str| std::fs::write(p, text).unwrap();
        let read = |p: &str| std::fs::read_to_string(there.join(p)).ok();
        let inode = |p: &str| std::fs::metadata(there.join(p)).map(|m| m.ino()).ok();
        write(base.join("one"), "1");
        write(base.join("sub/two"), "2");
        write(base.join("sub/left.log"), "not copied");
        write(there.join("deleted"), "x");
        write(there.join("sub/stays.log"), "left out as well");
        let server = Server::new(&host);
        let plan = Plan {
            left: Location::Local(base.clone()),
            right: Location::Remote { server: server.clone(), path: there.to_string_lossy().into_owned() },
            scope: Scope { masks: Masks::parse("*.log"), hidden: true, subfolders: true, only: None },
            opts: Opts { mode: Mode::ToRight, delete: true, ..Default::default() },
        };
        saved::put("Test", "sync", plan.write());
        keeping::keep("Test", true);
        let in_sync = || keeping::state("Test").is_some_and(|(s, wrong)| !wrong && s.starts_with("Kept"));
        until("the first comparison", in_sync).await;
        assert_eq!((read("one"), read("sub/two"), read("deleted")), (Some("1".into()), Some("2".into()), None));
        assert_eq!((read("sub/left.log"), read("sub/stays.log")), (None, Some("left out as well".into())));

        // In one step: a file that is seen half written is copied twice, and the second copy is another file.
        let ready = base.with_extension("ready");
        write(ready.clone(), "new");
        std::fs::rename(&ready, base.join("new")).unwrap();
        until("a new file", || read("new").as_deref() == Some("new")).await;
        // The system can tell of it twice, and the second time is another copy. So nothing has happened for a while.
        let (still, seen) = (std::cell::Cell::new(0), std::cell::Cell::new(None));
        until("the new file is done", || {
            let now = inode("new");
            still.set(if in_sync() && now.is_some() && seen.replace(now) == now { still.get() + 1 } else { 0 });
            still.get() > 60
        }).await;
        let was = inode("new");
        std::fs::rename(base.join("new"), base.join("sub/moved")).unwrap();
        until("another name", || read("sub/moved").is_some()).await;
        assert_eq!((inode("sub/moved"), read("new")), (was, None), "it was copied again");
        std::fs::remove_file(base.join("one")).unwrap();
        until("a deleted file", || read("one").is_none()).await;
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        write(base.join("a/b/deep"), "deep");
        until("a new folder", || read("a/b/deep").as_deref() == Some("deep")).await;
        until("the new folder is done", in_sync).await;
        let was = inode("a/b/deep");
        std::fs::rename(base.join("a"), base.join("c")).unwrap();
        until("another name of a folder", || read("c/b/deep").is_some() && !there.join("a").exists()).await;
        assert_eq!(inode("c/b/deep"), was, "it was copied again");
        until("the folder is done", in_sync).await;

        // The connection ends, and the next change finds another one.
        close(&server).await;
        write(base.join("sub/left.log"), "still not copied");
        write(base.join("sub/two"), "changed");
        until("a change after the connection ended", || read("sub/two").as_deref() == Some("changed")).await;
        until("that change is done", in_sync).await;
        assert_eq!((read("sub/left.log"), read("sub/stays.log")), (None, Some("left out as well".into())));
        std::fs::remove_dir_all(base.join("c")).unwrap();
        until("a deleted folder", || !there.join("c").exists()).await;

        // An empty folder is more likely a missing disk than a wish to delete all.
        for f in ["sub/two", "sub/moved", "sub/left.log"] {
            keeping::keep("Test", false);
            std::fs::remove_file(base.join(f)).unwrap();
        }
        std::fs::remove_dir(base.join("sub")).unwrap();
        keeping::keep("Test", true);
        until("the refusal", || keeping::state("Test").is_some_and(|s| s.1)).await;
        assert_eq!(read("sub/two").as_deref(), Some("changed"));
        keeping::keep("Test", false);
        assert_eq!(keeping::state("Test"), None);

        // The same size and time: only the checksums tell.
        std::fs::create_dir(base.join("sub")).unwrap();
        write(base.join("sub/two"), "CHANGED");
        let time = std::fs::metadata(there.join("sub/two")).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(base.join("sub/two")).unwrap().set_modified(time).unwrap();
        for (by, differs) in [(By::Time, false), (By::Content, true)] {
            let plan = Plan { opts: Opts { by, ..plan.opts.clone() }, ..plan.clone() };
            let diffs = sync::look(&plan, &Default::default(), |_| ()).await.unwrap().compare(&plan.opts);
            assert_eq!(diffs.iter().any(|d| d.rel == "sub/two" && d.action == Action::CopyRight), differs, "{by:?}: {diffs:?}");
        }
        for d in [&base, &there] {
            std::fs::remove_dir_all(d).unwrap();
        }
    });
}
