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
use shellship_core::attributes::{self, Change, Modes, Target};
use shellship_core::rules::{Masks, Replace, Rules};
use shellship_core::ssh::{Engine, Master, Protocol};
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
    let mut target = shellship_core::ssh::Target::new(host);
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
            shellship_core::tarstream::get_tree(&e.master, &remote, &back, false, p.clone()).await.unwrap();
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

#[tokio::test(flavor = "multi_thread")]
async fn links_in_folders() {
    let e = need_env!("links");
    let pool = Pool::open(e.master.clone(), 2).await.unwrap();
    let s = pool.session(0);
    fresh_dir(s, &e.dir).await;
    let (src, p, o) = (e.local.join("src"), Arc::new(Progress::default()), Options::default());
    std::fs::create_dir_all(src.join("sub/deep")).unwrap();
    std::fs::create_dir_all(src.join("only links")).unwrap();
    std::fs::write(src.join("a b.txt"), "text").unwrap();
    std::fs::write(src.join("sub/deep/file"), "deep").unwrap();
    let link = |target: &str, path: &str| std::os::unix::fs::symlink(target, src.join(path)).unwrap();
    let inside = [("a b.txt", "to file"), ("sub", "to folder"), ("../../a b.txt", "sub/deep/up"), ("..", "sub/top"), ("nowhere", "broken"), ("-dash", "only links/-l")];
    let outside = [("/etc/passwd", "absolute"), ("../src", "out"), ("deep/../../a b.txt", "sub/round")];
    for (target, path) in inside.into_iter().chain(outside) {
        link(target, path);
    }
    let leads = async |path: String| s.readlink(&path).await.unwrap();
    // A server for SFTP only runs no tar.
    let commands = shellship_core::ops::remote_size(&e.master, std::slice::from_ref(&e.dir)).await.is_some();
    let all = Options { any_link: true, ..o.clone() };
    for way in ["files", "tar"].into_iter().take(1 + commands as usize) {
        let up = format!("{}/up-{way}", e.dir);
        let with_tar = way == "tar";
        // Twice: into a new folder, and over what is there.
        for _ in 0..2 {
            if with_tar {
                shellship_core::tarstream::put_tree(&e.master, &src, &up, p.clone()).await.unwrap();
            } else {
                let st = transfer::put_tree(&pool, &src, &up, &o, &p).await.unwrap();
                assert!(st.errors.is_empty() && st.links == 9 && st.files == 2, "{st:?}");
            }
            for (target, path) in inside.into_iter().chain(outside) {
                assert_eq!(leads(format!("{up}/{path}")).await, target, "{path}");
            }
        }
        for any in [false, true] {
            let back = e.local.join(format!("back-{way}-{any}"));
            std::fs::create_dir_all(&back).unwrap();
            // It becomes the link.
            std::fs::write(back.join("to file"), "old").unwrap();
            for _ in 0..2 {
                let errors = if with_tar {
                    shellship_core::tarstream::get_tree(&e.master, &up, &back, any, p.clone()).await.unwrap()
                } else {
                    let st = transfer::get_tree(&pool, &up, &back, if any { &all } else { &o }, &p).await.unwrap();
                    assert_eq!((st.links, st.files), (if any { 9 } else { 6 }, 2));
                    st.errors
                };
                assert_eq!(errors.len(), if any { 0 } else { 3 }, "{errors:?}");
                for (target, path) in inside {
                    assert_eq!(std::fs::read_link(back.join(path)).unwrap(), Path::new(target));
                }
                for (target, path) in outside {
                    assert_eq!(std::fs::read_link(back.join(path)).ok(), any.then(|| target.into()), "{path}");
                    assert!(any || errors.iter().any(|e| e.contains(path) && e.contains("outside")), "{errors:?}");
                }
                assert_eq!(std::fs::read_to_string(back.join("a b.txt")).unwrap(), "text");
            }
        }
    }
    // Without empty folders, one with links only is still not empty.
    let up = format!("{}/up-some", e.dir);
    let some = Options { rules: Arc::new(Rules { empty_folders: false, masks: Masks::parse("*.txt; round; out"), ..Rules::default() }), ..o.clone() };
    let st = transfer::put_tree(&pool, &src, &up, &some, &p).await.unwrap();
    assert!(st.errors.is_empty() && st.links == 7, "{st:?}");
    assert_eq!(leads(format!("{up}/only links/-l")).await, "-dash");
    // A folder is never replaced by a link.
    s.remove(&format!("{up}/broken")).await.unwrap();
    s.mkdir(&format!("{up}/broken")).await.unwrap();
    let st = transfer::put_tree(&pool, &src, &up, &some, &p).await.unwrap();
    assert!(st.errors.len() == 1 && st.errors[0].contains("a folder is there"), "{st:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sizes_of_folders() {
    let e = need_env!("folder-sizes");
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    let s = pool.session(0);
    let at = |n: &str| format!("{}/{n}", e.dir);
    // What an earlier run has left.
    let open = Attrs { permissions: Some(0o755), ..Default::default() };
    if let Ok(p) = s.send_setstat(&at("big *'/closed"), &open) {
        let _ = p.wait().await;
    }
    fresh_dir(s, &e.dir).await;
    let src = e.local.join("src");
    for (f, n) in [("big *'/closed/x", 100_000), ("big *'/open/y", 300_000), ("-small/z", 10)] {
        std::fs::create_dir_all(src.join(f).parent().unwrap()).unwrap();
        std::fs::write(src.join(f), pattern(n, 1)).unwrap();
    }
    let p = Arc::new(Progress::default());
    transfer::put_tree(&pool, &src, &e.dir, &Options::default(), &p).await.unwrap();
    shellship_core::sftp::expect_ok(s.send_setstat(&at("big *'/closed"), &Attrs { permissions: Some(0), ..Default::default() }).unwrap().wait().await.unwrap()).unwrap();
    let folders = ["big *'", "gone", "-small"].map(at);
    let mut found = Vec::new();
    let r = shellship_core::ops::folder_sizes(&e.master, &folders, &p, |i, n| found.push((i, n))).await;
    let total = shellship_core::ops::remote_size(&e.master, &[at("big *'")]).await;
    shellship_core::sftp::expect_ok(s.send_setstat(&at("big *'/closed"), &open).unwrap().wait().await.unwrap()).unwrap();
    if r.is_err() {
        assert!(found.is_empty() && total.is_none(), "a server without commands");
        return;
    }
    assert!(found.len() == 2 && found[0].0 == 0 && found[1].0 == 2, "{found:?}");
    // The folders themselves and the blocks count too.
    assert!((300_000..380_000).contains(&found[0].1) && (10..70_000).contains(&found[1].1), "{found:?}");
    assert_eq!(total, Some(found[0].1), "counted once, although a part cannot be read");
}

#[tokio::test(flavor = "multi_thread")]
async fn free_space() {
    let e = need_env!("space");
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    let s = pool.session(0);
    fresh_dir(s, &e.dir).await;
    // Every server of these tests can tell it, with an extension of SFTP or with df.
    assert!(s.free_space(&e.dir).await.unwrap().is_some_and(|n| n > 1 << 20));
    assert!(!matches!(s.free_space(&format!("{}/it's not there", e.dir)).await, Ok(Some(_))));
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

/// A file is replaced in one step, and keeps what belongs to it. Where that is
/// not possible, it is written in place.
#[tokio::test(flavor = "multi_thread")]
async fn files_are_replaced_in_one_step() {
    let e = need_env!("replace");
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    let s = pool.session(0).clone();
    // After a run that failed.
    let _ = e.master.exec(e.master.command_on("chmod 755", &[format!("{}/closed", e.dir)])).await;
    fresh_dir(&s, &e.dir).await;
    let at = |n: &str| format!("{}/{n}", e.dir);
    let sh = |script: &str| {
        let (m, script) = (e.master.clone(), format!("cd {}\n{script}", shellship_core::ssh::shell_quote(&e.dir)));
        async move { String::from_utf8(m.exec(&script).await.unwrap()).unwrap().trim().to_string() }
    };
    let src = e.local.join("new");
    let data = pattern(1 << 20, 3);
    std::fs::write(&src, &data).unwrap();
    let (o, p) = (Options::default(), Arc::new(Progress::default()));
    let in_place = Options { temporary: false, ..o.clone() };
    let inode = "ls -di file | awk '{ print $1 }'";
    sh("echo old >file; chmod 640 file; ln file second; ln -s file link; echo old >alone; chmod 604 alone; mkdir closed; echo old >closed/file; chmod 555 closed").await;

    // A new file, and no part of its name is left.
    let before = sh("ls -di alone | awk '{ print $1 }'").await;
    transfer::put_file(&pool, &src, &at("alone"), &o, &p).await.unwrap();
    assert_ne!(sh("ls -di alone | awk '{ print $1 }'").await, before, "replaced, not overwritten");
    assert_eq!(s.stat(&at("alone")).await.unwrap().permissions.unwrap() & 0o7777, 0o604);
    let before = sh("ls -di alone | awk '{ print $1 }'").await;
    transfer::put_file(&pool, &src, &at("alone"), &in_place, &p).await.unwrap();
    assert_eq!(sh("ls -di alone | awk '{ print $1 }'").await, before, "the option for this");

    // Several names, a link, and a folder without new files.
    let before = sh(inode).await;
    transfer::put_file(&pool, &src, &at("file"), &o, &p).await.unwrap();
    assert_eq!(sh(inode).await, before);
    assert_eq!(s.stat(&at("second")).await.unwrap().size, Some(data.len() as u64));
    std::fs::write(&src, &data[..1000]).unwrap();
    transfer::put_file(&pool, &src, &at("link"), &o, &p).await.unwrap();
    assert!(s.lstat(&at("link")).await.unwrap().is_symlink());
    assert_eq!(s.stat(&at("second")).await.unwrap().size, Some(1000));
    transfer::put_file(&pool, &src, &at("closed/file"), &o, &p).await.unwrap();
    assert_eq!(s.stat(&at("closed/file")).await.unwrap().size, Some(1000));
    // The same within a tree.
    let tree = e.local.join("tree");
    std::fs::create_dir_all(&tree).unwrap();
    for n in ["file", "alone", "fresh"] {
        std::fs::write(tree.join(n), &data[..2000]).unwrap();
    }
    let up = transfer::put_tree(&pool, &tree, &e.dir, &o, &p).await.unwrap();
    assert!(up.errors.is_empty() && up.files == 3, "{:?}", up.errors);
    assert_eq!(sh(inode).await, before);
    assert_eq!(s.stat(&at("second")).await.unwrap().size, Some(2000));
    assert_eq!(s.stat(&at("alone")).await.unwrap().permissions.unwrap() & 0o7777, 0o604);
    assert_eq!(sh("ls -A . closed | grep -c shellship-part || :").await, "0");
    sh("chmod 755 closed").await;

    // Stopped: the old file is still there, and nothing else.
    std::fs::write(&src, pattern(24 << 20, 8)).unwrap();
    for upload in [true, false] {
        let p = Arc::new(Progress::default());
        p.set_limit(1 << 20);
        let target = e.local.join("target");
        std::fs::write(&target, "old").unwrap();
        if !upload {
            transfer::put_file(&pool, &src, &at("large"), &o, &Arc::new(Progress::default())).await.unwrap();
        }
        let job = tokio::spawn({
            let (pool, src, target, o, p, remote) = (pool.clone(), src.clone(), target.clone(), o.clone(), p.clone(), if upload { at("alone") } else { at("large") });
            async move { if upload { transfer::put_file(&pool, &src, &remote, &o, &p).await } else { transfer::get_file(&pool, &remote, &target, &o, &p).await } }
        });
        while p.bytes.load(std::sync::atomic::Ordering::Relaxed) == 0 && !job.is_finished() {
            tokio::task::yield_now().await;
        }
        if upload {
            let open = sh("find . -name '*.shellship-part' ! -perm 604 ! -perm 600").await;
            assert!(open.is_empty(), "open for more users than the old file: {open}");
        }
        p.cancel();
        assert!(transfer::is_cancelled(&job.await.unwrap().unwrap_err()));
        assert_eq!(s.stat(&at("alone")).await.unwrap().size, Some(2000));
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert!(!std::fs::read_dir(&e.local).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().ends_with("shellship-part")));
        if e.master.exec("true").await.is_ok() && s.protocol() == "SFTP" {
            assert_eq!(sh("ls -A | grep -c shellship-part || :").await, "0");
        }
    }
    shellship_core::ops::remove_tree(&s, &e.dir, &Progress::default()).await.unwrap();
}

/// Has a transfer with a file in `local` written down what it has done?
fn part_is_recorded(local: &Path) -> bool {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| Path::new(&std::env::var_os("HOME").unwrap()).join(".local/state"));
    std::fs::read_dir(state.join("shellship/parts")).into_iter().flatten().flatten().any(|f| {
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        text.lines().next().is_some_and(|key| key.contains(&*local.to_string_lossy())) && text.lines().any(|l| l.starts_with("done 0-"))
    })
}

/// After the end of the connection a transfer goes on with what is there,
/// unless the source has changed.
#[tokio::test(flavor = "multi_thread")]
async fn broken_transfers_go_on() {
    use std::sync::atomic::Ordering::Relaxed;
    let e = need_env!("resume");
    let first = Pool::open(e.master.clone(), 2).await.unwrap();
    fresh_dir(first.session(0), &e.dir).await;
    let size = (240 << 20) + 4321;
    let data = pattern(size, 21);
    let src = e.local.join("src");
    std::fs::write(&src, &data).unwrap();
    let large = format!("{}/large", e.dir);
    transfer::put_file(&first, &src, &large, &Options::default(), &Arc::new(Progress::default())).await.unwrap();
    let o = Options { connections: 3, ..Default::default() };
    let run = |upload: bool, pool: Pool, p: Arc<Progress>| {
        let (src, back, o, from, to) = (src.clone(), e.local.join("back"), o.clone(), large.clone(), format!("{}/copy", e.dir));
        tokio::spawn(async move { if upload { transfer::put_file(&pool, &src, &to, &o, &p).await } else { transfer::get_file(&pool, &from, &back, &o, &p).await } })
    };
    for upload in [true, false] {
        for changed in [false, true] {
            // Its own connection, which then ends.
            let env = env("resume-x").unwrap();
            let pool = Pool::open(env.master.clone(), 2).await.unwrap();
            let p = Arc::new(Progress::default());
            p.set_limit(80 << 20);
            let job = run(upload, pool.clone(), p.clone());
            // Only what is on the disk for certain is used again.
            while !part_is_recorded(&e.local) {
                assert!(!job.is_finished(), "{:?}", job.await);
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            env.master.close().await.unwrap();
            let error = job.await.unwrap().unwrap_err();
            assert!(!transfer::is_cancelled(&error));
            if changed {
                let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
                if upload {
                    std::fs::File::options().write(true).open(&src).unwrap().set_modified(when).unwrap();
                } else {
                    e.master.exec(e.master.command_on("touch -t 201801010101", &[&large])).await.unwrap();
                }
            }
            let pool = Pool::open(env.master.clone(), 2).await.unwrap();
            let p = Arc::new(Progress::default());
            assert_eq!(run(upload, pool.clone(), p.clone()).await.unwrap().unwrap(), size as u64, "after: {error:#}");
            let (moved, skipped) = (p.bytes.load(Relaxed), p.skipped.load(Relaxed));
            println!("upload {upload}, changed {changed}: {} MiB moved, {} MiB there ({error:#})", moved >> 20, skipped >> 20);
            assert_eq!(skipped > 0, !changed);
            assert!(moved + skipped >= size as u64 && moved + skipped < (size + (64 << 20)) as u64);
            assert!(!part_is_recorded(&e.local));
            if upload {
                transfer::get_file(&pool, &format!("{}/copy", e.dir), &e.local.join("back"), &o, &Arc::new(Progress::default())).await.unwrap();
            }
            assert!(std::fs::read(e.local.join("back")).unwrap() == data, "data differs");
            let left = pool.session(0).read_dir(&e.dir).await.unwrap().into_iter().map(|e| e.name).filter(|n| n.contains("shellship-part")).collect::<Vec<_>>();
            assert!(left.is_empty(), "{left:?}");
        }
    }
    shellship_core::ops::remove_tree(&Session::open(&e.master).await.unwrap(), &e.dir, &Progress::default()).await.unwrap();
}

/// Pause, resume and stop act in the middle of a file.
/// Runs commands on servers that have none too: they are on this computer.
async fn prepare(e: &Env, script: &str) {
    if e.master.exec(script).await.is_err() {
        assert!(std::process::Command::new("sh").args(["-c", script]).status().unwrap().success(), "{script}");
    }
}

/// Set the time of a file or folder here: so many days after 1970.
fn on_day(p: &Path, day: u64) {
    std::fs::File::open(p).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(day * 86_400)).unwrap();
}

fn day_of(p: &Path) -> u64 {
    p.metadata().unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 86_400
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_with_rules() {
    let e = need_env!("rules");
    let pool = Pool::open(e.master.clone(), 2).await.unwrap();
    let s = pool.session(0);
    fresh_dir(s, &e.dir).await;
    let src = e.local.join("src");
    for d in ["sub", "none/deep", ".git", "only-logs"] {
        std::fs::create_dir_all(src.join(d)).unwrap();
    }
    for (f, text) in [("a.txt", "new a"), ("sub/b.txt", "new b"), ("sub/.env", "x"), ("sub/x.log", "x"), (".git/config", "x"), ("only-logs/y.log", "x"), ("a:b?.txt", "colon")] {
        std::fs::write(src.join(f), text).unwrap();
        on_day(&src.join(f), 9000);
    }
    on_day(&src.join("sub"), 8000);
    let some = Rules {
        masks: Masks::parse("*.log; .git/"),
        hidden: false,
        empty_folders: false,
        file_mode: Some(0o640),
        folder_mode: Some(0o750),
        folder_times: true,
        ..Rules::default()
    };
    let with = |r: &Rules| Options { rules: Arc::new(r.clone()), ..Options::default() };
    let p = Arc::new(Progress::default());
    let up = format!("{}/up", e.dir);
    let st = transfer::put_tree(&pool, &src, &up, &with(&some), &p).await.unwrap();
    assert!(st.errors.is_empty() && st.files == 3, "{} files, {:?}", st.files, st.errors);
    let names = |l: Vec<shellship_core::sftp::DirEntry>| {
        let mut n: Vec<String> = l.into_iter().map(|e| e.name).collect();
        n.sort();
        n
    };
    assert_eq!(names(s.read_dir(&up).await.unwrap()), ["a.txt", "a:b?.txt", "sub"]);
    assert_eq!(names(s.read_dir(&format!("{up}/sub")).await.unwrap()), ["b.txt"]);
    let mode = |a: Attrs| a.permissions.unwrap() & 0o7777;
    assert_eq!(mode(s.stat(&format!("{up}/a.txt")).await.unwrap()), 0o640);
    let sub = s.stat(&format!("{up}/sub")).await.unwrap();
    assert_eq!((mode(sub.clone()), sub.mtime.unwrap() / 86_400), (0o750, 8000));

    // A newer file there stays, and an older one is replaced. The mode of a folder that was there too.
    let newer = Options { rules: Arc::new(Rules { replace: Replace::Older, folder_mode: Some(0o700), ..Rules::default() }), ..Options::default() };
    let other = e.local.join("other");
    std::fs::write(&other, "changed there").unwrap();
    on_day(&other, 9500);
    transfer::put_file(&pool, &other, &format!("{up}/a.txt"), &Options::default(), &p).await.unwrap();
    on_day(&other, 7000);
    transfer::put_file(&pool, &other, &format!("{up}/sub/b.txt"), &Options::default(), &p).await.unwrap();
    let st = transfer::put_tree(&pool, &src, &up, &newer, &p).await.unwrap();
    assert!(st.errors.is_empty() && st.kept == 2, "{} kept, {:?}", st.kept, st.errors);
    transfer::put_file(&pool, &src.join("a.txt"), &format!("{up}/a.txt"), &newer, &p).await.unwrap();
    assert_eq!(mode(s.stat(&format!("{up}/sub")).await.unwrap()), 0o750);
    assert_eq!(mode(s.stat(&format!("{up}/none")).await.unwrap()), 0o700);

    // Down again, with names for Windows.
    let back = e.local.join("back");
    let safe = Rules { safe_names: true, file_mode: None, folder_mode: None, ..some.clone() };
    let st = transfer::get_tree(&pool, &up, &back, &with(&safe), &p).await.unwrap();
    assert!(st.errors.is_empty() && st.files == 3, "{} files, {:?}", st.files, st.errors);
    let mut there: Vec<_> = std::fs::read_dir(&back).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    there.sort();
    assert_eq!(there, ["a%3Ab%3F.txt", "a.txt", "sub"]);
    assert_eq!(std::fs::read(back.join("a.txt")).unwrap(), b"changed there");
    assert_eq!(std::fs::read(back.join("sub/b.txt")).unwrap(), b"new b");
    assert_eq!(day_of(&back.join("sub")), s.stat(&format!("{up}/sub")).await.unwrap().mtime.unwrap() as u64 / 86_400);

    // Only different files: one changed here, and all others are the same.
    std::fs::write(back.join("sub/b.txt"), "longer than before").unwrap();
    on_day(&back.join("sub/b.txt"), 9900);
    let st = transfer::get_tree(&pool, &up, &back, &with(&Rules { replace: Replace::Different, ..safe }), &p).await.unwrap();
    assert!(st.errors.is_empty() && (st.files, st.kept) == (1, 2), "{} files, {} kept, {:?}", st.files, st.kept, st.errors);
    assert_eq!(std::fs::read(back.join("sub/b.txt")).unwrap(), b"new b");
    transfer::get_file(&pool, &format!("{up}/sub/b.txt"), &other, &newer, &p).await.unwrap();
    assert_eq!(std::fs::read(&other).unwrap(), b"new b", "the one here is older");
}

#[tokio::test(flavor = "multi_thread")]
async fn permissions_and_owners() {
    let e = need_env!("permissions");
    let s = Session::open(&e.master).await.unwrap();
    let d = &e.dir;
    let script = format!(
        "chmod -R u+rwx {d} 2>/dev/null; rm -rf {d}; umask 022; mkdir -p {d}/other {d}/tree/closed/deep {d}/tree/-dash && cd {d} && \
         for f in \"tree/it's a file\" tree/run tree/closed/deep/file tree/-dash/-R other/file alone; do echo x > \"$f\"; done && \
         i=0 && while [ $i -lt 600 ]; do : > tree/closed/$i; i=$((i+1)); done && \
         ln -s ../other tree/link && ln -s nowhere tree/broken && ln -s tree top && chmod 700 tree/run && chmod 600 other/file && chmod 0 tree/closed"
    );
    prepare(&e, &script).await;
    let names = attributes::remote_names(&e.master, &s).await;
    let item = |name: &str, is_dir: bool| Target { path: format!("{d}/{name}"), is_dir, is_link: name == "top" };
    let modes = |text: &str| Modes::parse(text).unwrap();
    let change = async |targets: &[Target<String>], c: &Change| {
        let p = Arc::new(Progress::default());
        let errors = attributes::change_remote(&e.master, &s, targets, c, &names, &p).await.unwrap();
        (errors, p.files.load(std::sync::atomic::Ordering::Relaxed))
    };
    let mode = async |name: &str| s.stat(&format!("{d}/{name}")).await.unwrap().permissions.unwrap() & 0o7777;

    // A folder that lets nobody in is opened first.
    let c = Change { modes: modes("750"), enclosed: Some(modes("u=rwX,go=rX")), ..Change::default() };
    let (errors, n) = change(&[item("tree", true)], &c).await;
    assert_eq!(errors, [""; 0]);
    assert!((608..=610).contains(&n), "{n} items");
    for (name, m) in [("tree", 0o750), ("tree/it's a file", 0o644), ("tree/run", 0o755), ("tree/closed", 0o755), ("tree/closed/599", 0o644),
        ("tree/closed/deep/file", 0o644), ("tree/-dash", 0o755), ("tree/-dash/-R", 0o644), ("other", 0o755), ("other/file", 0o600)]
    {
        assert_eq!(format!("{:o}", mode(name).await), format!("{m:o}"), "{name}");
    }
    // Several at once, the link for the folder it leads to only.
    let c = Change { modes: modes("g+w,o="), enclosed: Some(modes("a=")), ..Change::default() };
    assert_eq!(change(&[item("alone", false), item("top", true)], &c).await, (vec![], 2));
    assert_eq!((mode("alone").await, mode("tree").await, mode("tree/run").await), (0o660, 0o770, 0o755));
    // Sticky and set-group-ID; three digits leave them.
    let special = Change { modes: modes("g+s,+t"), ..Change::default() };
    change(&[item("other", true)], &special).await;
    let plain = Change { modes: modes("700"), ..Change::default() };
    change(&[item("other", true)], &plain).await;
    assert_eq!(mode("other").await, 0o3700);

    // A group for everything, links too, but not for what they lead to.
    let gid = s.stat(&format!("{d}/other")).await.unwrap().gid;
    let c = Change { group: "shellshiptest".into(), enclosed: Some(Default::default()), ..Change::default() };
    assert_eq!(change(&[item("tree", true)], &c).await.0, [""; 0]);
    let new = names.groups.get("shellshiptest").copied();
    assert!(new.is_some() && new != gid);
    for name in ["tree", "tree/run", "tree/closed/deep", "tree/closed/deep/file", "tree/link", "tree/broken"] {
        assert_eq!(s.lstat(&format!("{d}/{name}")).await.unwrap().gid, new, "{name}");
    }
    assert_eq!(s.stat(&format!("{d}/other")).await.unwrap().gid, gid);

    // What is not allowed is told for each item, and the others go on.
    let c = Change { user: "root".into(), modes: modes("u+rwx"), enclosed: Some(modes("o-r")), ..Change::default() };
    let (errors, _) = change(&[item("tree/closed", true), item("missing", false)], &c).await;
    assert!(errors.len() > 600, "{errors:?}");
    assert!(errors.iter().any(|l| l.contains(&format!("{d}/tree/closed/deep/file"))), "{errors:?}");
    assert!(errors.iter().any(|l| l.contains(&format!("{d}/missing"))), "{errors:?}");

    // Folders are closed after what is in them.
    let c = Change { modes: modes("u+rwx"), enclosed: Some(modes("0")), ..Change::default() };
    assert_eq!(change(&[item("tree", true)], &c).await.0, [""; 0]);
    assert_eq!((mode("tree/closed").await, mode("tree/run").await), (0, 0));
    let stopped = Arc::new(Progress::default());
    stopped.cancel();
    assert!(transfer::is_cancelled(&attributes::change_remote(&e.master, &s, &[item("tree", true)], &c, &names, &stopped).await.unwrap_err()));
    prepare(&e, &format!("chmod -R u+rwx {d}; rm -rf {d}")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_of_the_user() {
    use shellship_core::{shell::run_command, ssh::shell_quote};
    let e = need_env!("command it's");
    let p = Progress::default();
    if e.master.exec("true").await.is_err() {
        assert!(run_command(&e.master, "", "true", &p, &mut |_| ()).await.is_err());
        return;
    }
    let d = shell_quote(&e.dir);
    e.master.exec(&format!("rm -rf {d}; mkdir -p {d}")).await.unwrap();
    let ran = async |dir: &str, text: &str| {
        let mut lines = Vec::new();
        let code = run_command(&e.master, dir, text, &p, &mut |l| lines.push(l.to_string())).await.unwrap();
        (code, lines)
    };
    // In the folder, with everything in order and the status of the last program.
    let (code, lines) = ran(&e.dir, "pwd; echo; echo wrong >&2; echo 'é last'; printf end; (exit 7)").await;
    assert_eq!((code, lines), (7, vec![e.dir.clone(), String::new(), "wrong".into(), "é last".into(), "end".into()]));
    // Names are names, also over the length of one argument.
    let names = ["$(touch bad)", "`touch bad`", "'; touch bad; '", "-n", "* ?", "a\\", "\"", "!x"];
    let all = names.map(shell_quote).join(" ");
    let (code, lines) = ran(&e.dir, &format!("for f in {all}; do printf '%s\n' \"$f\"; done; ls")).await;
    assert_eq!((code, lines), (0, names.map(String::from).to_vec()));
    let many = format!("printf '%s' {} | wc -c", vec![shell_quote(&"n".repeat(99)); 3000].join(" "));
    assert_eq!(ran("", &many).await.1.iter().map(|l| l.trim()).collect::<Vec<_>>(), ["297000"]);
    // It reads nothing from the script, and a mistake ends only itself.
    assert_eq!(ran(&e.dir, "cat; echo read").await, (0, vec!["read".into()]));
    assert_ne!(ran(&e.dir, "echo 'open").await.0, 0);
    assert_ne!(ran(&format!("{}/missing", e.dir), "touch ../bad").await.0, 0);
    assert_eq!(ran(&e.dir, "ls").await, (0, vec![]));

    // Stop also ends what the command started.
    let mut pid = String::new();
    let r = run_command(&e.master, "", "sleep 300 & echo $!; wait", &p, &mut |l| {
        pid = l.into();
        p.cancel();
    })
    .await;
    assert!(transfer::is_cancelled(&r.unwrap_err()));
    let mut asked = 0;
    while e.master.exec(&format!("kill -0 {pid}")).await.is_ok() {
        asked += 1;
        assert!(asked < 200, "{pid} still runs");
    }
    e.master.exec(&format!("rm -rf {d}")).await.unwrap();
}

/// Nothing goes on reading on the server after a download, whole or stopped.
/// (Dropbear does not close the pipe of a program that nobody reads any more.)
#[tokio::test(flavor = "multi_thread")]
async fn downloads_end_on_the_server() {
    let e = need_env!(&format!("ending-{}", std::process::id()));
    if e.master.exec("true").await.is_err() {
        return;
    }
    let s = Session::open(&e.master).await.unwrap();
    fresh_dir(&s, &e.dir).await;
    let pool = Pool::open(e.master.clone(), 4).await.unwrap();
    let (src, remote) = (e.local.join("big"), format!("{}/big", e.dir));
    std::fs::write(&src, pattern(80 << 20, 3)).unwrap();
    let p = Arc::new(Progress::default());
    transfer::put_file(&pool, &src, &remote, &Options::default(), &p).await.unwrap();
    let ended = async |what: &str| {
        let script = format!("for f in /proc/[0-9]*/cmdline; do tr '\\0' ' ' <$f; echo; done 2>/dev/null | grep '[e]nding-{}' | grep -v sftp-server; :", std::process::id());
        let mut asked = 0;
        loop {
            let left = e.master.exec(&script).await.unwrap();
            if left.is_empty() {
                break;
            }
            asked += 1;
            assert!(asked < 100, "after {what}: {}", String::from_utf8_lossy(&left));
        }
    };
    // With a limit there is always more on the way than has been read.
    for limit in [0, 40 << 20] {
        let p = Arc::new(Progress::default());
        p.set_limit(limit);
        let o = Options { connections: 3, ..Default::default() };
        transfer::get_file(&pool, &remote, &e.local.join("whole"), &o, &p).await.unwrap();
        ended("a whole file").await;
    }
    for tree in [false, true] {
        let p = Arc::new(Progress::default());
        p.set_limit(8 << 20);
        let job = tokio::spawn({
            let (pool, master, p, remote, dir, to) = (pool.clone(), e.master.clone(), p.clone(), remote.clone(), e.dir.clone(), e.local.join(format!("stopped{tree}")));
            async move {
                if tree { shellship_core::tarstream::get_tree(&master, &dir, &to, false, p).await.map(|_| ()) } else { transfer::get_file(&pool, &remote, &to, &Options::default(), &p).await.map(|_| ()) }
            }
        });
        while p.bytes.load(std::sync::atomic::Ordering::Relaxed) == 0 && !job.is_finished() {
            tokio::task::yield_now().await;
        }
        p.cancel();
        assert!(transfer::is_cancelled(&job.await.unwrap().unwrap_err()));
        ended(if tree { "a stopped tar stream" } else { "a stopped file" }).await;
    }
    // Stopped at any moment of the start.
    for n in 0..20 {
        let p = Arc::new(Progress::default());
        let to = e.local.join("early");
        let wait = std::time::Duration::from_micros(n * 700);
        let _ = tokio::time::timeout(wait, transfer::get_file(&pool, &remote, &to, &Options::default(), &p)).await;
        let _ = tokio::time::timeout(wait, shellship_core::tarstream::get_tree(&e.master, &e.dir, &e.local.join("early-tree"), false, p.clone())).await;
        p.cancel();
    }
    ended("a stop at the start").await;
    rm_rf(&s, &e.dir).await.unwrap();
}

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
    let mut t = shellship_core::ssh::Target::new("nobody-shellship-test@127.0.0.1");
    t.options = vec!["BatchMode=yes".into(), "ConnectTimeout=5".into(), "ControlMaster=no".into(), "StrictHostKeyChecking=no".into(), "UserKnownHostsFile=/dev/null".into()];
    t.engine = Engine::parse(&std::env::var("SHELLSHIP_TEST_ENGINE").unwrap_or_default());
    t.port = std::env::var("SHELLSHIP_TEST_PORT").ok().and_then(|p| p.parse().ok());
    let err = Session::open(&Master::new(t).unwrap()).await.err().expect("login must fail");
    let msg = format!("{err:#}");
    assert!(msg.contains("ssh:") && (msg.contains("Permission denied") || msg.contains("refused")), "{msg}");
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_on_the_server() {
    use shellship_core::onserver;
    let e = need_env!("onserver");
    let pool = Pool::open(e.master.clone(), 4).await.unwrap();
    let s = pool.session(0);
    fresh_dir(s, &e.dir).await;
    let src = e.local.join("src");
    std::fs::create_dir_all(src.join("sub/deep")).unwrap();
    std::fs::create_dir_all(src.join("empty")).unwrap();
    for (f, text) in [("a b.txt", "a"), ("-dash", "dash"), ("it's $HOME", "quote"), ("new\nline", "line"), ("sub/.hidden", "hidden"), ("sub/deep/x.log", "log"), ("zero", ""), ("run", "program")] {
        std::fs::write(src.join(f), text).unwrap();
        on_day(&src.join(f), 9000);
    }
    let large = pattern((130 << 20) + 17, 5);
    std::fs::write(src.join("large"), &large).unwrap();
    let p = Arc::new(Progress::default());
    let o = Options::default();
    let from = format!("{}/from", e.dir);
    let st = transfer::put_tree(&pool, &src, &from, &o, &p).await.unwrap();
    assert!(st.errors.is_empty(), "{:?}", st.errors);
    let mode = async |path: &str, m: u32| {
        let a = Attrs { permissions: Some(m), ..Default::default() };
        shellship_core::sftp::expect_ok(s.send_setstat(path, &a).unwrap().wait().await.unwrap()).unwrap();
    };
    s.symlink("a b.txt", &format!("{from}/link")).await.unwrap();
    s.symlink("sub", &format!("{from}/to-folder")).await.unwrap();
    s.symlink("nowhere", &format!("{from}/broken")).await.unwrap();
    mode(&format!("{from}/run"), 0o750).await;
    mode(&format!("{from}/sub/deep"), 0o500).await;
    let names = async |dir: &str| {
        let mut n: Vec<String> = s.read_dir(dir).await.unwrap().into_iter().map(|e| e.name).collect();
        n.sort();
        n
    };

    // A new folder: everything, with modes, times and links.
    let to = format!("{}/to", e.dir);
    let bytes = || p.bytes.load(std::sync::atomic::Ordering::Relaxed);
    let before = bytes();
    let Some(st) = onserver::copy(&pool, &from, &to, &o, &p).await.unwrap() else { panic!("no way to copy") };
    assert!(st.errors.is_empty() && st.files == 12, "{} files, {:?}", st.files, st.errors);
    assert_eq!(bytes() - before, large.len() as u64 + 30);
    assert_eq!(names(&to).await, names(&from).await);
    assert_eq!(names(&format!("{to}/sub")).await, [".hidden", "deep"]);
    assert_eq!((s.readlink(&format!("{to}/link")).await.unwrap(), s.readlink(&format!("{to}/broken")).await.unwrap()), ("a b.txt".into(), "nowhere".into()));
    let perms = async |path: String| s.stat(&path).await.unwrap().permissions.unwrap() & 0o7777;
    assert_eq!((perms(format!("{to}/run")).await, perms(format!("{to}/sub/deep")).await), (0o750, 0o500));
    let back = e.local.join("back");
    let st = transfer::get_tree(&pool, &to, &back, &o, &p).await.unwrap();
    assert!(st.errors.is_empty(), "{:?}", st.errors);
    assert_same_tree(&src, &back);
    assert_eq!(day_of(&back.join("a b.txt")), 9000);

    // Again into the same folder, over everything that is there.
    mode(&format!("{to}/sub/deep"), 0o700).await;
    std::fs::write(e.local.join("other"), "older and longer").unwrap();
    transfer::put_file(&pool, &e.local.join("other"), &format!("{to}/zero"), &o, &p).await.unwrap();
    let st = onserver::copy(&pool, &from, &to, &o, &p).await.unwrap().unwrap();
    assert!(st.errors.is_empty() && st.files == 12, "{} files, {:?}", st.files, st.errors);
    assert_eq!(s.stat(&format!("{to}/zero")).await.unwrap().size, Some(0));
    assert_eq!(names(&to).await, names(&from).await);

    // With rules, and with a check of each copy.
    let done = Arc::new(transfer::Finished::default());
    let rules = Rules { masks: Masks::parse("large; *.log"), empty_folders: false, verify: true, ..Rules::default() };
    let some = Options { rules: Arc::new(rules), finished: Some(done.clone()), ..Options::default() };
    let part = format!("{}/part", e.dir);
    let st = onserver::copy(&pool, &from, &part, &some, &p).await.unwrap().unwrap();
    assert!(st.errors.is_empty() && st.files == 10, "{} files, {:?}", st.files, st.errors);
    assert_eq!(names(&format!("{part}/sub")).await, [".hidden"]);
    assert!(!names(&part).await.contains(&"empty".to_string()));
    let other = e.local.join("other");
    transfer::put_file(&pool, &other, &format!("{part}/run"), &o, &p).await.unwrap();
    let wrong = shellship_core::sums::verify(Some(&pool), Some(&pool), &done, &p).await.unwrap();
    assert!(wrong.len() == 1 && wrong[0].contains("/run: the copy differs"), "{wrong:?}");
    // Only that one is copied again.
    let st = onserver::copy(&pool, &from, &part, &some, &p).await.unwrap().unwrap();
    assert!(st.errors.is_empty() && shellship_core::sums::verify(Some(&pool), Some(&pool), &done, &p).await.unwrap().is_empty());
    assert_eq!(s.stat(&format!("{part}/run")).await.unwrap().size, Some(7));

    // One file under another name; a name that leads to the source itself; a folder in the way.
    let twin = format!("{from}/a b 2.txt");
    onserver::copy(&pool, &format!("{from}/a b.txt"), &twin, &o, &p).await.unwrap().unwrap();
    assert_eq!(s.stat(&twin).await.unwrap().size, Some(1));
    for to in [format!("{from}/link"), format!("{from}/empty")] {
        let st = onserver::copy(&pool, &format!("{from}/a b.txt"), &to, &o, &p).await.unwrap().unwrap();
        assert_eq!(st.errors.len(), 1, "{to}: {:?}", st.errors);
    }
    assert_eq!(s.stat(&format!("{from}/a b.txt")).await.unwrap().size, Some(1), "the source is as before");
    assert!(onserver::copy(&pool, &format!("{from}/missing"), &twin, &o, &p).await.is_err());
    // Commands that see no such place have to leave it to SFTP, which gives the reason here.
    let nowhere = format!("{}/nowhere/x", e.dir);
    if let Ok(Some(st)) = onserver::copy(&pool, &from, &nowhere, &o, &p).await {
        assert!(!st.errors.is_empty());
    }
    assert!(!s.is_closed() && s.stat(&nowhere).await.is_err());

    // Parts of a file here and there. Without SFTP it is fetched whole, so a very large one is refused.
    let whole_only = s.protocol() == "SCP";
    let path = format!("{from}/large");
    let size = s.stat(&path).await.unwrap().size.unwrap();
    assert!(size > 50 << 20);
    if whole_only {
        assert!(shellship_core::farfile::open(s, &path, size).await.is_err());
    }
    let path = format!("{from}/{}", if whole_only { "it's $HOME" } else { "large" });
    let size = s.stat(&path).await.unwrap().size.unwrap();
    let mut whole = shellship_core::farfile::open(s, &path, size).await.unwrap();
    tokio::task::spawn_blocking(move || {
        use std::io::{Read, Seek, SeekFrom};
        let mut all = Vec::new();
        assert_eq!(whole.read_to_end(&mut all).unwrap() as u64, size);
        for at in [size - 5, 40_000.min(size - 5), 0] {
            let mut five = [0; 5];
            whole.seek(SeekFrom::Start(at)).unwrap();
            whole.read_exact(&mut five).unwrap();
            assert_eq!(five, all[at as usize..][..5]);
        }
        assert!(whole.seek(SeekFrom::End(3)).unwrap() == size + 3 && whole.read(&mut [0; 9]).unwrap() == 0);
    })
    .await
    .unwrap();
    assert!(shellship_core::farfile::open(s, &from, 0).await.is_err());

    // Sums of both sides.
    use shellship_core::sums::{self, Kind};
    let paths = [format!("{from}/large"), format!("{from}/it's $HOME"), format!("{from}/missing"), format!("{from}/zero")];
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    for kind in Kind::ALL {
        let mut got: Vec<Option<String>> = vec![None; 4];
        sums::remote(&pool.master, s, &paths, kind, &p, |i, r| got[i] = r.ok(), || ()).await.unwrap();
        let here = |f: &str| Some(sums::local(&src.join(f), kind, &p).unwrap());
        assert_eq!(got, [here("large"), here("it's $HOME"), None, here("zero")], "{kind:?}");
    }

    // Stopped in the middle: nothing half-written stays.
    let stopped = Arc::new(Progress::default());
    let there = format!("{}/stopped", e.dir);
    let (copy, ()) = tokio::join!(onserver::copy(&pool, &from, &there, &o, &stopped), async {
        while stopped.files.load(std::sync::atomic::Ordering::Relaxed) == 0 {
            tokio::task::yield_now().await;
        }
        stopped.cancel();
    });
    if copy.is_err() {
        let left = |l: Vec<String>| l.into_iter().filter(|n| n.contains("shellship")).count();
        // The commands tidy up after their end.
        for _ in 0..500 {
            if left(names(&there).await) == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(left(names(&there).await), 0);
    }
    mode(&format!("{from}/sub/deep"), 0o700).await;
    mode(&format!("{to}/sub/deep"), 0o700).await;
    if let Ok(a) = s.lstat(&format!("{there}/sub/deep")).await
        && a.is_dir()
    {
        mode(&format!("{there}/sub/deep"), 0o700).await;
    }
    fresh_dir(s, &e.dir).await;
    std::fs::remove_dir_all(&e.local).unwrap();
}

/// Search by name, size, time and text, with and without commands on the server.
#[tokio::test(flavor = "multi_thread")]
async fn finds_files() {
    use shellship_core::find::{self, Query, What};
    let e = need_env!("find");
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    let s = pool.session(0);
    fresh_dir(s, &e.dir).await;
    let src = e.local.join("src");
    std::fs::create_dir_all(src.join("Sub/deep.log")).unwrap();
    let long = format!("{}Needle", "x".repeat(300 << 10));
    for (f, text) in [("a b.LOG", "one needle"), ("-dash.log", "Needle"), ("it's $HOME [x]", "needle"), ("new\nline.log", "a\nNEEDLE"), ("Sub/.hidden.log", "needle"), ("Sub/long", long.as_str()), ("Sub/\u{fc}ber.txt", "nothing")] {
        std::fs::write(src.join(f), text).unwrap();
        on_day(&src.join(f), 9000);
    }
    on_day(&src.join("a b.LOG"), 9100);
    let p = Arc::new(Progress::default());
    let root = format!("{}/tree", e.dir);
    let st = transfer::put_tree(&pool, &src, &root, &Options::default(), &p).await.unwrap();
    assert!(st.errors.is_empty(), "{:?}", st.errors);
    s.symlink("Sub", &format!("{root}/link.log")).await.unwrap();
    std::os::unix::fs::symlink("Sub", src.join("link.log")).unwrap();

    let all = Query { hidden: true, ..Query::default() };
    let day = 86_400;
    for (q, want) in [
        (Query::default().with_names("*.log"), vec!["-dash.log", "Sub/deep.log", "a b.LOG", "link.log", "new\nline.log"]),
        (all.clone().with_names("*.log; \u{dc}BER"), vec!["-dash.log", "Sub/.hidden.log", "Sub/deep.log", "Sub/\u{fc}ber.txt", "a b.LOG", "link.log", "new\nline.log"]),
        (Query { what: What::Folders, ..Query::default() }, vec!["Sub", "Sub/deep.log"]),
        (Query { what: What::Files, ..Query::default() }.with_names("[x]"), vec!["it's $HOME [x]"]),
        (Query::default().with_names("[a-c]*.log; [!a-z]dash*"), vec!["-dash.log", "a b.LOG"]),
        (Query { size: (Some(100), None), ..Query::default() }, vec!["Sub/long"]),
        (Query { size: (None, Some(6)), ..Query::default() }.with_names("dash; $home"), vec!["-dash.log", "it's $HOME [x]"]),
        (Query { time: (Some(9100 * day), Some(9101 * day)), what: What::Files, ..Query::default() }.with_names("a b"), vec!["a b.LOG"]),
        (Query { time: (None, Some(9050 * day)), what: What::Files, ..Query::default() }.with_names("*.log"), vec!["-dash.log", "new\nline.log"]),
        (Query { text: "needle".into(), ..Query::default() }, vec!["a b.LOG", "it's $HOME [x]"]),
        (Query { text: "needle".into(), any_case: true, ..all }, vec!["-dash.log", "Sub/.hidden.log", "Sub/long", "a b.LOG", "it's $HOME [x]", "new\nline.log"]),
        (Query { text: "-e needle'".into(), ..Query::default() }, vec![]),
        (Query::default().with_names("no such"), vec![]),
    ] {
        let (mut there, mut here) = (Vec::new(), Vec::new());
        let unread = find::remote(&pool.master, s, &root, &q, &p, |f| there.push((f.path[root.len() + 1..].to_string(), f.is_dir, f.size)), || ()).await.unwrap();
        find::local(&src, &q, &p, |f| here.push((f.path[src.as_os_str().len() + 1..].to_string(), f.is_dir, f.size))).unwrap();
        there.sort();
        here.sort();
        assert_eq!(there.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), want, "{q:?}");
        assert_eq!((there, unread), (here, 0), "{q:?}");
    }
    // A folder that cannot be read is counted, one that is not there is an error or finds nothing.
    prepare(&e, &format!("chmod 0 '{root}/Sub'")).await;
    let mut n = 0;
    let unread = find::remote(&pool.master, s, &root, &Query::default().with_names("*.log"), &p, |_| n += 1, || ()).await.unwrap();
    assert_eq!((n, unread), (4, 1));
    prepare(&e, &format!("chmod 700 '{root}/Sub'")).await;
    match find::remote(&pool.master, s, &format!("{root}/nowhere"), &Query::default(), &p, |_| panic!("nothing is there"), || ()).await {
        Ok(unread) => assert!(unread > 0),
        Err(e) => assert!(!e.to_string().is_empty()),
    }
    fresh_dir(s, &e.dir).await;
    std::fs::remove_dir_all(&e.local).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn new_files_and_links() {
    use shellship_core::ops;
    let e = need_env!("made");
    let s = Session::open(&e.master).await.unwrap();
    fresh_dir(&s, &e.dir).await;
    for name in ["new file", "-dash", "it's $HOME", "line\nbreak"] {
        let f = format!("{}/{name}", e.dir);
        ops::make_file(&s, &f).await.unwrap();
        assert_eq!(s.stat(&f).await.unwrap().size, Some(0));
    }
    // What is there stays.
    let f = format!("{}/full", e.dir);
    std::fs::write(e.local.join("full"), "text").unwrap();
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    transfer::put_file(&pool, &e.local.join("full"), &f, &Options::default(), &Arc::new(Progress::default())).await.unwrap();
    assert!(ops::make_file(&s, &f).await.is_err());
    assert_eq!(s.stat(&f).await.unwrap().size, Some(4));
    let link = format!("{}/link", e.dir);
    ops::make_link(&s, "new file", &link, false).await.unwrap();
    assert!(ops::make_link(&s, "full", &link, false).await.is_err());
    assert_eq!(s.readlink(&link).await.unwrap(), "new file");
    for target in ["full", "it's $HOME", "/no/where", "-dash", "."] {
        ops::make_link(&s, target, &link, true).await.unwrap();
        assert_eq!(s.readlink(&link).await.unwrap(), target);
    }
    // It led to a folder, and was changed all the same; nothing is left over.
    ops::make_link(&s, "full", &link, true).await.unwrap();
    assert_eq!((s.stat(&link).await.unwrap().size, s.read_dir(&e.dir).await.unwrap().len()), (Some(4), 6));
    fresh_dir(&s, &e.dir).await;
    std::fs::remove_dir_all(&e.local).unwrap();
}

/// Archives of files on the server, and ones that were made to write elsewhere.
#[tokio::test(flavor = "multi_thread")]
async fn archives() {
    use shellship_core::archive::{Format, extract, pack};
    let e = need_env!("archives");
    let (m, p) = (&e.master, Arc::new(Progress::default()));
    let pool = Pool::open(e.master.clone(), 1).await.unwrap();
    let s = pool.session(0);
    fresh_dir(s, &e.dir).await;
    let src = e.local.join("src");
    std::fs::create_dir_all(src.join("it's $HOME [x]/empty")).unwrap();
    for (f, content) in [("it's $HOME [x]/\u{fc}ber.txt", pattern(3 << 20, 5)), ("it's $HOME [x]/.hidden", b"h".to_vec()), ("-dash.txt", b"d".to_vec()), ("@at", b"a".to_vec())] {
        std::fs::write(src.join(f), content).unwrap();
        on_day(&src.join(f), 9000);
    }
    let st = transfer::put_tree(&pool, &src, &format!("{}/src", e.dir), &Options::default(), &p).await.unwrap();
    assert!(st.errors.is_empty(), "{:?}", st.errors);
    s.symlink(".hidden", &format!("{}/src/it's $HOME [x]/link", e.dir)).await.unwrap();
    let dir = format!("{}/src", e.dir);
    let (dir, out) = (Path::new(&dir), format!("{}/out", e.dir));
    let names: Vec<&Path> = ["it's $HOME [x]", "-dash.txt", "@at"].iter().map(Path::new).collect();
    let runs_commands = m.script(b":").await.is_ok_and(|o| o.code == 0);
    let small = std::env::var("SHELLSHIP_TEST_HOST").unwrap().ends_with("busybox");
    for format in [Format::Tar, Format::Gzip, Format::Bzip2, Format::Xz, Format::Zstd, Format::Zip] {
        let file = dir.join(format!("a [1] it's{}", format.ending()));
        let bytes = Arc::new(Progress::default());
        let packed = pack(Some(m), dir, &names, &file, format, &bytes).await;
        if !runs_commands {
            assert!(format!("{:#}", packed.unwrap_err()).contains("Only a server that runs commands"));
            continue;
        }
        // BusyBox extracts xz only, and has no zstd and zip.
        if small && matches!(format, Format::Xz | Format::Zstd | Format::Zip) {
            assert!(packed.is_err(), "{format:?}");
            continue;
        }
        assert_eq!(packed.unwrap(), Vec::<String>::new(), "{format:?}");
        assert_eq!(bytes.bytes.load(std::sync::atomic::Ordering::Relaxed) >= 3 << 20, format.counts(), "{format:?}");
        fresh_dir(s, &out).await;
        for _ in 0..2 {
            extract(Some(m), &file, Path::new(&out), "a [1]", format, &p).await.unwrap();
        }
        let mut there: Vec<String> = s.read_dir(&out).await.unwrap().into_iter().map(|e| e.name).collect();
        there.sort();
        assert_eq!(there, ["a [1]", "a [1] 2"], "{format:?}");
        let back = e.local.join("back");
        let st = transfer::get_tree(&pool, &format!("{out}/a [1] 2"), &back, &Options::default(), &p).await.unwrap();
        assert!(st.errors.is_empty(), "{:?}", st.errors);
        assert_same_tree(&src, &back);
        assert_eq!(s.readlink(&format!("{out}/a [1] 2/it's $HOME [x]/link")).await.unwrap(), ".hidden");
        assert_eq!(day_of(&back.join("-dash.txt")), 9000);
        std::fs::remove_dir_all(&back).unwrap();
        // One item keeps its name.
        let one = dir.join(format!("one{}", format.ending()));
        pack(Some(m), dir, &names[1..2], &one, format, &p).await.unwrap();
        for _ in 0..2 {
            extract(Some(m), &one, Path::new(&out), "one", format, &p).await.unwrap();
        }
        assert_eq!(s.stat(&format!("{out}/-dash 2.txt")).await.unwrap().size, Some(1));
        // What cannot be read is reported, and the rest is packed.
        prepare(&e, &format!("cd '{}/src' && rm -f secret && echo x >secret && chmod 0 secret", e.dir)).await;
        let some = dir.join(format!("some{}", format.ending()));
        let missing = pack(Some(m), dir, &[names[2], Path::new("nowhere"), Path::new("secret")], &some, format, &p).await.unwrap();
        assert!(["nowhere", "secret"].iter().all(|n| missing.iter().any(|t| t.contains(n))), "{format:?}: {missing:?}");
    }
    if !runs_commands {
        fresh_dir(s, &e.dir).await;
        std::fs::remove_dir_all(&e.local).unwrap();
        return;
    }
    // Each would write "attack" into the folder beside the one it is extracted to.
    let made = std::process::Command::new("python3").arg("-c").arg(ATTACKS).current_dir(&e.local).status().unwrap();
    assert!(made.success());
    fresh_dir(s, &out).await;
    let victim = format!("{}/victim", e.dir);
    fresh_dir(s, &victim).await;
    let mut tried = 0;
    for (name, why) in [
        ("up.tar", "out of the folder"), ("up.tar.gz", "out of the folder"), ("up.zip", "out of the folder"), ("absolute.tar", "out of the folder"),
        ("link.tar", "through a link"), ("link.tar.gz", "through a link"), ("link.zip", "through a link"), ("hard.tar", "out of the folder"), ("twice.tar", "second time"),
    ] {
        if small && name.ends_with(".zip") {
            continue;
        }
        let there = format!("{}/{name}", e.dir);
        transfer::put_file(&pool, &e.local.join(name), &there, &Options::default(), &p).await.unwrap();
        let (format, stem) = Format::of(name).unwrap();
        let said = extract(Some(m), Path::new(&there), Path::new(&out), stem, format, &p).await.unwrap_err().to_string();
        assert!(said.contains(why), "{name}: {said}");
        // The same on this computer.
        let here = e.local.join("here");
        std::fs::create_dir_all(&here).unwrap();
        let said = extract(None, &e.local.join(name), &here, stem, format, &p).await.unwrap_err().to_string();
        assert!(said.contains(why), "{name}: {said}");
        assert_eq!(std::fs::read_dir(&here).unwrap().count(), 0, "{name}");
        tried += 1;
    }
    assert!(tried >= 7);
    // A broken one leaves nothing.
    let cut = std::fs::read(e.local.join("good.tar.gz")).unwrap();
    std::fs::write(e.local.join("cut.tar.gz"), &cut[..cut.len() / 2]).unwrap();
    let there = format!("{}/cut.tar.gz", e.dir);
    transfer::put_file(&pool, &e.local.join("cut.tar.gz"), &there, &Options::default(), &p).await.unwrap();
    assert!(extract(Some(m), Path::new(&there), Path::new(&out), "cut", Format::Gzip, &p).await.is_err());
    assert_eq!((s.read_dir(&out).await.unwrap().len(), s.read_dir(&victim).await.unwrap().len()), (0, 0));
    // No set-user-ID.
    let there = format!("{}/good.tar.gz", e.dir);
    transfer::put_file(&pool, &e.local.join("good.tar.gz"), &there, &Options::default(), &p).await.unwrap();
    extract(Some(m), Path::new(&there), Path::new(&out), "good", Format::Gzip, &p).await.unwrap();
    assert_eq!(s.stat(&format!("{out}/good/program")).await.unwrap().permissions.map(|m| m & 0o7000), Some(0));
    fresh_dir(s, &e.dir).await;
    std::fs::remove_dir_all(&e.local).unwrap();
}

const ATTACKS: &str = r#"
import io, os, tarfile, zipfile
def tar(name, *members):
    with tarfile.open(name, 'w:gz' if name.endswith('.gz') else 'w') as t:
        for path, kind, more in members:
            i = tarfile.TarInfo(path)
            i.type = kind
            i.mode = 0o755
            if kind == tarfile.REGTYPE:
                i.size = len(more)
                t.addfile(i, io.BytesIO(more))
            else:
                i.linkname = more
                t.addfile(i)
F, L, H = tarfile.REGTYPE, tarfile.SYMTYPE, tarfile.LNKTYPE
for end in ('.tar', '.tar.gz'):
    tar('up' + end, ('fine', F, b'x'), ('../victim/attack', F, b'x'))
    tar('link' + end, ('a', L, '../../../victim'), ('a/attack', F, b'x'))
tar('absolute.tar', (os.path.abspath('attack'), F, b'x'))
tar('hard.tar', ('a', H, '../../../victim/x'), ('b', F, b'x'))
tar('twice.tar', ('a', L, '../../../victim/attack'), ('a', F, b'x'))
with zipfile.ZipFile('up.zip', 'w') as z:
    z.writestr('fine', 'x')
    z.writestr('../victim/attack', 'x')
with zipfile.ZipFile('link.zip', 'w') as z:
    i = zipfile.ZipInfo('a')
    i.create_system = 3
    i.external_attr = 0o120777 << 16
    z.writestr(i, '../../../victim')
    z.writestr('a/attack', 'x')
with tarfile.open('good.tar.gz', 'w:gz') as t:
    for n in ('program', 'data'):
        i = tarfile.TarInfo(n)
        i.mode = 0o6755
        i.size = 300000
        t.addfile(i, io.BytesIO(os.urandom(300000)))
"#;
