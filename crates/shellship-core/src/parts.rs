//! What is there of a transfer that broke off, so that the next one goes on
//! from it.
//!
//! Each unfinished transfer of a large file has a record in
//! `$XDG_STATE_HOME/shellship/parts`: which source (with its size and time), the
//! temporary file, and which bytes of it are safe on the disk. The record is
//! locked while a transfer uses it and removed when the file is complete.

use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Smaller files start again. A slow link needs seconds for one of this size.
pub(crate) const MIN_SIZE: u64 = 4 << 20;
/// A record is written after this many new bytes, or this much time.
const STEP: u64 = 64 << 20;
const PERIOD: Duration = Duration::from_secs(10);
/// Nobody goes on with a transfer after this time.
const FORGET: Duration = Duration::from_secs(30 * 24 * 3600);

/// Parts of a file: sorted, apart from each other, none empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Ranges(Vec<(u64, u64)>);

impl Ranges {
    pub const fn none() -> Ranges {
        Ranges(Vec::new())
    }

    pub fn add(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        // Those that touch the new one become a part of it.
        let from = self.0.partition_point(|r| r.1 < start);
        let to = self.0.partition_point(|r| r.0 <= end);
        let (mut start, mut end) = (start, end);
        if from < to {
            start = start.min(self.0[from].0);
            end = end.max(self.0[to - 1].1);
        }
        self.0.splice(from..to, [(start, end)]);
    }

    /// What is not there of a file of this size.
    pub fn missing(&self, size: u64) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut at = 0;
        for &(start, end) in self.0.iter().chain([&(size, size)]) {
            if at < start.min(size) {
                out.push((at, start.min(size)));
            }
            at = at.max(end);
        }
        out
    }

    /// The parts that the other one does not have.
    pub fn without(&self, other: &Ranges) -> Ranges {
        let mut out = Ranges::none();
        for (start, end) in other.missing(self.end()) {
            for (a, b) in self.iter() {
                out.add(a.max(start), b.min(end));
            }
        }
        out
    }

    pub fn total(&self) -> u64 {
        self.0.iter().map(|r| r.1 - r.0).sum()
    }

    pub fn end(&self) -> u64 {
        self.0.last().map_or(0, |r| r.1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.0.iter().copied()
    }

    fn text(&self) -> String {
        self.0.iter().map(|(a, b)| format!("{a}-{b}")).collect::<Vec<_>>().join(" ")
    }

    fn parse(text: &str) -> Option<Ranges> {
        let mut r = Ranges::default();
        for w in text.split_whitespace() {
            let (a, b) = w.split_once('-')?;
            r.add(a.parse().ok()?, b.parse().ok()?);
        }
        Some(r)
    }
}

/// The state of the source when the transfer began.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Source {
    pub size: u64,
    /// Seconds and nanoseconds.
    pub mtime: (i64, u32),
}

/// What an earlier transfer left.
#[derive(Debug, PartialEq)]
pub(crate) enum Left {
    Nothing,
    /// A temporary file, and what is in it. `sent`: also these, when the
    /// server still has them (it may have restarted since).
    Part { temp: String, done: Ranges, sent: Ranges },
    /// The source has changed: the temporary file is of no use.
    Stale { temp: String },
}

struct State {
    done: Ranges,
    saved: u64,
    /// What was there when this transfer began.
    first: u64,
    last: Instant,
    saving: bool,
    /// Another transfer may have the file now.
    closed: bool,
}

pub(crate) struct Record {
    path: PathBuf,
    file: Mutex<File>,
    header: String,
    state: Mutex<State>,
}

fn folder() -> Option<PathBuf> {
    if let Some(d) = crate::private::portable_dir() {
        return Some(d.join("parts"));
    }
    Some(crate::os::state_dir()).filter(|d| d.is_absolute()).map(|d| d.join("shellship").join("parts"))
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => if chars.next() == Some('n') { '\n' } else { '\\' },
            c => c,
        });
    }
    out
}

/// The temporary file and the last complete list of parts, when the record is about this source.
fn parse(text: &str, header: &str, key: &str) -> Left {
    let key = format!("{}\n", escape(key));
    let Some(rest) = text.strip_prefix(&key) else { return Left::Nothing };
    let same = text.starts_with(header);
    let mut temp = None;
    let (mut done, mut sent) = (Ranges::default(), Ranges::default());
    // A line without its end was not written completely.
    for line in rest.split_inclusive('\n').filter_map(|l| l.strip_suffix('\n')) {
        if let Some(t) = line.strip_prefix("temp ") {
            temp = Some(unescape(t));
            (done, sent) = Default::default();
        } else if let Some(r) = line.strip_prefix("done ").and_then(Ranges::parse) {
            done = r;
        } else if let Some(r) = line.strip_prefix("sent ").and_then(Ranges::parse) {
            sent = r;
        }
    }
    match temp {
        Some(temp) if same => Left::Part { temp, done, sent },
        Some(temp) => Left::Stale { temp },
        None => Left::Nothing,
    }
}

impl Record {
    /// The record of the transfer that `key` names. None when there can't be
    /// one, or while another transfer has it.
    pub fn open(key: &str, source: Source) -> Option<(Record, Left)> {
        Record::open_in(&folder()?, key, source)
    }

    fn open_in(dir: &Path, key: &str, source: Source) -> Option<(Record, Left)> {
        crate::private::make_dir(dir).ok()?;
        forget_old(dir);
        let mut h = std::hash::DefaultHasher::new();
        key.hash(&mut h);
        let path = dir.join(format!("{:016x}", h.finish()));
        let mut file = crate::os::create(&path, crate::os::How::Keep, 0o600).ok()?;
        file.try_lock().ok()?;
        let mut text = String::new();
        // What is not text is not ours.
        let _ = file.read_to_string(&mut text);
        let header = format!("{}\nsource {} {}.{}\n", escape(key), source.size, source.mtime.0, source.mtime.1);
        let left = parse(&text, &header, key);
        let state = State { done: Ranges::default(), saved: 0, first: 0, last: Instant::now(), saving: false, closed: false };
        Some((Record { path, file: Mutex::new(file), header, state: Mutex::new(state) }, left))
    }

    /// The transfer writes to `temp`, which has these parts already.
    pub fn start(&self, temp: &str, done: Ranges) -> std::io::Result<()> {
        let mut s = self.state.lock().unwrap();
        s.saved = done.total();
        s.first = s.saved;
        s.last = Instant::now();
        let mut f = self.file.lock().unwrap();
        f.set_len(0)?;
        f.rewind()?;
        f.write_all(format!("{}temp {}\ndone {}\n", self.header, escape(temp), done.text()).as_bytes())?;
        s.done = done;
        Ok(())
    }

    /// These bytes are written.
    pub fn add(&self, at: u64, len: u64) {
        self.state.lock().unwrap().done.add(at, at + len);
    }

    /// What to make safe and then [`Record::save`], when it is time for that.
    pub fn due(&self) -> Option<Ranges> {
        let mut s = self.state.lock().unwrap();
        let new = s.done.total().saturating_sub(s.saved);
        if s.saving || !(new >= STEP || (new >= 1 << 20 && s.last.elapsed() >= PERIOD)) {
            return None;
        }
        s.saving = true;
        Some(s.done.clone())
    }

    pub fn done(&self) -> Ranges {
        self.state.lock().unwrap().done.clone()
    }

    /// These parts are safe on the disk.
    pub fn save(&self, done: &Ranges) {
        let mut s = self.state.lock().unwrap();
        s.saving = false;
        s.last = Instant::now();
        if !s.closed && done.total() > s.saved && self.file.lock().unwrap().write_all(format!("done {}\n", done.text()).as_bytes()).is_ok() {
            s.saved = done.total();
        }
    }

    /// The server has acknowledged all that is done. Whether it is on its disk is not known.
    pub fn save_sent(&self) {
        let s = self.state.lock().unwrap();
        if !s.closed && s.done.total() > s.saved {
            let _ = self.file.lock().unwrap().write_all(format!("sent {}\n", s.done.text()).as_bytes());
        }
    }

    /// The next transfer has less to do than this one had.
    pub fn has_gained(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.saved > s.first
    }

    /// Nothing is left to go on with.
    pub fn remove(&self) {
        let mut s = self.state.lock().unwrap();
        if !std::mem::replace(&mut s.closed, true) {
            // Windows may keep it until all have closed it.
            let _ = self.file.lock().unwrap().set_len(0);
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// This transfer has ended; the next one may have the record, also while
    /// something still holds this.
    pub fn close(&self) {
        self.state.lock().unwrap().closed = true;
        // Closing the file is not enough: a program that is being started has it
        // open too for a moment.
        let _ = self.file.lock().unwrap().unlock();
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        self.close();
    }
}

/// Remove records that nobody came back for. Once in a program's run.
fn forget_old(dir: &Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > FORGET));
            if old && File::open(e.path()).is_ok_and(|f| f.try_lock().is_ok()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let mut r = Ranges::default();
        assert_eq!(r.missing(10), [(0, 10)]);
        for (a, b) in [(5, 7), (0, 2), (9, 9), (12, 14), (7, 8), (1, 3)] {
            r.add(a, b);
        }
        assert_eq!(r, Ranges(vec![(0, 3), (5, 8), (12, 14)]));
        assert_eq!((r.total(), r.end()), (8, 14));
        assert_eq!(r.missing(20), [(3, 5), (8, 12), (14, 20)]);
        assert_eq!(r.missing(6), [(3, 5)]);
        assert_eq!(Ranges::parse(&r.text()), Some(r.clone()));
        r.add(2, 13);
        assert_eq!(r, Ranges(vec![(0, 14)]));
        assert!(r.missing(14).is_empty() && Ranges::default().missing(0).is_empty());
        assert!(Ranges::parse("1-x").is_none() && Ranges::parse("5-1") == Some(Ranges::default()));
    }

    #[test]
    fn records() {
        let dir = crate::private::new_temp_dir("shellship-parts").unwrap();
        let source = Source { size: 1 << 30, mtime: (7, 5) };
        let part = |temp: &str, ranges: &[(u64, u64)]| Left::Part { temp: temp.into(), done: Ranges(ranges.to_vec()), sent: Ranges::none() };
        let (r, left) = Record::open_in(&dir, "up\nbox:/a", source).unwrap();
        assert_eq!(left, Left::Nothing);
        r.start("/tmp/new\nline\\n", Ranges::default()).unwrap();
        assert!(Record::open_in(&dir, "up\nbox:/a", source).is_none(), "in use");
        r.add(0, 10);
        assert!(r.due().is_none(), "too little");
        r.add(10, STEP);
        let now = r.due().unwrap();
        r.add(STEP * 2, STEP);
        assert!(r.due().is_none(), "one at a time");
        r.save(&now);
        let more = r.due().unwrap();
        r.close();
        r.save(&more);
        // Only what was saved counts.
        let (r, left) = Record::open_in(&dir, "up\nbox:/a", source).unwrap();
        assert_eq!(left, part("/tmp/new\nline\\n", &[(0, STEP + 10)]));
        r.start("/tmp/x", Ranges(vec![(0, 5)])).unwrap();
        r.file.lock().unwrap().write_all(b"done 0-9").unwrap();
        drop(r);
        let (r, left) = Record::open_in(&dir, "up\nbox:/a", source).unwrap();
        assert_eq!(left, part("/tmp/x", &[(0, 5)]), "a line that was cut");
        drop(r);
        let (r, left) = Record::open_in(&dir, "up\nbox:/a", Source { mtime: (7, 6), ..source }).unwrap();
        assert_eq!(left, Left::Stale { temp: "/tmp/x".into() });
        r.remove();
        drop(r);
        assert_eq!(Record::open_in(&dir, "up\nbox:/a", source).unwrap().1, Left::Nothing);
        // Another transfer with the same number.
        assert_eq!(parse("other\nsource 1 2.3\ntemp /x\n", "k\nsource 1 2.3\n", "k"), Left::Nothing);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn acknowledged_parts() {
        let dir = crate::private::new_temp_dir("shellship-parts").unwrap();
        let source = Source { size: 100, mtime: (7, 5) };
        let (r, _) = Record::open_in(&dir, "k", source).unwrap();
        r.start("/t", Ranges::default()).unwrap();
        r.add(0, 10);
        r.save(&r.done());
        assert!(r.has_gained());
        r.add(20, 10);
        r.save_sent();
        drop(r);
        let (r, left) = Record::open_in(&dir, "k", source).unwrap();
        let Left::Part { done, sent, .. } = left else { panic!("{left:?}") };
        assert_eq!((&done, &sent), (&Ranges(vec![(0, 10)]), &Ranges(vec![(0, 10), (20, 30)])));
        assert_eq!(sent.without(&done), Ranges(vec![(20, 30)]));
        // What was there before is no progress.
        r.start("/t", sent).unwrap();
        r.save(&r.done());
        assert!(!r.has_gained());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn damaged_records() {
        let samples = vec![b"k\nsource 1 2.3\ntemp /x\ndone 0-5 7-9\n".to_vec()];
        crate::noise::damaged(&samples, 50_000, |d| {
            parse(&String::from_utf8_lossy(d), "k\nsource 1 2.3\n", "k");
        });
    }
}
