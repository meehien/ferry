//! Archives on a computer without the programs for them, which is Windows.
//!
//! The rules are those of the scripts: a name that leads out of the folder, or
//! goes through a link, refuses the whole archive, and links are made last.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use tokio::runtime::Handle;
use zip::write::{ExtendedFileOptions, FileOptions};

use super::{Format, leaves, plain};
use crate::links::Link;
use crate::os::{self, How};
use crate::rules::{Rules, safe_name};
use crate::sftp::Attrs;
use crate::transfer::{Cancelled, Progress, fold};

/// Counts what is read, and waits or stops as the user wants.
struct Counted<R> {
    from: R,
    progress: Arc<Progress>,
    on: Handle,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.on.block_on(self.progress.gate()).map_err(std::io::Error::other)?;
        let n = self.from.read(buf)?;
        self.progress.add(n as u64);
        Ok(n)
    }
}

/// A folder for this work alone, gone at the end.
struct Work(PathBuf);

impl Work {
    fn new(dir: &Path) -> Result<Work> {
        let at = dir.join(format!(".shellship-{:016x}", rand::random::<u64>()));
        os::make_private_dir(&at)?;
        Ok(Work(at))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn on_a_thread<T: Send + 'static>(progress: &Arc<Progress>, work: impl FnOnce(Handle) -> Result<T> + Send + 'static) -> Result<T> {
    let on = Handle::current();
    let r = tokio::task::spawn_blocking(move || work(on)).await?;
    // The programs in between make a message of it.
    if r.is_err() && progress.is_cancelled() { Err(Cancelled.into()) } else { r }
}

pub(super) async fn pack(dir: &Path, names: &[&Path], target: &Path, format: Format, progress: &Arc<Progress>) -> Result<Vec<String>> {
    let (dir, target, p) = (dir.to_owned(), target.to_owned(), progress.clone());
    let names: Vec<String> = names.iter().map(|n| n.to_string_lossy().into_owned()).collect();
    on_a_thread(progress, move |on| {
        let work = Work::new(&dir)?;
        let new = work.0.join("a");
        let to = BufWriter::with_capacity(1 << 18, os::create(&new, How::New, 0o666)?);
        let mut into = Packer::new(to, format)?;
        let mut missing = Vec::new();
        // What is in a folder follows it at once.
        let mut open: Vec<String> = names.into_iter().rev().collect();
        while let Some(name) = open.pop() {
            on.block_on(p.gate())?;
            let path = dir.join(&name);
            if let Err(e) = add(&mut into, &path, &name, &mut open, &p, &on)? {
                missing.push(format!("{name}: {e}"));
            }
        }
        into.finish()?;
        if target.symlink_metadata().is_ok() {
            bail!("“{}” is there already", target.file_name().unwrap_or_default().display());
        }
        std::fs::rename(new, target)?;
        Ok(missing)
    })
    .await
}

/// The inner error is about this item only.
fn add(into: &mut Packer, path: &Path, name: &str, open: &mut Vec<String>, p: &Arc<Progress>, on: &Handle) -> Result<std::io::Result<()>> {
    // Not over what cannot be read: nothing of it is in the archive then.
    macro_rules! need {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            }
        };
    }
    let m = need!(path.symlink_metadata());
    let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    if m.is_symlink() {
        let to = need!(std::fs::read_link(path));
        let to = if cfg!(windows) && to.is_relative() { to.to_string_lossy().replace('\\', "/") } else { to.to_string_lossy().into_owned() };
        into.link(name, &to, time)?;
    } else if m.is_dir() {
        let mut inside = Vec::new();
        for e in need!(std::fs::read_dir(path)) {
            match need!(e).file_name().into_string() {
                Ok(n) => inside.push(format!("{name}/{n}")),
                Err(n) => return Ok(Err(std::io::Error::other(format!("“{}” has a name that is no text", n.display())))),
            }
        }
        into.folder(name, time)?;
        inside.sort_by(|a, b| b.cmp(a));
        open.extend(inside);
    } else {
        let file = need!(File::open(path));
        let size = need!(file.metadata()).len();
        let from = Counted { from: file, progress: p.clone(), on: on.clone() };
        return into.file(name, size, time, from);
    }
    Ok(Ok(()))
}

enum Packer {
    Zip(Box<zip::ZipWriter<BufWriter<File>>>),
    Tar(tar::Builder<Stream>),
}

/// What the tar goes through.
enum Stream {
    Plain(BufWriter<File>),
    Gzip(flate2::write::GzEncoder<BufWriter<File>>),
    Bzip2(bzip2::write::BzEncoder<BufWriter<File>>),
    Xz(Box<lzma_rust2::XzWriter<BufWriter<File>>>),
    Zstd(zstd::Encoder<'static, BufWriter<File>>),
}

impl Stream {
    fn writer(&mut self) -> &mut dyn Write {
        match self {
            Stream::Plain(w) => w,
            Stream::Gzip(w) => w,
            Stream::Bzip2(w) => w,
            Stream::Xz(w) => w,
            Stream::Zstd(w) => w,
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.writer().write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.writer().flush()
    }
}

/// Exactly `left` bytes, whatever happens to the file meanwhile: a tar has the
/// size of a file before its content.
struct Exact<R> {
    from: R,
    left: u64,
    failed: Option<std::io::Error>,
}

impl<R: Read> Read for Exact<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = usize::try_from(self.left).unwrap_or(usize::MAX).min(buf.len());
        if n == 0 {
            return Ok(0);
        }
        let got = match &self.failed {
            Some(_) => 0,
            None => match self.from.read(&mut buf[..n]) {
                Ok(0) => {
                    self.failed = Some(std::io::Error::other("the file became shorter meanwhile"));
                    0
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return Err(e),
                Err(e) => {
                    self.failed = Some(e);
                    0
                }
                Ok(got) => got,
            },
        };
        let got = if got == 0 {
            buf[..n].fill(0);
            n
        } else {
            got
        };
        self.left -= got as u64;
        Ok(got)
    }
}

impl Packer {
    fn new(to: BufWriter<File>, format: Format) -> Result<Packer> {
        Ok(Packer::Tar(tar::Builder::new(match format {
            Format::Zip => return Ok(Packer::Zip(Box::new(zip::ZipWriter::new(to)))),
            Format::Tar => Stream::Plain(to),
            Format::Gzip => Stream::Gzip(flate2::write::GzEncoder::new(to, flate2::Compression::default())),
            Format::Bzip2 => Stream::Bzip2(bzip2::write::BzEncoder::new(to, bzip2::Compression::best())),
            Format::Xz => Stream::Xz(Box::new(lzma_rust2::XzWriter::new(to, lzma_rust2::XzOptions::with_preset(6))?)),
            Format::Zstd => Stream::Zstd(zstd::Encoder::new(to, 3)?),
        })))
    }

    fn header(kind: tar::EntryType, size: u64, mode: u32, time: u64) -> tar::Header {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(kind);
        h.set_size(size);
        h.set_mode(mode);
        h.set_mtime(time);
        h
    }

    fn folder(&mut self, name: &str, time: u64) -> Result<()> {
        match self {
            Packer::Zip(z) => z.add_directory(format!("{name}/"), options(time)?)?,
            Packer::Tar(t) => t.append_data(&mut Self::header(tar::EntryType::Directory, 0, 0o755, time), format!("{name}/"), std::io::empty())?,
        }
        Ok(())
    }

    fn link(&mut self, name: &str, target: &str, time: u64) -> Result<()> {
        match self {
            Packer::Zip(z) => z.add_symlink(name, target, options(time)?)?,
            Packer::Tar(t) => t.append_link(&mut Self::header(tar::EntryType::Symlink, 0, 0o777, time), name, target)?,
        }
        Ok(())
    }

    fn file(&mut self, name: &str, size: u64, time: u64, from: Counted<File>) -> Result<std::io::Result<()>> {
        let (progress, on) = (from.progress.clone(), from.on.clone());
        let mut from = Exact { from, left: size, failed: None };
        match self {
            Packer::Zip(z) => {
                z.start_file(name, options(time)?.large_file(size >= u64::from(u32::MAX)))?;
                std::io::copy(&mut from, z)?;
            }
            Packer::Tar(t) => t.append_data(&mut Self::header(tar::EntryType::Regular, size, 0o644, time), name, &mut from)?,
        }
        match from.failed {
            Some(e) => {
                // The user stopped it: that ends all of it.
                on.block_on(progress.gate())?;
                Ok(Err(e))
            }
            None => Ok(Ok(())),
        }
    }

    fn finish(self) -> Result<()> {
        let to = match self {
            Packer::Zip(z) => z.finish()?,
            Packer::Tar(t) => match t.into_inner()? {
                Stream::Plain(w) => w,
                Stream::Gzip(w) => w.finish()?,
                Stream::Bzip2(w) => w.finish()?,
                Stream::Xz(w) => w.finish()?,
                Stream::Zstd(w) => w.finish()?,
            },
        };
        to.into_inner().map_err(std::io::IntoInnerError::into_error)?;
        Ok(())
    }
}

/// With the time twice: old programs only know the one without a time zone.
fn options(time: u64) -> Result<FileOptions<'static, 'static, ExtendedFileOptions>> {
    let local = os::local_time(time as i64).and_then(|t| zip::DateTime::from_date_and_time((t.tm_year + 1900).try_into().ok()?, (t.tm_mon + 1) as u8, t.tm_mday as u8, t.tm_hour as u8, t.tm_min as u8, t.tm_sec as u8).ok());
    let o = FileOptions::<ExtendedFileOptions>::default().last_modified_time(local.unwrap_or(zip::DateTime::DEFAULT));
    Ok(o.with_extended_timestamp(Some(u32::try_from(time).unwrap_or(u32::MAX)), None, None)?)
}

/// The names of an archive, and where they are on this computer.
struct Tree {
    top: PathBuf,
    at: HashMap<String, PathBuf>,
    /// In small letters.
    used: HashSet<PathBuf>,
    links: HashMap<String, String>,
    times: Vec<(PathBuf, SystemTime)>,
    missing: Vec<String>,
}

impl Tree {
    /// Where this name goes. None: it is the folder itself.
    fn place(&mut self, name: &str) -> Result<Option<(String, PathBuf)>> {
        if leaves(name) {
            bail!("“{name}” in the archive leads out of the folder. Nothing was extracted");
        }
        let all = plain(name);
        if all.is_empty() {
            return Ok(None);
        }
        let mut dir = self.top.clone();
        for end in all.match_indices('/').map(|m| m.0).chain([all.len()]) {
            let so_far = &all[..end];
            if end < all.len() && self.links.contains_key(so_far) {
                bail!("“{name}” in the archive goes through a link. Nothing was extracted");
            }
            if let Some(known) = self.at.get(so_far) {
                dir.clone_from(known);
                continue;
            }
            let own = safe_name(so_far.rsplit('/').next().unwrap_or(so_far));
            let small = |n: &str| dir.join(fold(n));
            let free = std::iter::once(own.clone()).chain((2..).map(|i| numbered(&own, i))).find(|n| !self.used.contains(&small(n))).context("no free name")?;
            self.used.insert(small(&free));
            dir.push(free);
            self.at.insert(so_far.into(), dir.clone());
        }
        Ok(Some((all, dir)))
    }

    fn folder(&mut self, name: &str, time: Option<SystemTime>) -> Result<()> {
        let Some((all, at)) = self.place(name)? else { return Ok(()) };
        self.no_link(&all)?;
        std::fs::create_dir_all(&at)?;
        self.times.extend(time.map(|t| (at, t)));
        Ok(())
    }

    fn file(&mut self, name: &str, time: Option<SystemTime>, from: &mut impl Read) -> Result<()> {
        let Some((all, at)) = self.place(name)? else { return Ok(()) };
        self.no_link(&all)?;
        std::fs::create_dir_all(at.parent().context("no folder")?)?;
        let mut to = os::create(&at, How::Empty, 0o666)?;
        std::io::copy(from, &mut to).with_context(|| format!("“{name}”"))?;
        if let Some(t) = time {
            let _ = to.set_modified(t);
        }
        Ok(())
    }

    fn link(&mut self, name: &str, target: String) -> Result<()> {
        let Some((all, at)) = self.place(name)? else { return Ok(()) };
        self.no_link(&all)?;
        if at.symlink_metadata().is_ok() {
            bail!("“{name}” is a link in the archive, and is in it a second time. Nothing was extracted");
        }
        self.links.insert(all, target);
        Ok(())
    }

    fn no_link(&self, all: &str) -> Result<()> {
        if self.links.contains_key(all) {
            bail!("“{all}” is a link in the archive, and is in it a second time. Nothing was extracted");
        }
        Ok(())
    }

    /// Another name of a file that came before.
    fn name_again(&mut self, name: &str, of: &str) -> Result<()> {
        if leaves(of) {
            bail!("A link in the archive leads to “{of}”, out of the folder. Nothing was extracted");
        }
        let Some((all, at)) = self.place(name)? else { return Ok(()) };
        self.no_link(&all)?;
        match self.at.get(&plain(of)).filter(|f| f.is_file()) {
            Some(file) if *file != at => {
                std::fs::create_dir_all(at.parent().context("no folder")?)?;
                std::fs::hard_link(file, &at).or_else(|_| std::fs::copy(file, &at).map(drop))?;
            }
            Some(_) => {}
            None => self.missing.push(format!("{name}: “{of}” is not in the archive")),
        }
        Ok(())
    }

    /// The links, and the times of folders, which each new file changes.
    fn end(mut self) -> Vec<String> {
        let mut links: Vec<_> = std::mem::take(&mut self.links).into_iter().collect();
        links.sort();
        for (name, target) in links {
            let link = Link { path: self.at[&name].clone(), depth: name.matches('/').count(), target: target.into(), attrs: Attrs::default() };
            if let Err(e) = link.make(&Rules { safe_names: true, ..Rules::default() }, false) {
                self.missing.push(format!("{name}: {e}"));
            }
        }
        for (at, time) in self.times.iter().rev() {
            let _ = os::set_folder_time(at, *time);
        }
        self.missing
    }
}

/// “name 2.txt”.
fn numbered(name: &str, n: usize) -> String {
    match name.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() => format!("{stem} {n}.{end}"),
        _ => format!("{name} {n}"),
    }
}

fn after_1970(secs: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

fn zip_time(f: &zip::read::ZipFile<'_, impl Read>) -> Option<SystemTime> {
    let exact = f.extra_data_fields().find_map(|x| match x {
        zip::extra_fields::ExtraField::ExtendedTimestamp(t) => t.mod_time(),
        _ => None,
    });
    match (exact, f.last_modified()) {
        (Some(t), _) => after_1970(t.into()),
        (None, Some(t)) => {
            let local = os::unix_time(t.year().into(), i32::from(t.month()) - 1, t.day().into(), [t.hour().into(), t.minute().into(), t.second().into()]);
            u64::try_from(local).ok().and_then(after_1970)
        }
        _ => None,
    }
}

/// The result is what is not there: links that lead out of the folder, or that
/// this user cannot make.
pub(super) async fn extract(file: &Path, dir: &Path, stem: &str, format: Format, progress: &Arc<Progress>) -> Result<Vec<String>> {
    let (file, dir, stem, p) = (file.to_owned(), dir.to_owned(), stem.to_string(), progress.clone());
    on_a_thread(progress, move |on| {
        let from = Counted { from: File::open(&file)?, progress: p.clone(), on: on.clone() };
        let work = Work::new(&dir)?;
        let top = work.0.join("x");
        std::fs::create_dir(&top)?;
        let mut tree = Tree { top: top.clone(), at: HashMap::new(), used: HashSet::new(), links: HashMap::new(), times: Vec::new(), missing: Vec::new() };
        if format == Format::Zip {
            drop(from);
            unzip(BufReader::new(File::open(&file)?), &mut tree, &p, &on)?;
        } else {
            untar(from, format, &mut tree)?;
        }
        let missing = tree.end();
        // One item keeps its name.
        let mut first = std::fs::read_dir(&top)?.take(2).collect::<std::io::Result<Vec<_>>>()?;
        let (from, name) = match (first.pop(), first.pop()) {
            (None, _) => bail!("the archive is empty"),
            (Some(one), None) => (one.path(), one.file_name().to_string_lossy().into_owned()),
            _ => (top, safe_name(&stem)),
        };
        let folder = from.symlink_metadata()?.is_dir();
        let with = |i| if folder { format!("{name} {i}") } else { numbered(&name, i) };
        let free = std::iter::once(name.clone()).chain((2..).map(with)).map(|n| dir.join(n)).find(|n| n.symlink_metadata().is_err()).context("no free name")?;
        std::fs::rename(from, free)?;
        Ok(missing)
    })
    .await
}

fn unzip(from: BufReader<File>, tree: &mut Tree, p: &Arc<Progress>, on: &Handle) -> Result<()> {
    let mut all = zip::ZipArchive::new(from)?;
    for i in 0..all.len() {
        let f = all.by_index(i);
        if matches!(&f, Err(zip::result::ZipError::UnsupportedArchive(why)) if *why == zip::result::ZipError::PASSWORD_REQUIRED) {
            bail!("The archive needs a password");
        }
        let f = f?;
        let mut name = f.name()?.into_owned();
        // Some programs on Windows write its own separator.
        if f.system() == zip::System::Dos {
            name = name.replace('\\', "/");
        }
        let time = zip_time(&f);
        let (folder, link) = (name.ends_with('/'), f.is_symlink());
        let mut from = Counted { from: f, progress: p.clone(), on: on.clone() };
        if folder {
            tree.folder(&name, time)?;
        } else if link {
            let mut target = String::new();
            from.take(1 << 16).read_to_string(&mut target)?;
            tree.link(&name, target)?;
        } else {
            tree.file(&name, time, &mut from)?;
        }
    }
    Ok(())
}

fn untar(from: Counted<File>, format: Format, tree: &mut Tree) -> Result<()> {
    let from = BufReader::with_capacity(1 << 18, from);
    let from: Box<dyn Read> = match format {
        Format::Gzip => Box::new(flate2::bufread::MultiGzDecoder::new(from)),
        Format::Bzip2 => Box::new(bzip2::bufread::MultiBzDecoder::new(from)),
        Format::Xz => Box::new(lzma_rust2::XzReader::new(from, true)),
        Format::Zstd => Box::new(zstd::Decoder::with_buffer(from)?),
        Format::Tar | Format::Zip => Box::new(from),
    };
    let mut all = tar::Archive::new(from);
    for f in all.entries()? {
        use tar::EntryType as E;
        let mut f = f?;
        let name = String::from_utf8_lossy(&f.path_bytes()).into_owned();
        let time = f.header().mtime().ok().and_then(after_1970);
        let to = f.link_name_bytes().map(|n| String::from_utf8_lossy(&n).into_owned());
        match (f.header().entry_type(), to) {
            (E::Directory, _) => tree.folder(&name, time)?,
            // An old tar tells a folder by its name only.
            (E::Regular, _) if name.ends_with('/') => tree.folder(&name, time)?,
            (E::Regular | E::Continuous | E::GNUSparse, _) => tree.file(&name, time, &mut f)?,
            (E::Symlink, Some(to)) => tree.link(&name, to)?,
            (E::Link, Some(to)) => tree.name_again(&name, &to)?,
            (E::XGlobalHeader, _) => {}
            _ => tree.missing.push(format!("{name}: is no file, folder or link")),
        }
    }
    // The end has the checksum of all.
    std::io::copy(&mut all.into_inner(), &mut std::io::sink())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Format; 6] = [Format::Zip, Format::Gzip, Format::Xz, Format::Zstd, Format::Bzip2, Format::Tar];

    fn list(dir: &Path) -> Vec<String> {
        let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        all.sort();
        all
    }

    #[tokio::test]
    async fn there_and_back() {
        let base = crate::private::new_temp_dir("shellship-here").unwrap();
        let progress = Arc::new(Progress::default());
        std::fs::create_dir_all(base.join("a b/empty")).unwrap();
        std::fs::write(base.join("a b/ü.txt"), "one".repeat(100_000)).unwrap();
        std::fs::write(base.join(format!("a b/{}", "n".repeat(150))), "").unwrap();
        std::fs::write(base.join("-dash"), "3").unwrap();
        let old = after_1970(1_000_000_000).unwrap();
        File::options().write(true).open(base.join("-dash")).unwrap().set_modified(old).unwrap();
        let link = os::make_link(Path::new("ü.txt"), &base.join("a b/link")).is_ok();
        let names = [Path::new("a b"), Path::new("-dash")];
        for format in ALL {
            let file = base.join(format!("x{}", format.ending()));
            assert_eq!(pack(&base, &names, &file, format, &progress).await.unwrap(), Vec::<String>::new(), "{format:?}");
            assert!(pack(&base, &names, &file, format, &progress).await.unwrap_err().to_string().contains("there already"));
            let out = base.join("out");
            std::fs::create_dir(&out).unwrap();
            for _ in 0..2 {
                assert_eq!(extract(&file, &out, "stem", format, &progress).await.unwrap(), Vec::<String>::new(), "{format:?}");
            }
            assert_eq!(list(&out), ["stem", "stem 2"], "{format:?}");
            assert_eq!(list(&out.join("stem")), ["-dash", "a b"], "{format:?}");
            assert_eq!(std::fs::read(out.join("stem/a b/ü.txt")).unwrap().len(), 300_000);
            assert_eq!(list(&out.join("stem/a b")).len(), if link { 4 } else { 3 }, "{format:?}");
            assert_eq!(out.join("stem/-dash").metadata().unwrap().modified().unwrap(), old, "{format:?}");
            if link {
                assert_eq!(std::fs::read_link(out.join("stem/a b/link")).unwrap(), Path::new("ü.txt"));
            }
            // A part of the file is no archive.
            let whole = std::fs::read(&file).unwrap();
            std::fs::write(&file, &whole[..whole.len() / 2]).unwrap();
            assert!(extract(&file, &out, "half", format, &progress).await.is_err(), "{format:?}");
            assert_eq!(list(&out), ["stem", "stem 2"], "{format:?}");
            std::fs::remove_dir_all(&out).unwrap();
        }
        let missing = pack(&base, &[Path::new("-dash"), Path::new("gone")], &base.join("y.zip"), Format::Zip, &progress).await.unwrap();
        assert!(missing.len() == 1 && missing[0].starts_with("gone: "), "{missing:?}");
        progress.cancel();
        let r = pack(&base, &names, &base.join("z.zip"), Format::Zip, &progress).await;
        assert!(crate::transfer::is_cancelled(&r.unwrap_err()));
        assert!(!list(&base).iter().any(|n| n.starts_with(".shellship") || n == "z.zip"));
        std::fs::remove_dir_all(base).unwrap();
    }

    /// Entries: a name, and what a link leads to. “=x” is another name of x.
    fn tar_of(all: &[(&str, Option<&str>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, to) in all {
            let kind = match to {
                None => tar::EntryType::Regular,
                Some(t) if t.starts_with('=') => tar::EntryType::Link,
                Some(_) => tar::EntryType::Symlink,
            };
            let mut h = Packer::header(kind, if to.is_none() { 1 } else { 0 }, 0o644, 1);
            // As they are: the library refuses to write bad ones.
            let old = h.as_old_mut();
            old.name[..name.len()].copy_from_slice(name.as_bytes());
            let to = to.unwrap_or("").trim_start_matches('=');
            old.linkname[..to.len()].copy_from_slice(to.as_bytes());
            h.set_cksum();
            out.extend(h.as_bytes());
            if h.size().unwrap() > 0 {
                out.extend([b'x'; 512]);
            }
        }
        out.extend([0; 1024]);
        out
    }

    #[tokio::test]
    async fn bad_ones() {
        let base = crate::private::new_temp_dir("shellship-here").unwrap();
        let progress = Arc::new(Progress::default());
        let file = base.join("x.tar");
        let (dir, p) = (base.join("out"), &progress);
        std::fs::create_dir(&dir).unwrap();
        let ask = async |all: &[(&str, Option<&str>)]| {
            std::fs::write(&file, tar_of(all)).unwrap();
            extract(&file, &dir, "stem", Format::Tar, p).await.map_err(|e| e.to_string())
        };
        for bad in ["/etc/x", "../x", "a/../../x", "a/.."] {
            assert!(ask(&[("ok", None), (bad, None)]).await.unwrap_err().contains("out of the folder"), "{bad}");
        }
        assert!(ask(&[("a", Some("/etc")), ("a/x", None)]).await.unwrap_err().contains("through a link"));
        assert!(ask(&[("a", Some("/etc")), ("./a", None)]).await.unwrap_err().contains("second time"));
        assert!(ask(&[("a", None), ("a", Some("/etc"))]).await.unwrap_err().contains("second time"));
        assert!(ask(&[("a", Some("=../b"))]).await.unwrap_err().contains("out of the folder"));
        assert!(ask(&[]).await.unwrap_err().contains("empty"));
        assert_eq!(list(&dir), Vec::<String>::new());

        // Links out of the folder are left out, and names that Windows does not know become others.
        let missing = ask(&[("d/a:b", None), ("d/A:B", None), ("d/a\\..\\c", None), ("d/out", Some("../../x")), ("d/again", Some("=d/a:b"))]).await.unwrap();
        assert!(missing.len() == 1 && missing[0].starts_with("d/out: "), "{missing:?}");
        assert_eq!(list(&dir), ["d"]);
        assert_eq!(list(&dir.join("d")), ["A%3AB 2", "a%3Ab", "a%5C..%5Cc", "again"]);
        std::fs::remove_dir_all(base).unwrap();
    }
}
