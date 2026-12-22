//! Searching a folder and everything in it, by name, size, time and text.
//!
//! A server with a shell does it itself (`find`, `grep`). On any other the
//! folders are listed over SFTP, and to look for a text the files are read.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use memchr::memmem::Finder;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::rules::{class, wild};
use crate::sftp::Session;
use crate::ssh::Master;
use crate::transfer::{Cancelled, Progress, join_remote};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum What {
    #[default]
    All,
    Files,
    Folders,
}

#[derive(Clone, Debug, Default)]
pub struct Query {
    /// `*.log; notes`: any of these. Without `*` and `?` a part of the name is
    /// enough. Large and small letters are the same. See [`Query::with_names`].
    pub names: Vec<Vec<char>>,
    pub what: What,
    /// From and to, both included.
    pub size: (Option<u64>, Option<u64>),
    pub time: (Option<i64>, Option<i64>),
    /// Only files with this text in them.
    pub text: String,
    /// Large and small ASCII letters are the same in the text.
    pub any_case: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: Option<i64>,
}

impl Query {
    pub fn with_names(mut self, text: &str) -> Query {
        self.names = text
            .split(';')
            .map(|n| n.trim().to_lowercase())
            .filter(|n| !n.is_empty())
            .map(|n| if n.contains(['*', '?']) { n.chars().collect() } else { format!("*{}*", n.replace('[', "[[]")).chars().collect() })
            .collect();
        self
    }

    fn name_fits(&self, name: &str) -> bool {
        let name: Vec<char> = name.to_lowercase().chars().collect();
        self.names.is_empty() || self.names.iter().any(|p| wild(p, &name))
    }

    fn fits(&self, f: &Found) -> bool {
        let within = |v: i64, (from, to): (Option<i64>, Option<i64>)| from.is_none_or(|f| v >= f) && to.is_none_or(|t| v <= t);
        let kind = match self.what {
            What::All => self.text.is_empty() || !f.is_dir,
            What::Files => !f.is_dir,
            What::Folders => f.is_dir && self.text.is_empty(),
        };
        let by_size = self.size == (None, None) || !f.is_dir && self.size.0.is_none_or(|s| f.size >= s) && self.size.1.is_none_or(|s| f.size <= s);
        let by_time = self.time == (None, None) || f.mtime.is_some_and(|t| within(t, self.time));
        kind && by_size && by_time && self.name_fits(f.path.rsplit('/').next().unwrap_or_default())
    }

    /// The tests of `find` that leave out most of the rest.
    fn tests(&self) -> String {
        let mut out = String::new();
        if !self.hidden {
            out.push_str("-name '.?*' -prune -o ");
        }
        match self.what {
            _ if !self.text.is_empty() => out.push_str("-type f "),
            What::Files => out.push_str("! -type d "),
            What::Folders => out.push_str("-type d "),
            What::All => {}
        }
        if !self.names.is_empty() {
            // In the C locale it knows only the letters of ASCII. A set of letters is left to us.
            let word = |p: &Vec<char>| {
                let (mut out, mut at) = (String::new(), 0);
                while let Some(&c) = p.get(at) {
                    out.push(if c.is_ascii() && !"[]\\".contains(c) && !c.is_ascii_control() { c } else { '*' });
                    at += class(&p[at..]).map_or(1, |(len, ..)| len);
                }
                out
            };
            let tests: Vec<String> = self.names.iter().map(|p| format!("-iname {}", crate::ssh::shell_quote(&word(p)))).collect();
            out.push_str(&format!("\\( {} \\) ", tests.join(" -o ")));
        }
        if let Some(n) = self.size.0.filter(|n| *n > 0) {
            out.push_str(&format!("-size +{}c ", n - 1));
        }
        out
    }

    fn needle(&self) -> Needle {
        let text = if self.any_case { self.text.to_ascii_lowercase() } else { self.text.clone() };
        Needle { len: text.len(), find: Finder::new(text.as_bytes()).into_owned(), any_case: self.any_case, rest: Vec::new() }
    }
}

/// Looks for the text in what comes piece by piece.
#[derive(Clone)]
struct Needle {
    find: Finder<'static>,
    len: usize,
    any_case: bool,
    rest: Vec<u8>,
}

impl Needle {
    fn is_in(&mut self, data: &[u8]) -> bool {
        let at = self.rest.len();
        self.rest.extend_from_slice(data);
        if self.any_case {
            self.rest[at..].make_ascii_lowercase();
        }
        let found = self.find.find(&self.rest).is_some();
        let keep = self.rest.len().min(self.len.saturating_sub(1));
        self.rest.drain(..self.rest.len() - keep);
        found
    }
}

// ---- on this computer ------------------------------------------------------------------

/// Search `root`; `each` gets what is found. It blocks. The result is the
/// number of folders and files that could not be read.
pub fn local(root: &Path, q: &Query, progress: &Progress, mut each: impl FnMut(Found)) -> Result<u64> {
    let mut unread = 0;
    let mut folders = vec![root.to_path_buf()];
    while let Some(dir) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            unread += 1;
            continue;
        };
        for e in entries.flatten() {
            if progress.is_cancelled() {
                return Err(Cancelled.into());
            }
            let name = e.file_name();
            if !q.hidden && name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            // Not what a link leads to.
            let Ok(meta) = e.metadata() else {
                unread += 1;
                continue;
            };
            if meta.is_dir() {
                folders.push(e.path());
            }
            let mtime = meta.modified().ok().map(|t| t.duration_since(std::time::UNIX_EPOCH).map_or_else(|e| -(e.duration().as_secs() as i64), |d| d.as_secs() as i64));
            let found = Found { path: e.path().to_string_lossy().into_owned(), is_dir: meta.is_dir(), size: if meta.is_file() { meta.len() } else { 0 }, mtime };
            if !q.fits(&found) {
                continue;
            }
            if !q.text.is_empty() {
                if !meta.is_file() {
                    continue;
                }
                match has_text(&e.path(), q.needle(), progress) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(e) if crate::transfer::is_cancelled(&e) => return Err(e),
                    Err(_) => {
                        unread += 1;
                        continue;
                    }
                }
            }
            each(found);
        }
    }
    Ok(unread)
}

fn has_text(path: &Path, mut needle: Needle, progress: &Progress) -> Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0; 256 << 10];
    loop {
        if progress.is_cancelled() {
            return Err(Cancelled.into());
        }
        match file.read(&mut buf)? {
            0 => return Ok(false),
            n if needle.is_in(&buf[..n]) => return Ok(true),
            _ => {}
        }
    }
}

// ---- on a server -------------------------------------------------------------------------

/// The same on a server. `reading` is called when files have to be read from
/// there to look for the text.
pub async fn remote(m: &Master, s: &Session, root: &str, q: &Query, progress: &Arc<Progress>, mut each: impl FnMut(Found), reading: impl FnOnce()) -> Result<u64> {
    let id = format!("{:016x}", rand::random::<u64>());
    let mut answers = Answers { id: &id, root: root.trim_end_matches('/'), open: None, unread: 0, none: false };
    let grep = !q.text.is_empty();
    let mut files = Vec::new();
    let mut take = |f: Found| if q.fits(&f) { if grep { files.push(f) } else { each(f) } };
    let mut script = b"p=".to_vec();
    if !answers.root.is_empty() {
        script.extend(m.quote(answers.root));
    }
    script.extend(format!("/.\n{}", listing(&id, &q.tests())).bytes());
    let not_run = crate::shell::run_lines(m, &script, progress, |l| answers.line(l, &mut take)).await?;
    answers.end(&mut take);
    let mut unread = answers.unread;
    if not_run.is_some() || answers.none {
        return walk(s, root, q, progress, each, reading).await;
    }
    if !grep {
        return Ok(unread);
    }
    let paths: Vec<(usize, &str)> = files.iter().enumerate().map(|(i, f)| (i, f.path.as_str())).collect();
    // Several files in one command, which says their names. A line break in a name would be lost there.
    let (lines, plain): (Vec<_>, Vec<_>) = paths.iter().copied().partition(|(_, p)| p.contains(['\n', '\r']) || p.trim_end() != *p);
    let mut place: std::collections::HashMap<&str, usize> = plain.iter().map(|(i, p)| (*p, *i)).collect();
    let option = if q.any_case { "-i" } else { "" };
    let mut hits = Vec::new();
    for some in crate::shell::chunks(&plain, |p| p.1.len()) {
        let mut script = format!("{{ n=$( {{ grep -lF {option} -e ").into_bytes();
        script.extend(crate::shell::quote_text(&m.encode(&q.text)));
        script.extend(m.command_on(" --", &some.iter().map(|p| p.1).collect::<Vec<_>>()));
        script.extend(format!(" >&3; }} 2>&1 | wc -l); }} 3>&1\necho \"{id} ! $n\"\n").bytes());
        let ran = crate::shell::run_lines(m, &script, progress, |l| {
            if let Some(n) = l.strip_prefix(&id).and_then(|l| l.strip_prefix(" ! ")) {
                unread += n.trim().parse::<u64>().unwrap_or(0);
            } else if let Some(i) = place.remove(l) {
                hits.push(i);
            }
        });
        if let Some(why) = ran.await? {
            return Err(why);
        }
        hits.drain(..).for_each(|i| each(files[i].clone()));
    }
    for some in crate::shell::chunks(&lines, |p| p.1.len()) {
        let mut script = b"t=".to_vec();
        script.extend(crate::shell::quote_text(&m.encode(&q.text)));
        for (i, p) in some {
            script.extend(format!("\ngrep -qF {option} -e \"$t\" -- ").bytes());
            script.extend(m.quote(p));
            script.extend(format!(" 2>/dev/null && echo \"{id} {i}\"").bytes());
        }
        script.extend(b"\n:\n");
        let ran = crate::shell::run_lines(m, &script, progress, |l| {
            if let Some(i) = l.strip_prefix(&id).and_then(|l| l.trim().parse::<usize>().ok()).filter(|i| *i < files.len()) {
                hits.push(i);
            }
        });
        if let Some(why) = ran.await? {
            return Err(why);
        }
        hits.drain(..).for_each(|i| each(files[i].clone()));
    }
    Ok(unread)
}

/// Commands that print a line for each item under `$p` (which ends with `/.`):
/// the kind or mode, size, time and path. A path can have line breaks in it, so
/// that the lines begin with `id`. The number of what could not be read is last.
fn listing(id: &str, tests: &str) -> String {
    format!(
        "if find / -prune -printf '' >/dev/null 2>&1; then f() {{ find \"$p\" {tests}-printf '{id} %y %s %T@ %p/\\n'; }}\n\
         elif stat -c %f / >/dev/null 2>&1; then f() {{ find \"$p\" {tests}-exec stat -c '{id} x%f %s %Y %n/' {{}} +; }}\n\
         elif stat -f %Xp / >/dev/null 2>&1; then f() {{ find \"$p\" {tests}-exec stat -f '{id} x%Xp %z %m %N/' {{}} +; }}\n\
         else f() {{ echo '{id} none' >&3; }}; fi\n\
         command -v find >/dev/null 2>&1 || f() {{ echo '{id} none' >&3; }}\n\
         {{ n=$(f 2>&1 >&3 | wc -l); }} 3>&1\necho \"{id} ! $n\"\n"
    )
}

struct Answers<'a> {
    id: &'a str,
    root: &'a str,
    /// The text of the item that the last lines are about.
    open: Option<String>,
    unread: u64,
    none: bool,
}

impl Answers<'_> {
    fn line(&mut self, line: &str, take: &mut impl FnMut(Found)) {
        match line.strip_prefix(self.id).and_then(|l| l.strip_prefix(' ')) {
            None => {
                if let Some(o) = &mut self.open {
                    o.push('\n');
                    o.push_str(line);
                }
            }
            Some(rest) => {
                self.end(take);
                if rest == "none" {
                    self.none = true;
                } else if let Some(n) = rest.strip_prefix("! ") {
                    self.unread += n.trim().parse::<u64>().unwrap_or(0);
                } else {
                    self.open = Some(rest.into());
                }
            }
        }
    }

    fn end(&mut self, take: &mut impl FnMut(Found)) {
        if let Some(f) = self.open.take().and_then(|t| self.item(&t)) {
            take(f);
        }
    }

    fn item(&self, text: &str) -> Option<Found> {
        let mut parts = text.splitn(4, ' ');
        let (kind, size, time, path) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let (is_dir, is_file) = match kind.strip_prefix('x') {
            Some(mode) => {
                let kind = u32::from_str_radix(mode, 16).ok()? & 0o170000;
                (kind == 0o040000, kind == 0o100000)
            }
            None => (kind == "d", kind == "f"),
        };
        // The folder itself is no result.
        let name = path.strip_suffix('/')?.strip_prefix(self.root)?.strip_prefix("/./")?;
        let mtime = time.split('.').next().and_then(|t| t.parse().ok());
        Some(Found { path: format!("{}/{name}", self.root), is_dir, size: if is_file { size.parse().ok()? } else { 0 }, mtime })
    }
}

/// Over SFTP: folder by folder.
async fn walk(s: &Session, root: &str, q: &Query, progress: &Arc<Progress>, mut each: impl FnMut(Found), reading: impl FnOnce()) -> Result<u64> {
    let slots = Arc::new(Semaphore::new(32));
    let mut unread = 0;
    let mut listing = JoinSet::new();
    let list = |listing: &mut JoinSet<_>, dir: String| {
        let (s, slots) = (s.clone(), slots.clone());
        listing.spawn(async move {
            let _slot = slots.acquire_owned().await;
            let entries = s.read_dir(&dir).await;
            (dir, entries)
        });
    };
    list(&mut listing, root.to_string());
    let mut files = Vec::new();
    while let Some(r) = listing.join_next().await {
        progress.gate().await?;
        let (dir, entries) = r?;
        let entries = match entries {
            Ok(e) => e,
            Err(e) if s.is_closed() || dir == root => return Err(e),
            Err(_) => {
                unread += 1;
                continue;
            }
        };
        for e in entries {
            if !q.hidden && e.name.starts_with('.') {
                continue;
            }
            let path = join_remote(&dir, Path::new(&e.name));
            if e.attrs.is_dir() {
                list(&mut listing, path.clone());
            }
            let f = Found { path, is_dir: e.attrs.is_dir(), size: if e.attrs.is_file() { e.attrs.size.unwrap_or(0) } else { 0 }, mtime: e.attrs.mtime.map(i64::from) };
            if !q.fits(&f) {
                continue;
            }
            if q.text.is_empty() {
                each(f);
            } else if e.attrs.is_file() {
                files.push(f);
            }
        }
    }
    if files.is_empty() {
        return Ok(unread);
    }
    reading();
    let slots = Arc::new(Semaphore::new(8));
    let mut tasks = JoinSet::new();
    for f in files {
        let (s, slots, progress, mut needle) = (s.clone(), slots.clone(), progress.clone(), q.needle());
        tasks.spawn(async move {
            let _slot = slots.acquire_owned().await;
            let mut has = false;
            let r = crate::sums::read_all(&s, &f.path, &progress, |data| {
                has = needle.is_in(data);
                !has
            });
            r.await.map(|()| has.then_some(f))
        });
    }
    while let Some(r) = tasks.join_next().await {
        match r? {
            Ok(Some(f)) => each(f),
            Ok(None) => {}
            Err(e) if s.is_closed() || progress.is_cancelled() => return Err(e),
            Err(_) => unread += 1,
        }
    }
    Ok(unread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_fits() {
        let f = |path: &str, size| Found { path: path.into(), is_dir: false, size, mtime: Some(100) };
        let q = Query::default().with_names("*.LOG; ÜBER");
        assert!(q.fits(&f("/a/x.log", 1)) && q.fits(&f("/a/das über alles", 1)) && !q.fits(&f("/x.log/b", 1)));
        assert_eq!(q.tests(), "-name '.?*' -prune -o \\( -iname '*.log' -o -iname '**ber*' \\) ");
        let q = Query::default().with_names("a[bc]?; x[1]");
        assert!(q.fits(&f("/abx", 1)) && !q.fits(&f("/adx", 1)) && q.fits(&f("/my x[1].txt", 1)) && !q.fits(&f("/x1", 1)));
        assert_eq!(q.tests(), "-name '.?*' -prune -o \\( -iname 'a*?' -o -iname '*x*1**' \\) ");
        let q = Query { size: (Some(10), Some(20)), time: (Some(100), None), ..Query::default() };
        assert!(q.fits(&f("/a", 10)) && q.fits(&f("/a", 20)) && !q.fits(&f("/a", 21)) && !q.fits(&Found { mtime: Some(99), ..f("/a", 15) }));
        assert!(!q.fits(&Found { is_dir: true, ..f("/a", 15) }));
        assert!(q.tests().contains("-size +9c"));
    }

    #[test]
    fn text_in_pieces() {
        let q = Query { text: "Needle".into(), any_case: true, ..Query::default() };
        let mut n = q.needle();
        assert!(!n.is_in(b"xx nee") && n.is_in(b"DLE xx"));
        let mut n = Query { any_case: false, ..q }.needle();
        assert!(!n.is_in(b"needle ") && !n.is_in(b"Needl") && n.is_in(b"e"));
    }

    #[test]
    fn names_with_line_breaks() {
        let mut found = Vec::new();
        let mut a = Answers { id: "ID", root: "/r", open: None, unread: 0, none: false };
        for l in ["ID d 1 5.5 /r/./", "ID f 12 5.5 /r/./a", "b /", "ID xa1ff 3 7 /r/./s/link/", "ID ! 2"] {
            a.line(l, &mut |f| found.push(f));
        }
        assert_eq!(found.iter().map(|f| (f.path.as_str(), f.size, f.mtime)).collect::<Vec<_>>(), [("/r/a\nb ", 12, Some(5)), ("/r/s/link", 0, Some(7))]);
        assert_eq!(a.unread, 2);
    }
}
