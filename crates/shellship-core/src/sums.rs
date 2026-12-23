//! Checksums of files on this computer and on servers, and the check of a copy.
//!
//! A server with a shell calculates them itself. From any other the file is
//! read, which takes as long as a download.

use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Context, Result};
use sha1::Digest;

use crate::sftp::proto::SSH_FXF_READ;
use crate::sftp::{Attrs, Session, expect_data};
use crate::ssh::Master;
use crate::transfer::{Cancelled, Finished, Pool, Progress};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sha256,
    Sha512,
    Sha1,
    Md5,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Sha256, Kind::Sha512, Kind::Sha1, Kind::Md5];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Sha256 => "SHA-256",
            Kind::Sha512 => "SHA-512",
            Kind::Sha1 => "SHA-1",
            Kind::Md5 => "MD5",
        }
    }

    /// Of the sum as text.
    pub fn digits(self) -> usize {
        match self {
            Kind::Sha256 => 64,
            Kind::Sha512 => 128,
            Kind::Sha1 => 40,
            Kind::Md5 => 32,
        }
    }

    /// "256": what the names of the programs end with.
    fn number(self) -> &'static str {
        match self {
            Kind::Sha256 => "256",
            Kind::Sha512 => "512",
            Kind::Sha1 => "1",
            Kind::Md5 => "",
        }
    }

    /// Shell commands that define `sum`, which prints the sum of its input. They
    /// print `none` where the server has no program for it.
    fn command(self) -> String {
        let (n, md5) = (self.number(), self == Kind::Md5);
        let name = if md5 { "md5".to_string() } else { format!("sha{n}") };
        let perl = if md5 { String::new() } else { format!("elif command -v shasum; then sum() {{ shasum -a {n}; }}\n") };
        format!(
            "if command -v {name}sum; then sum() {{ {name}sum; }}\n{perl}\
             elif command -v openssl; then sum() {{ openssl dgst -{name} -r; }}\n\
             elif command -v {name}; then sum() {{ {name} -q; }}\n\
             else sum() {{ echo none; }}; fi >/dev/null 2>&1\n"
        )
    }
}

enum Hasher {
    Sha256(sha2::Sha256),
    Sha512(sha2::Sha512),
    Sha1(sha1::Sha1),
    Md5(md5::Context),
}

impl Hasher {
    fn new(kind: Kind) -> Hasher {
        match kind {
            Kind::Sha256 => Hasher::Sha256(Default::default()),
            Kind::Sha512 => Hasher::Sha512(Default::default()),
            Kind::Sha1 => Hasher::Sha1(Default::default()),
            Kind::Md5 => Hasher::Md5(md5::Context::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha512(h) => h.update(data),
            Hasher::Sha1(h) => h.update(data),
            Hasher::Md5(h) => h.consume(data),
        }
    }

    fn text(self) -> String {
        let hex = |b: &[u8]| data_encoding::HEXLOWER.encode(b);
        match self {
            Hasher::Sha256(h) => hex(&h.finalize()),
            Hasher::Sha512(h) => hex(&h.finalize()),
            Hasher::Sha1(h) => hex(&h.finalize()),
            Hasher::Md5(h) => hex(&h.finalize().0),
        }
    }
}

/// Of a file on this computer. It blocks.
pub fn local(path: &Path, kind: Kind, progress: &Progress) -> Result<String> {
    let file = std::fs::File::open(path)?;
    anyhow::ensure!(file.metadata()?.is_file(), "not a file");
    content(file, kind, progress)
}

fn content(mut file: impl Read, kind: Kind, progress: &Progress) -> Result<String> {
    let mut hasher = Hasher::new(kind);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if progress.is_cancelled() || progress.is_leaving() {
            return Err(Cancelled.into());
        }
        match file.read(&mut buf)? {
            0 => return Ok(hasher.text()),
            n => hasher.update(&buf[..n]),
        }
    }
}

/// Of files on a server, in their order; `each` gets them as they come.
/// `reading` is called when a file has to be read from there for it.
pub async fn remote(m: &Master, s: &Session, paths: &[&str], kind: Kind, progress: &Arc<Progress>, mut each: impl FnMut(usize, Result<String>), mut reading: impl FnMut()) -> Result<()> {
    let id = format!("{:016x}", rand::random::<u64>());
    let mut found: Vec<Option<String>> = vec![None; paths.len()];
    let mut at = 0;
    for some in crate::shell::chunks(paths, |p| p.len()) {
        let mut script = kind.command().into_bytes();
        for (i, path) in some.iter().enumerate() {
            script.extend(b"p=");
            script.extend(m.quote(path));
            // Not a pipe or device, which might have no end.
            script.extend(format!("\n[ ! -f \"$p\" ] || echo \"{id} {} $(sum <\"$p\")\" || exit 1\n", at + i).bytes());
        }
        at += some.len();
        let not_run = crate::shell::run_lines(m, &script, progress, |line| {
            let mut words = line.split_whitespace();
            if words.next() == Some(&id)
                && let (Some(i), Some(sum)) = (words.next().and_then(|n| n.parse::<usize>().ok()).filter(|i| *i < found.len()), words.next())
                && sum.len() == kind.digits()
                && sum.bytes().all(|b| b.is_ascii_hexdigit())
            {
                let sum = sum.to_ascii_lowercase();
                each(i, Ok(sum.clone()));
                found[i] = Some(sum);
            }
        });
        if not_run.await?.is_some() {
            break;
        }
    }
    for (i, path) in paths.iter().enumerate().filter(|(i, _)| found[*i].is_none()) {
        reading();
        let sum = read(s, path, kind, progress).await;
        if s.is_closed() || progress.is_cancelled() {
            return sum.map(|_| ());
        }
        each(i, sum);
    }
    Ok(())
}

async fn read(s: &Session, path: &str, kind: Kind, progress: &Arc<Progress>) -> Result<String> {
    progress.gate().await?;
    let attrs = s.stat(path).await?;
    anyhow::ensure!(attrs.is_file(), "{path}: not a file");
    if let Some(shell) = s.shell() {
        // Without a name, so that nothing of it can stay.
        let dir = crate::private::new_temp_dir("shellship-sum")?;
        let temp = dir.join("file");
        let file = std::fs::File::options().read(true).write(true).create_new(true).open(&temp);
        let _ = std::fs::remove_file(&temp);
        let _ = std::fs::remove_dir(&dir);
        let mut file = file?;
        shell.get(path, &file, progress).await?;
        std::io::Seek::rewind(&mut file)?;
        let progress = progress.clone();
        return tokio::task::spawn_blocking(move || content(file, kind, &progress)).await?;
    }
    let mut hasher = Hasher::new(kind);
    read_all(s, path, progress, |data| {
        hasher.update(data);
        true
    })
    .await?;
    Ok(hasher.text())
}

/// Read a file from its start, until `each` has enough.
pub(crate) async fn read_all(s: &Session, path: &str, progress: &Progress, mut each: impl FnMut(&[u8]) -> bool) -> Result<()> {
    let h = s.open_file(path, SSH_FXF_READ, &Attrs::default()).await?;
    let size = s.fstat(&h).await.ok().and_then(|a| a.size).unwrap_or(0);
    let chunk = s.max_read() as u64;
    let window = (8 << 20) / chunk as usize;
    let mut next = 0;
    let mut inflight = VecDeque::new();
    let result = async {
        loop {
            progress.gate().await?;
            while inflight.len() < window.max(1) && next < size {
                let len = chunk.min(size - next);
                inflight.push_back((next, len, s.send_read(&h, next, len as u32)?));
                next += len;
            }
            let Some((at, len, p)) = inflight.pop_front() else { return Ok(()) };
            let data = expect_data(p.wait().await?, len)?.context("the file became shorter")?;
            let got = data.len() as u64;
            progress.add(got);
            if !each(&data) {
                return Ok(());
            }
            if got < len {
                inflight.push_front((at + got, len - got, s.send_read(&h, at + got, (len - got) as u32)?));
            }
        }
    };
    let result = result.await;
    let _ = s.close(&h).await;
    result
}

/// Compare the copies that were not checked yet with what they came from. The
/// result names those that differ, which are no longer finished then.
/// `from`, `to`: the server, or this computer.
pub async fn verify(from: Option<&Pool>, to: Option<&Pool>, done: &Finished, progress: &Arc<Progress>) -> Result<Vec<String>> {
    let copies = done.unchecked();
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    progress.checking.store(true, Ordering::Relaxed);
    let sources: Vec<_> = copies.iter().map(|c| c.1.as_path()).collect();
    let targets: Vec<_> = copies.iter().map(|c| c.2.as_path()).collect();
    let both = tokio::try_join!(side(from, &sources, progress), side(to, &targets, progress));
    progress.checking.store(false, Ordering::Relaxed);
    let (a, b) = both?;
    let mut errors = Vec::new();
    for ((key, _, target), (a, b)) in copies.iter().zip(a.into_iter().zip(b)) {
        let problem = match (a, b) {
            (Ok(a), Ok(b)) if a == b => None,
            (Ok(_), Ok(_)) => Some("the copy differs from the original".to_string()),
            (Err(e), _) | (_, Err(e)) => Some(format!("the copy could not be checked: {e:#}")),
        };
        done.checked(key, problem.is_none());
        errors.extend(problem.map(|p| format!("{}: {p}", target.display())));
    }
    Ok(errors)
}

async fn side(pool: Option<&Pool>, paths: &[&Path], progress: &Arc<Progress>) -> Result<Vec<Result<String>>> {
    if let Some(pool) = pool {
        let mut out: Vec<Result<String>> = paths.iter().map(|_| Err(anyhow::anyhow!("no sum"))).collect();
        // Paths of servers are text.
        let paths: Vec<_> = paths.iter().map(|p| p.to_string_lossy()).collect();
        let paths: Vec<&str> = paths.iter().map(|p| &**p).collect();
        remote(&pool.master, pool.session(0), &paths, Kind::Sha256, progress, |i, r| out[i] = r, || ()).await?;
        return Ok(out);
    }
    let mut out = Vec::new();
    for p in paths {
        progress.gate().await?;
        let (p, progress) = (p.to_path_buf(), progress.clone());
        out.push(tokio::task::spawn_blocking(move || local(&p, Kind::Sha256, &progress)).await?);
    }
    Ok(out)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn known_sums() {
        let file = std::env::temp_dir().join(format!("shellship-sums-{}", std::process::id()));
        std::fs::write(&file, "abc").unwrap();
        let of = |kind| local(&file, kind, &Progress::default()).unwrap();
        assert_eq!(of(Kind::Sha256), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(of(Kind::Sha1), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(of(Kind::Md5), "900150983cd24fb0d6963f7d28e17f72");
        assert!(of(Kind::Sha512).starts_with("ddaf35a193617aba"));
        for k in Kind::ALL {
            assert_eq!(of(k).len(), k.digits());
            // The commands that a server uses say the same.
            let script = format!("{}sum <\"$0\"; command() {{ [ \"$2\" = openssl ]; }}\n{}sum <\"$0\"", k.command(), k.command());
            let out = std::process::Command::new("sh").arg("-c").arg(script).arg(&file).output().unwrap();
            let text = String::from_utf8(out.stdout).unwrap();
            for line in text.lines().filter(|l| *l != "none") {
                assert_eq!(line.split_whitespace().next().unwrap(), of(k), "{k:?}");
            }
        }
        std::fs::remove_file(&file).unwrap();
    }
}
