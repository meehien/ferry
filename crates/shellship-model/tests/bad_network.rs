//! The queue, the panes and edited files over a network that is slow, far away
//! or breaks. `scripts/network/bad-network.py` is that network: each test starts
//! one with its own faults in front of a server on this computer, whose files
//! are compared directly. `KINDS=badnetwork scripts/test-integration.sh` runs it
//! with both SSH engines, over SFTP and SCP.
//!
//! SHELLSHIP_TEST_RELAY is the program, SHELLSHIP_TEST_RELAY_PORT the first of
//! four free ports, SHELLSHIP_TEST_PORT the server's and SHELLSHIP_TEST_DIR a
//! folder on it. The ssh configuration has these hosts:
//!   itest-bad     at the first of the four
//!   itest-quick   at the second one, where a silent network is noticed in seconds
//!   itest-direct  at the server's port

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use shellship_core::ssh::{Engine, Protocol, Target};
use shellship_model::browser::Browser;
use shellship_model::edit::{self, Changed, EditUi};
use shellship_model::exec::{self, Executor, LocalFuture};
use shellship_model::jobs::{self, Item, Job, Op, State};
use shellship_model::vfs::{self, Location, Server};
use shellship_model::{conn, rt};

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

struct Network {
    relay: Child,
    control: u16,
    server: Server,
    here: PathBuf,
    there: PathBuf,
}

impl Network {
    /// An order to the relay, and its answer.
    async fn tell(&self, what: &str) -> String {
        let (port, what) = (self.control, format!("{what}\n"));
        rt::blocking(move || {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(what.as_bytes()).unwrap();
            let mut answer = String::new();
            BufReader::new(s).read_line(&mut answer).unwrap();
            assert!(!answer.contains("command"), "{answer}");
            answer.trim().to_string()
        })
        .await
    }

    /// up, down, connections, resets
    async fn stats(&self) -> [u64; 4] {
        let all: Vec<u64> = self.tell("stats").await.split(' ').map(|w| w.split_once('=').unwrap().1.parse().unwrap()).collect();
        all.try_into().unwrap()
    }

    fn on_server(&self, name: &str) -> Location {
        Location::Remote { server: self.server.clone(), path: self.there.join(name).to_string_lossy().into_owned() }
    }

    fn local(&self, name: &str) -> Location {
        Location::Local(self.here.join(name))
    }

    /// Files of the server without the network between.
    fn direct(&self, name: &str) -> Location {
        Location::Remote { server: Server::new("itest-direct"), path: self.there.join(name).to_string_lossy().into_owned() }
    }

    fn job(&self, op: Op, from: Location, to: Option<Location>) -> Rc<Job> {
        let path = match &from {
            Location::Local(p) => p.clone(),
            Location::Remote { path, .. } => path.into(),
        };
        let m = path.symlink_metadata().unwrap();
        let item = Item { target_name: from.name(), src: from, is_dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() } };
        jobs::add(op, vec![item], to, false)
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        let _ = self.relay.kill();
        let _ = self.relay.wait();
        for d in [&self.here, &self.there] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

/// Run `f` with a network that has these faults. `quick`: a silent one is noticed in seconds.
fn with(name: &str, quick: bool, faults: &str, f: impl AsyncFnOnce(&Network)) {
    let var = |n: &str| std::env::var(format!("SHELLSHIP_TEST_{n}")).ok();
    let (Some(relay), Some(first), Some(port), Some(there)) = (var("RELAY"), var("RELAY_PORT"), var("PORT"), var("DIR")) else {
        eprintln!("skipped: see the first lines of this file");
        return;
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, async {
        exec::install(TestLoop);
        conn::targets(|s| {
            let mut t = Target::new(s.host.clone());
            t.engine = Engine::parse(&std::env::var("SHELLSHIP_TEST_ENGINE").unwrap_or_default());
            t.protocol = Protocol::parse(&std::env::var("SHELLSHIP_TEST_PROTOCOL").unwrap_or_default());
            t
        });
        let listen = first.parse::<u16>().unwrap() + u16::from(quick);
        let control = listen + 2;
        let (link, events) = faults.split_once("--events ").unwrap_or((faults, ""));
        let mut relay = Command::new("python3")
            .args([relay, "--listen".into(), listen.to_string(), "--to".into(), format!("127.0.0.1:{port}"), "--control".into(), control.to_string()])
            .args(link.split_whitespace())
            .args(["--events", events])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(relay.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n");
        let here = std::env::temp_dir().join(format!("shellship-bad-network-{}-{name}", std::process::id()));
        let there = PathBuf::from(there).join(format!("bad-network-{name}"));
        for d in [&here, &there] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d).unwrap();
        }
        let n = Network { relay, control, server: Server::new(if quick { "itest-quick" } else { "itest-bad" }), here, there };
        let begun = Instant::now();
        f(&n).await;
        println!("{name}: {:.1} s; {:?}", begun.elapsed().as_secs_f32(), n.stats().await);
        // The next network must not meet the connections of this one.
        n.tell("reset").await;
        for s in [n.server.clone(), Server::new("itest-direct")] {
            conn::disconnect(&s);
        }
    });
}

/// Not compressible, and different in each place.
fn data(len: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    std::iter::repeat_with(|| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x.to_le_bytes()
    })
    .flatten()
    .take(len)
    .collect()
}

async fn until(what: &str, limit: u64, mut f: impl FnMut() -> bool) {
    let begun = Instant::now();
    while !f() {
        assert!(begun.elapsed() < Duration::from_secs(limit), "{what} takes longer than {limit} s");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn end(job: &Job, limit: u64) -> State {
    until(job.title().as_str(), limit, || job.state.borrow().finished()).await;
    let state = job.state.borrow().clone();
    state
}

/// The files are the same, and there are no others.
fn assert_same(a: &Path, b: &Path) {
    let out = Command::new("diff").arg("-r").args([a, b]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
}

const MB: usize = 1 << 20;

/// `n` files of up to 60 KB in ten folders.
fn tree(at: &Path, n: usize) -> u64 {
    let d = data(MB);
    let mut total = 0;
    for f in 0..n {
        let folder = at.join(format!("{}", f % 10));
        std::fs::create_dir_all(&folder).unwrap();
        let part = &d[f * 7..f * 7 + 1000 + (f * 7919) % 60_000];
        std::fs::write(folder.join(format!("{f}")), part).unwrap();
        total += part.len() as u64;
    }
    total
}

/// Copy `name` to the server and back, and compare. Returns the seconds of both.
async fn there_and_back(n: &Network, name: &str, limit: u64) -> [f32; 2] {
    let mut out = [0.0; 2];
    for d in ["up", "down"] {
        std::fs::create_dir_all(n.here.join(d)).unwrap();
        std::fs::create_dir_all(n.there.join(d)).unwrap();
    }
    for (i, (from, to, a, b)) in [
        (n.local(name), n.on_server("up"), n.here.join(name), n.there.join("up")),
        (n.on_server("up").join(name), n.local("down"), n.there.join("up").join(name), n.here.join("down")),
    ]
    .into_iter()
    .enumerate()
    {
        let begun = Instant::now();
        let job = n.job(Op::Copy, from, Some(to));
        assert_eq!(end(&job, limit).await, State::Done);
        out[i] = begun.elapsed().as_secs_f32();
        assert_eq!(std::fs::read_dir(&b).unwrap().count(), 1, "something else is there");
        assert_same(&a, &b.join(name));
        println!("  {}: {:.1} s, tries {}, {:?}", ["up", "down"][i], out[i], job.attempts.get(), n.stats().await);
    }
    out
}

#[test]
fn slow_link() {
    with("slow", false, "--delay 20 --up 500K --down 500K", async |n| {
        std::fs::write(n.here.join("file"), data(8 * MB)).unwrap();
        // The other things that the user does do not wait behind the file.
        conn::get(&n.server).await.map(|_| ()).unwrap();
        for (from, to) in [(n.local("file"), n.on_server("")), (n.on_server("file"), n.local("back"))] {
            std::fs::create_dir_all(n.here.join("back")).unwrap();
            let job = n.job(Op::Copy, from, Some(to));
            until("the start", 20, || job.bytes() > MB as u64).await;
            let begun = Instant::now();
            assert_eq!(vfs::list(&n.on_server("")).await.unwrap().len(), 1 + usize::from(n.there.join("file").exists() && std::fs::read_dir(&n.there).unwrap().count() > 1));
            let took = begun.elapsed().as_secs_f32();
            println!("  a listing during the copy: {took:.1} s");
            assert_eq!((end(&job, 40).await, job.attempts.get()), (State::Done, 1));
            assert!(took < 5.0, "{took}");
        }
        assert_same(&n.here.join("file"), &n.there.join("file"));
        assert_same(&n.here.join("file"), &n.here.join("back/file"));
    });
}

/// A link that is far away is used as well as one that is near.
#[test]
fn speeds() {
    with("speeds", false, "", async |n| {
        for (delay, rate, size) in [(150, 0, 100), (150, 10, 100), (50, 10, 64), (150, 1, 10), (10, 1, 10)] {
            n.tell(&format!("link {delay} {rate}M {rate}M")).await;
            std::fs::write(n.here.join("file"), data(size * MB)).unwrap();
            let t = there_and_back(n, "file", 120).await.map(|t| size as f32 / t);
            println!("  SPEED {} ms there and back, {rate} MB/s: up {:.1}, down {:.1} MB/s", 2 * delay, t[0], t[1]);
            for d in ["down", "up"] {
                std::fs::remove_dir_all(n.here.join(d)).unwrap();
                std::fs::remove_dir_all(n.there.join(d)).unwrap();
            }
            if rate > 0 {
                assert!(t.iter().all(|t| *t > 0.5 * rate as f32), "{t:?}");
            }
        }
        // Small files wait for no answer before the next.
        n.tell("link 150 10M 10M").await;
        let total = tree(&n.here.join("tree"), 500);
        let t = there_and_back(n, "tree", 120).await;
        println!("  SPEED 500 files, {} MB, 300 ms, 10 MB/s: up {:.1} s, down {:.1} s", total >> 20, t[0], t[1]);
    });
}

/// It goes on by itself, over the same connection.
#[test]
fn stalls() {
    with("stalls", false, "--up 20M --down 20M --events stall:8@10M", async |n| {
        std::fs::write(n.here.join("file"), data(30 * MB)).unwrap();
        there_and_back(n, "file", 40).await;
        assert!(jobs::jobs().iter().all(|j| j.attempts.get() == 1));
    });
}

#[test]
fn cuts_in_a_large_file() {
    with("cuts", false, "--delay 10 --up 20M --down 20M --events reset@every:12M", async |n| {
        let size = 80 * MB;
        std::fs::write(n.here.join("file"), data(size)).unwrap();
        there_and_back(n, "file", 120).await;
        let [up, down, _, cuts] = n.stats().await;
        assert!(cuts >= 10, "{cuts}");
        // What the server had was not sent again.
        assert!(up + down < 3 * size as u64, "{up} {down}");
    });
}

#[test]
fn cuts_in_a_tree() {
    with("tree", false, "--delay 10 --up 20M --down 20M --events reset@every:4M", async |n| {
        let total = tree(&n.here.join("tree"), 600);
        there_and_back(n, "tree", 120).await;
        let [up, down, _, cuts] = n.stats().await;
        assert!(cuts >= 5, "{cuts}");
        assert!(up + down < 4 * total, "{up} {down} for {total}");
    });
}

/// Nobody says that the connection has ended.
#[test]
fn silent_cuts() {
    with("silent", true, "--up 20M --down 20M --events silent@10M silent@45M", async |n| {
        std::fs::write(n.here.join("file"), data(30 * MB)).unwrap();
        there_and_back(n, "file", 60).await;
        assert_eq!(n.stats().await[3], 2);
    });
}

/// One of the connections of a large file ends, the others go on.
#[test]
fn one_of_several_connections() {
    with("one", false, "--up 30M --down 30M", async |n| {
        std::fs::write(n.here.join("file"), data(100 * MB)).unwrap();
        for (from, to) in [(n.local("file"), n.on_server("")), (n.on_server("file"), n.local("back"))] {
            std::fs::create_dir_all(n.here.join("back")).unwrap();
            let before = n.stats().await[2];
            let job = n.job(Op::Copy, from, Some(to));
            until("the start", 30, || job.bytes() > 40 * MB as u64).await;
            let several = n.stats().await[2] > before.max(1);
            if several {
                n.tell("reset last").await;
            }
            assert_eq!(end(&job, 60).await, State::Done);
            println!("  tries {}, several: {several}", job.attempts.get());
            if job.attempts.get() > 1 {
                assert!(conn::peek(&n.server).unwrap().session.protocol().contains("SCP"), "all of it began again");
            }
        }
        assert_same(&n.here.join("file"), &n.there.join("file"));
        assert_same(&n.here.join("file"), &n.here.join("back/file"));
    });
}

/// The connection breaks at each point of the login, and the server is away for a while.
#[test]
fn cuts_while_connecting() {
    with("login", false, "--delay 5 --events reset@200 refuse:3@2500", async |n| {
        std::fs::write(n.here.join("file"), data(MB)).unwrap();
        there_and_back(n, "file", 40).await;
        assert_eq!(n.stats().await[3], 2);
    });
}

/// A server that takes the connection and then says nothing.
#[test]
fn login_without_an_answer() {
    with("no-answer", false, "", async |n| {
        n.tell("dead").await;
        let begun = Instant::now();
        let e = vfs::list(&n.on_server("")).await.unwrap_err();
        println!("  after {:.1} s: {e}", begun.elapsed().as_secs_f32());
        assert!(begun.elapsed() < Duration::from_secs(45));
        n.tell("alive").await;
        vfs::list(&n.on_server("")).await.unwrap();
    });
}

/// The connection ends after the server did it, and before its answer.
#[test]
fn lost_answers() {
    with("answers", false, "--delay 150", async |n| {
        for d in ["from", "to", "gone"] {
            std::fs::create_dir(n.there.join(d)).unwrap();
        }
        tree(&n.there.join("from/tree"), 50);
        tree(&n.there.join("gone/tree"), 300);
        std::fs::copy(n.there.join("from/tree/0/0"), n.there.join("copy")).unwrap();
        std::fs::write(n.here.join("file"), data(5 * MB)).unwrap();
        let begun = Instant::now();
        vfs::list(&n.on_server("")).await.unwrap();
        println!("  connected in {:.1} s", begun.elapsed().as_secs_f32());
        let cases = [
            (Op::Move, n.on_server("from/tree"), Some(n.on_server("to")), n.there.join("to/tree"), true),
            (Op::Delete, n.on_server("to/tree/0/0"), None, n.there.join("to/tree/0/0"), false),
            (Op::Delete, n.on_server("gone/tree"), None, n.there.join("gone/tree/5"), false),
            (Op::Copy, n.local("file"), Some(n.on_server("")), n.there.join("file"), true),
            (Op::Move, n.local("file"), Some(n.on_server("to")), n.there.join("to/file"), true),
            (Op::Move, n.on_server("to/file"), Some(n.local("")), n.there.join("to/file"), false),
        ];
        for (op, from, to, sign, appears) in cases {
            let what = format!("{op:?} {}", from.name());
            let begun = Instant::now();
            let (job, uploaded) = (n.job(op, from, to), n.stats().await[0]);
            until(&what, 30, || sign.exists() == appears).await;
            n.tell("reset").await;
            assert_eq!(end(&job, 30).await, State::Done, "{what}");
            println!("  {what}: {:.1} s, tries {}, {} bytes up", begun.elapsed().as_secs_f32(), job.attempts.get(), n.stats().await[0] - uploaded);
            assert_eq!(sign.exists(), appears);
        }
        assert!(!n.there.join("from/tree").exists() && !n.there.join("gone/tree").exists());
        assert_eq!(std::fs::read(n.here.join("file")).unwrap(), data(5 * MB));
        assert_same(&n.here.join("file"), &n.there.join("file"));
        assert_eq!(std::fs::read_dir(n.there.join("to")).unwrap().count(), 1);
    });
}

/// Stop does not wait for the network.
#[test]
fn stop_on_a_dead_network() {
    with("stop", false, "--up 20M --down 20M", async |n| {
        std::fs::write(n.here.join("file"), data(100 * MB)).unwrap();
        for d in ["tree", "tree2"] {
            tree(&n.there.join(d), 100);
        }
        for what in ["a copy", "a deletion", "a connection attempt"] {
            let job = match what {
                "a copy" => {
                    let job = n.job(Op::Copy, n.local("file"), Some(n.on_server("")));
                    until("the start", 20, || job.bytes() > 10 * MB as u64).await;
                    n.tell("dead").await;
                    job
                }
                // The first one has a connection that nobody knows to be dead.
                "a deletion" => n.job(Op::Delete, n.on_server("tree"), None),
                _ => {
                    conn::disconnect(&n.server);
                    n.job(Op::Delete, n.on_server("tree2"), None)
                }
            };
            tokio::time::sleep(Duration::from_millis(300)).await;
            let begun = Instant::now();
            jobs::stop(&job);
            let state = end(&job, 120).await;
            println!("  {what}: {:.1} s", begun.elapsed().as_secs_f32());
            assert_eq!(state, State::Stopped, "{what}");
            assert!(begun.elapsed() < Duration::from_secs(3), "{what}");
        }
        // Nothing of it is in the way of what comes next.
        n.tell("alive").await;
        conn::disconnect(&n.server);
        assert_eq!(end(&n.job(Op::Delete, n.on_server("tree2"), None), 20).await, State::Done);
    });
}

/// A pane whose server is out of reach can be left, and works again when it is back.
#[test]
fn listings() {
    with("listings", false, "", async |n| {
        for f in ["a", "b"] {
            std::fs::write(n.there.join(f), f).unwrap();
        }
        let pane = Browser::new(n.on_server(""));
        let shows = |k: usize| pane.entries().len() == k;
        pane.reload();
        until("the first listing", 10, || shows(2)).await;
        // The connection was cut while nobody used it.
        n.tell("reset").await;
        std::fs::write(n.there.join("c"), "c").unwrap();
        pane.reload();
        until("after a cut", 10, || shows(3)).await;

        n.tell("dead").await;
        pane.reload();
        tokio::time::sleep(Duration::from_millis(200)).await;
        // Other servers and other folders do not wait for it.
        let begun = Instant::now();
        assert_eq!(vfs::list(&n.direct("")).await.unwrap().len(), 3);
        pane.navigate(n.local(""));
        until("a local folder", 2, || shows(0)).await;
        pane.navigate(n.on_server(""));
        println!("  others during it: {:.1} s", begun.elapsed().as_secs_f32());
        std::fs::write(n.there.join("d"), "d").unwrap();
        // The network is there again, and the old connection stays silent.
        n.tell("alive").await;
        tokio::time::sleep(Duration::from_secs(11)).await;
        let begun = Instant::now();
        pane.reload_now();
        until("Reload after the network is back", 10, || shows(4)).await;
        println!("  Reload: {:.1} s", begun.elapsed().as_secs_f32());
    });
}

#[derive(Default)]
struct Editor {
    said: RefCell<Vec<String>>,
    asked: Cell<u32>,
    changed: RefCell<Option<Box<dyn Fn(&OsStr)>>>,
}

impl EditUi for Editor {
    fn toast(&self, text: &str) {
        println!("  {text}");
        self.said.borrow_mut().push(text.into());
    }
    fn refresh(&self, _: &Location) {}
    fn ask_changed(&self, _: String, _: String) -> shellship_model::secrets::LocalFuture<Changed> {
        self.asked.set(self.asked.get() + 1);
        Box::pin(async { Changed::Later })
    }
    fn watch_dir(&self, _: &Path, changed: Box<dyn Fn(&OsStr)>) -> Option<Box<dyn std::any::Any>> {
        *self.changed.borrow_mut() = Some(changed);
        Some(Box::new(()))
    }
    fn open_default(&self, _: &Path) {}
}

/// A save arrives over a connection that breaks, also when only the answer is
/// lost, and nobody is asked about a change that was ShellShip's own.
#[test]
fn edited_files() {
    with("edit", true, "--delay 150", async |n| {
        std::fs::write(n.there.join("note.txt"), "first").unwrap();
        let editor = Rc::new(Editor::default());
        let ui: Rc<dyn EditUi> = editor.clone();
        edit::open(&ui, vec![n.on_server("note.txt")], edit::With::DefaultApp);
        until("the download", 20, || editor.changed.borrow().is_some()).await;
        let copy = edit::working_copy(&n.server, &n.there.join("note.txt").to_string_lossy());
        let saved = |k: usize| editor.said.borrow().iter().filter(|t| t.starts_with("Saved")).count() == k;
        let on_server = || std::fs::read_to_string(n.there.join("note.txt")).unwrap_or_default();
        for (k, (text, fault)) in [("second one", "before"), ("the third", "after"), ("and a fourth one", "away")].into_iter().enumerate() {
            match fault {
                "before" => drop(n.tell("reset").await),
                "away" => drop(n.tell("dead").await),
                _ => {}
            }
            std::fs::write(&copy, text).unwrap();
            editor.changed.borrow().as_ref().unwrap()(OsStr::new("note.txt"));
            match fault {
                "after" => {
                    until("the upload", 20, || on_server() == text).await;
                    n.tell("reset").await;
                }
                "away" => {
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    n.tell("alive").await;
                }
                _ => {}
            }
            until("the save", 40, || saved(k + 1)).await;
            assert_eq!(on_server(), text);
        }
        assert_eq!((editor.asked.get(), std::fs::read_dir(&n.there).unwrap().count()), (0, 1));
        assert!(!editor.said.borrow().iter().any(|t| t.starts_with("Not uploaded")));
    });
}
