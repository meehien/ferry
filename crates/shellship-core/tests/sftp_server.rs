//! Integration tests against a real OpenSSH server.
//!
//! Set SHELLSHIP_TEST_HOST to an ssh destination (alias or user@host, key auth,
//! no prompts) and SHELLSHIP_TEST_DIR to a writable scratch directory on it.
//! SHELLSHIP_TEST_PROTOCOL (auto, sftp, scp) chooses the protocol, and
//! SHELLSHIP_TEST_EXPECT (SFTP, SCP) is the one that must come out of it.
//! SHELLSHIP_TEST_ENGINE (auto, openssh, builtin) chooses the SSH engine.
//! Without them the tests are skipped. `scripts/test-integration.sh` runs
//! them against a throwaway sshd in the dev container.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use shellship_core::sftp::{Attrs, Session, StatusCode, StatusError};
use shellship_core::ssh::{Engine, Master, Protocol, Target};
use shellship_core::transfer::{self, Options, Pool, Progress, is_not_found};

struct Env {
    master: Master,
    dir: String,
    local: PathBuf,
}

fn env(name: &str) -> Option<Env> {
    let host = std::env::var("SHELLSHIP_TEST_HOST").ok()?;
    let base = std::env::var("SHELLSHIP_TEST_DIR").ok()?;
    let local = std::env::temp_dir().join(format!("shellship-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&local);
    std::fs::create_dir_all(&local).unwrap();
    let mut target = Target::new(host);
    target.protocol = Protocol::parse(&std::env::var("SHELLSHIP_TEST_PROTOCOL").unwrap_or_default());
    target.engine = Engine::parse(&std::env::var("SHELLSHIP_TEST_ENGINE").unwrap_or_default());
    Some(Env { master: Master::new(target).unwrap(), dir: format!("{base}/{name}"), local })
}

macro_rules! need_env {
    ($name:expr) => {
        match env($name) {
            Some(e) => e,
            None => {
                eprintln!("skipped: set SHELLSHIP_TEST_HOST and SHELLSHIP_TEST_DIR");
                return;
            }
        }
    };
}

fn pattern(len: usize, seed: u64) -> Vec<u8> {
    // xorshift: deterministic, not compressible, catches misplaced chunks
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

async fn fresh_dir(s: &Session, dir: &str) {
    let _ = rm_rf(s, dir).await;
    s.mkdir(dir).await.unwrap();
}

async fn rm_rf(s: &Session, dir: &str) -> anyhow::Result<()> {
    for e in s.read_dir(dir).await? {
        let p = format!("{dir}/{}", e.name);
        if e.attrs.is_dir() {
            Box::pin(rm_rf(s, &p)).await?;
        } else {
            s.remove(&p).await?;
        }
    }
    s.rmdir(dir).await
}

#[tokio::test(flavor = "multi_thread")]
async fn roundtrip_sizes_and_channels() {
    let e = need_env!("sizes");
    let pool = Pool::open(e.master.clone(), 4).await.unwrap();
    fresh_dir(pool.session(0), &e.dir).await;
    let chunk = pool.session(0).max_read() as usize;
    // Edge sizes around the chunk size, plus one large enough to split over 4 channels.
    let sizes = [0, 1, chunk - 1, chunk, chunk + 1, 3 * chunk + 17, 70 << 20];
    for (i, &size) in sizes.iter().enumerate() {
        for channels in [1, 4] {
            for requests in [1, 64] {
                let o = Options { channels, requests, ..Default::default() };
                let data = pattern(size, i as u64 + 1);
                let src = e.local.join(format!("src{i}"));
                std::fs::write(&src, &data).unwrap();
                let remote = format!("{}/f{i}", e.dir);
                let back = e.local.join(format!("back{i}-{channels}-{requests}"));
                let p = Arc::new(Progress::default());
                assert_eq!(transfer::put_file(&pool, &src, &remote, &o, &p).await.unwrap(), size as u64);
                assert_eq!(pool.session(0).stat(&remote).await.unwrap().size, Some(size as u64));
                assert_eq!(transfer::get_file(&pool, &remote, &back, &o, &p).await.unwrap(), size as u64);
                let got = std::fs::read(&back).unwrap();
                assert!(got == data, "size {size} channels {channels} requests {requests}: data differs");
                assert_eq!(p.bytes.load(std::sync::atomic::Ordering::Relaxed), 2 * size as u64);
            }
        }
    }
    // Overwriting a longer file with a shorter one must truncate it.
    let long = e.local.join("long");
    let short = e.local.join("short");
    std::fs::write(&long, pattern(100_000, 9)).unwrap();
    std::fs::write(&short, b"short").unwrap();
    let remote = format!("{}/trunc", e.dir);
    let o = Options::default();
    let p = Arc::new(Progress::default());
    transfer::put_file(&pool, &long, &remote, &o, &p).await.unwrap();
    transfer::put_file(&pool, &short, &remote, &o, &p).await.unwrap();
    assert_eq!(pool.session(0).stat(&remote).await.unwrap().size, Some(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn trees_with_awkward_names() {
    let e = need_env!("trees");
    let pool = Pool::open(e.master.clone(), 2).await.unwrap();
    fresh_dir(pool.session(0), &e.dir).await;
    let src = e.local.join("src");
    let names = ["plain.txt", "with space.txt", "quote'n\"double.txt", "ünïcødé ✓.md", "-leading-dash", "back\\slash"];
    for (i, n) in names.iter().enumerate() {
        let d = src.join(format!("dir {}", i % 3)).join("nested");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(n), pattern(i * 1000 + 3, i as u64)).unwrap();
    }
    std::fs::create_dir_all(src.join("empty dir/also empty")).unwrap();
    std::fs::write(src.join("zero"), b"").unwrap();

    for tar in [false, true] {
        let remote = format!("{}/up-{tar}", e.dir);
        let back = e.local.join(format!("back-{tar}"));
        let p = Arc::new(Progress::default());
        let o = Options { files: 4, ..Default::default() };
        if tar {
            shellship_core::tarstream::put_tree(&e.master, &src, &remote, p.clone()).await.unwrap();
            shellship_core::tarstream::get_tree(&e.master, &remote, &back, p.clone()).await.unwrap();
        } else {
            let up = transfer::put_tree(&pool, &src, &remote, &o, &p).await.unwrap();
            assert!(up.errors.is_empty(), "{:?}", up.errors);
            assert_eq!(up.files, names.len() as u64 + 1);
            let down = transfer::get_tree(&pool, &remote, &back, &o, &p).await.unwrap();
            assert!(down.errors.is_empty(), "{:?}", down.errors);
            assert_eq!(down.files, up.files);
        }
        assert_same_tree(&src, &back);
        assert!(back.join("empty dir/also empty").is_dir(), "empty dirs survive (tar={tar})");
    }
}

fn assert_same_tree(a: &Path, b: &Path) {
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for entry in std::fs::read_dir(a.join(&rel)).unwrap() {
            let entry = entry.unwrap();
            let r = rel.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                assert!(b.join(&r).is_dir(), "missing dir {}", r.display());
                stack.push(r);
            } else {
                let x = std::fs::read(a.join(&r)).unwrap();
                let y = std::fs::read(b.join(&r)).unwrap_or_else(|_| panic!("missing {}", r.display()));
                assert!(x == y, "content differs: {}", r.display());
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn operations_and_errors() {
    let e = need_env!("ops");
    let s = Session::open(&e.master).await.unwrap();
    fresh_dir(&s, &e.dir).await;
    assert!(s.realpath(&e.dir).await.unwrap().starts_with('/'));

    let missing = s.stat(&format!("{}/nope", e.dir)).await.unwrap_err();
    assert!(is_not_found(&missing), "{missing:#}");

    // rename replaces an existing target (posix-rename on OpenSSH)
    let p = Arc::new(Progress::default());
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    let a = e.local.join("a");
    let b = e.local.join("b");
    std::fs::write(&a, b"AAAA").unwrap();
    std::fs::write(&b, b"BB").unwrap();
    transfer::put_file(&pool, &a, &format!("{}/a", e.dir), &Options::default(), &p).await.unwrap();
    transfer::put_file(&pool, &b, &format!("{}/b", e.dir), &Options::default(), &p).await.unwrap();
    s.rename(&format!("{}/a", e.dir), &format!("{}/b", e.dir)).await.unwrap();
    assert_eq!(s.stat(&format!("{}/b", e.dir)).await.unwrap().size, Some(4));

    // modification time is preserved on upload
    let f = std::fs::File::options().write(true).open(&a).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000)).unwrap();
    drop(f);
    transfer::put_file(&pool, &a, &format!("{}/old", e.dir), &Options::default(), &p).await.unwrap();
    assert_eq!(s.stat(&format!("{}/old", e.dir)).await.unwrap().mtime, Some(1_000_000_000));

    let names: Vec<_> = s.read_dir(&e.dir).await.unwrap().into_iter().map(|e| e.name).collect();
    assert!(names.contains(&"b".to_string()) && !names.contains(&"a".to_string()));
    rm_rf(&s, &e.dir).await.unwrap();
}

fn code(e: &anyhow::Error) -> Option<StatusCode> {
    e.downcast_ref::<StatusError>().map(|s| s.code)
}

#[tokio::test(flavor = "multi_thread")]
async fn listings_links_and_modes() {
    let e = need_env!("listing");
    let s = Session::open(&e.master).await.unwrap();
    if let Ok(want) = std::env::var("SHELLSHIP_TEST_EXPECT") {
        assert_eq!(s.protocol(), want);
    }
    let _ = shellship_core::ops::remove_tree(&s, &e.dir, &Progress::default()).await;
    s.mkdir(&e.dir).await.unwrap();
    let at = |n: &str| format!("{}/{n}", e.dir);
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    let p = Arc::new(Progress::default());
    let src = e.local.join("f");
    std::fs::write(&src, b"12345").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut names = vec!["a  b", " lead", "trail ", "it's", "-rf", "$HOME `id` \"x\"", "ü ✓", "a -> b", "%s%n|x", "*", "back\\slash"];
    // `ls` cannot list a name with a line break; every other way can.
    if std::env::var("SHELLSHIP_TEST_HOST").as_deref() != Ok("itest-busybox") {
        names.push("new\nline");
    }
    for n in &names {
        transfer::put_file(&pool, &src, &at(n), &Options::default(), &p).await.unwrap();
    }
    // A new file is executable where the local one is; an old one keeps its mode.
    assert_eq!(s.stat(&at("a  b")).await.unwrap().permissions.unwrap() & 0o7777, 0o755);
    s.send_setstat(&at("a  b"), &Attrs { permissions: Some(0o640), ..Default::default() }).unwrap().wait().await.unwrap();
    transfer::put_file(&pool, &src, &at("a  b"), &Options::default(), &p).await.unwrap();
    assert_eq!(s.stat(&at("a  b")).await.unwrap().permissions.unwrap() & 0o7777, 0o640);

    s.mkdir(&at("dir")).await.unwrap();
    let mut cmd = Vec::new();
    for (to, name) in [("dir", "to dir"), ("a  b", "to -> file"), ("gone", "broken")] {
        cmd.extend(e.master.command_on("ln -s", &[at(to), at(name)]));
        cmd.push(b'\n');
    }
    e.master.exec(&cmd).await.unwrap();

    let list = s.read_dir(&e.dir).await.unwrap();
    let mut got: Vec<&str> = list.iter().map(|x| x.name.as_str()).collect();
    let mut want = names.clone();
    want.extend(["dir", "to dir", "to -> file", "broken"]);
    got.sort();
    want.sort();
    assert_eq!(got, want);
    let f = list.iter().find(|x| x.name == "it's").unwrap();
    assert!(f.attrs.is_file() && f.attrs.size == Some(5) && f.attrs.uid.is_some(), "{f:?}");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let d = list.iter().find(|x| x.name == "dir").unwrap();
    assert!(d.attrs.is_dir() && (now - d.attrs.mtime.unwrap() as i64).abs() < 120, "{d:?}");
    if let Ok(user) = std::env::var("SHELLSHIP_TEST_USER") {
        assert_eq!(d.long_name.split_whitespace().nth(2), Some(user.as_str()), "{}", d.long_name);
    }
    assert!(list.iter().find(|x| x.name == "broken").unwrap().attrs.is_symlink());

    let to = s.stat_many(&[at("to dir"), at("broken"), at("to -> file"), at("-rf")]).await.unwrap();
    assert!(to[0].as_ref().unwrap().is_dir());
    assert!(to[1].is_none());
    assert_eq!(to[2].as_ref().unwrap().size, Some(5));
    assert!(to[3].is_some());
    assert_eq!(s.readlink(&at("to dir")).await.unwrap(), at("dir"));
    assert_eq!(s.realpath(&at("to dir")).await.unwrap(), s.realpath(&at("dir")).await.unwrap());

    // Errors say what is wrong, whatever the protocol.
    assert_eq!(code(&s.read_dir(&at("nope")).await.unwrap_err()), Some(StatusCode::NoSuchFile));
    assert_eq!(code(&s.remove(&at("nope")).await.unwrap_err()), Some(StatusCode::NoSuchFile));
    let gone = transfer::get_file(&pool, &at("nope"), &e.local.join("x"), &Options::default(), &p).await.unwrap_err();
    assert_eq!(code(&gone), Some(StatusCode::NoSuchFile), "{gone:#}");
    assert!(s.rename(&at("nope"), &at("other")).await.is_err());
    assert!(s.mkdir(&at("dir")).await.is_err());
    assert!(s.rmdir(&e.dir).await.is_err());
    s.send_setstat(&at("dir"), &Attrs { permissions: Some(0), ..Default::default() }).unwrap().wait().await.unwrap();
    assert_eq!(code(&s.read_dir(&at("dir")).await.unwrap_err()), Some(StatusCode::PermissionDenied));
    let denied = transfer::put_file(&pool, &src, &at("dir/x"), &Options::default(), &p).await.unwrap_err();
    assert_eq!(code(&denied), Some(StatusCode::PermissionDenied), "{denied:#}");
    s.send_setstat(&at("dir"), &Attrs { permissions: Some(0o755), ..Default::default() }).unwrap().wait().await.unwrap();
    assert!(transfer::put_file(&pool, &src, &at("dir"), &Options::default(), &p).await.is_err(), "a folder is not a file");
    // Renaming onto a folder must not move into it.
    assert!(s.rename(&at("it's"), &at("dir")).await.is_err());
    assert!(!s.is_closed());

    shellship_core::ops::remove_tree(&s, &e.dir, &Progress::default()).await.unwrap();
    assert!(is_not_found(&s.lstat(&e.dir).await.unwrap_err()));
}

/// A large file goes over several connections; its attributes are as with one.
#[tokio::test(flavor = "multi_thread")]
async fn several_connections() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let e = need_env!("connections");
    let pool = Pool::open(e.master.clone(), 2).await.unwrap();
    let s = pool.session(0).clone();
    fresh_dir(&s, &e.dir).await;
    let data = pattern((150 << 20) + 12345, 77);
    let (src, back) = (e.local.join("src"), e.local.join("back"));
    std::fs::write(&src, &data).unwrap();
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o600)).unwrap();
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    std::fs::File::options().write(true).open(&src).unwrap().set_modified(when).unwrap();
    let remote = format!("{}/it's big", e.dir);
    for (upload, connections) in [(true, 4), (false, 4), (true, 1), (false, 3)] {
        // Held until every connection is there, so that all of them get a part.
        let p = Arc::new(Progress::default());
        p.pause();
        let pool = Pool::open(e.master.clone(), 2).await.unwrap();
        let job = tokio::spawn({
            let (pool, src, back, remote, p) = (pool.clone(), src.clone(), back.clone(), remote.clone(), p.clone());
            let o = Options { connections, ..Default::default() };
            async move {
                if upload { transfer::put_file(&pool, &src, &remote, &o, &p).await } else { transfer::get_file(&pool, &remote, &back, &o, &p).await }
            }
        });
        while pool.helpers() < connections - 1 {
            assert!(!job.is_finished(), "{:?}", job.await);
            tokio::task::yield_now().await;
        }
        p.resume();
        assert_eq!(job.await.unwrap().unwrap(), data.len() as u64);
        assert_eq!(p.bytes.load(std::sync::atomic::Ordering::Relaxed), data.len() as u64);
        if upload {
            let a = s.stat(&remote).await.unwrap();
            assert_eq!((a.size, a.mtime, a.permissions.map(|m| m & 0o777)), (Some(data.len() as u64), Some(1_600_000_000), Some(0o600)));
        } else {
            assert!(std::fs::read(&back).unwrap() == data, "{connections} connections: data differs");
            assert_eq!(std::fs::metadata(&back).unwrap().mtime(), 1_600_000_000);
        }
    }
    shellship_core::ops::remove_tree(&s, &e.dir, &Progress::default()).await.unwrap();
}

/// Pause, resume and stop act in the middle of a file.
#[tokio::test(flavor = "multi_thread")]
async fn pause_and_stop() {
    use std::sync::atomic::Ordering;
    let e = need_env!("pause");
    let s = Session::open(&e.master).await.unwrap();
    fresh_dir(&s, &e.dir).await;
    let pool = Pool::open(e.master.clone(), 2).await.unwrap();
    let src = e.local.join("big");
    let data = pattern(24 << 20, 5);
    std::fs::write(&src, &data).unwrap();
    let remote = format!("{}/big", e.dir);
    let p = Arc::new(Progress::default());
    p.pause();
    let job = tokio::spawn({
        let (pool, src, remote, p) = (pool.clone(), src.clone(), remote.clone(), p.clone());
        async move { transfer::put_file(&pool, &src, &remote, &Options::default(), &p).await }
    });
    // Browsing goes on while a transfer is paused.
    for _ in 0..3 {
        s.read_dir(&e.dir).await.unwrap();
    }
    assert_eq!(p.bytes.load(Ordering::Relaxed), 0);
    p.resume();
    assert_eq!(job.await.unwrap().unwrap(), data.len() as u64);
    let p = Arc::new(Progress::default());
    p.set_limit(1 << 20);
    let job = tokio::spawn({
        let (pool, to, p) = (pool.clone(), e.local.join("back"), p.clone());
        async move { transfer::get_file(&pool, &remote, &to, &Options::default(), &p).await }
    });
    while p.bytes.load(Ordering::Relaxed) == 0 && !job.is_finished() {
        tokio::task::yield_now().await;
    }
    p.cancel();
    assert!(transfer::is_cancelled(&job.await.unwrap().unwrap_err()));
    shellship_core::ops::remove_tree(&s, &e.dir, &Progress::default()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn login_failure_is_reported() {
    if std::env::var("SHELLSHIP_TEST_HOST").is_err() {
        return;
    }
    let mut t = Target::new("nobody-shellship-test@127.0.0.1");
    t.options = vec!["BatchMode=yes".into(), "ConnectTimeout=5".into(), "ControlMaster=no".into(), "StrictHostKeyChecking=no".into(), "UserKnownHostsFile=/dev/null".into()];
    t.engine = Engine::parse(&std::env::var("SHELLSHIP_TEST_ENGINE").unwrap_or_default());
    t.port = std::env::var("SHELLSHIP_TEST_PORT").ok().and_then(|p| p.parse().ok());
    let err = Session::open(&Master::new(t).unwrap()).await.err().expect("login must fail");
    let msg = format!("{err:#}");
    assert!(msg.contains("ssh:") && (msg.contains("Permission denied") || msg.contains("refused")), "{msg}");
}
