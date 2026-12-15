//! Integration tests against a real OpenSSH server.
//!
//! Set SHELLSHIP_TEST_HOST to an ssh destination (alias or user@host, key auth,
//! no prompts) and SHELLSHIP_TEST_DIR to a writable scratch directory on it.
//! Without them the tests are skipped. `scripts/test-integration.sh` runs
//! them against a throwaway sshd in the dev container.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use shellship_core::sftp::Session;
use shellship_core::ssh::{Master, Target};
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
    Some(Env { master: Master::new(Target::new(host)).unwrap(), dir: format!("{base}/{name}"), local })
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

#[tokio::test(flavor = "multi_thread")]
async fn login_failure_is_reported() {
    if std::env::var("SHELLSHIP_TEST_HOST").is_err() {
        return;
    }
    let mut t = Target::new("nobody-shellship-test@127.0.0.1");
    t.options = vec!["BatchMode=yes".into(), "ConnectTimeout=5".into(), "ControlMaster=no".into()];
    t.port = std::env::var("SHELLSHIP_TEST_PORT").ok().and_then(|p| p.parse().ok());
    let err = Session::open(&Master::new(t).unwrap()).await.err().expect("login must fail");
    let msg = format!("{err:#}");
    assert!(msg.contains("ssh:") && (msg.contains("Permission denied") || msg.contains("refused")), "{msg}");
}
