//! Copies from one folder of a server to another, which stay on the server.
//!
//! Where it runs commands, `cp` copies: it keeps owners, access lists and holes
//! in files, and shares the blocks where the file system can. Accounts without
//! commands copy with the SFTP extension `copy-data`. As with other transfers,
//! a file gets its name when it is complete.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Context, Result, bail};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::place::{SUFFIX, TempName};
use crate::rules::Replace;
use crate::sftp::proto::SSH_FXF_READ;
use crate::sftp::{Attrs, Session, expect_ok};
use crate::transfer::{Cancelled, Old, Options, Pool, Progress, TreeStats, Upload, beside, is_not_found, remote_child, split_remote, tally};

/// Files up to this size are copied together, and larger ones in pieces of it.
const PIECE: u64 = 64 << 20;
/// At most so much in one script: a pause waits for its end.
const PER_SCRIPT: (usize, u64) = (2000, 256 << 20);

struct Folder {
    /// From the one that is copied; its own is empty.
    rel: String,
    from: String,
    to: String,
    attrs: Attrs,
    /// It is not there yet.
    new: bool,
}

struct Item {
    from: String,
    to: String,
    attrs: Attrs,
    old: Option<Old>,
}

impl Item {
    fn size(&self) -> u64 {
        if self.attrs.is_file() { self.attrs.size.unwrap_or(0) } else { 0 }
    }

    /// With others of its folder in one command.
    fn goes_together(&self) -> bool {
        self.old.is_none() && self.size() <= PIECE && split_remote(&self.from).1 == split_remote(&self.to).1
    }

    fn done(&self, o: &Options, progress: &Progress) {
        progress.keep();
        progress.files.fetch_add(1, Ordering::Relaxed);
        if let Some(done) = o.finished.as_ref().filter(|_| self.attrs.is_file()) {
            done.add(Path::new(&self.from), self.size(), self.attrs.mtime, Path::new(&self.to));
        }
    }
}

/// What there is to copy.
#[derive(Default)]
struct Plan {
    /// Each after the one it is in.
    folders: Vec<Folder>,
    files: Vec<Item>,
    stats: TreeStats,
}

/// Copy the file, link or folder `from` to `to`; the content of a folder goes
/// into the one that is there. None: this server can't, and nothing was changed.
pub async fn copy(pool: &Pool, from: &str, to: &str, o: &Options, progress: &Arc<Progress>) -> Result<Option<TreeStats>> {
    progress.gate().await?;
    if from == to {
        bail!("{from}: the same file");
    }
    let mut plan = plan(pool, from, to, o, progress).await?;
    if with_commands(pool, &mut plan, from, to, o, progress).await? {
        return Ok(Some(plan.stats));
    }
    if pool.session(0).has_extension("copy-data") {
        with_extension(pool, &mut plan, o, progress).await?;
        return Ok(Some(plan.stats));
    }
    Ok(None)
}

async fn plan(pool: &Pool, from: &str, to: &str, o: &Options, progress: &Progress) -> Result<Plan> {
    let mut plan = Plan::default();
    let s = pool.session(0);
    let attrs = s.lstat(from).await?;
    if !attrs.is_dir() {
        let old = match s.lstat(to).await {
            Ok(_) => Old::find(s, pool, to).await?,
            Err(e) if is_not_found(&e) => None,
            Err(e) => return Err(e),
        };
        plan.add(Item { from: from.into(), to: to.into(), attrs, old }, o, progress);
        return Ok(plan);
    }
    // Both folders of each pair are listed together.
    let mut listing = JoinSet::new();
    let slots = Arc::new(Semaphore::new(o.files.max(1)));
    let list = |listing: &mut JoinSet<_>, folder: Folder| {
        let (s, slots) = (pool.any().clone(), slots.clone());
        listing.spawn(async move {
            let _slot = slots.acquire_owned().await;
            let there = async { if folder.new { None } else { s.read_dir(&folder.to).await.ok() } };
            let (here, there) = tokio::join!(s.read_dir(&folder.from), there);
            (folder, here, there)
        });
    };
    let new = match s.lstat(to).await {
        Ok(_) => false,
        Err(e) if is_not_found(&e) => true,
        Err(e) => return Err(e),
    };
    list(&mut listing, Folder { rel: String::new(), from: from.into(), to: to.into(), attrs, new });
    while let Some(r) = listing.join_next().await {
        progress.gate().await?;
        let (folder, here, there) = r?;
        if pool.is_closed() {
            here?;
            return Err(crate::sftp::why_ended("connection closed".into()));
        }
        let mut old: HashMap<String, Old> = there.into_iter().flatten().map(|e| (e.name.clone(), Old::listed(&e))).collect();
        match here {
            Ok(entries) => {
                for e in entries {
                    let rel = if folder.rel.is_empty() { e.name.clone() } else { format!("{}/{}", folder.rel, e.name) };
                    if o.rules.leaves_out_text(&rel, e.attrs.is_dir()) {
                        continue;
                    }
                    let (from, to) = (remote_child(&folder.from, &e.name), remote_child(&folder.to, &e.name));
                    let old = old.remove(&e.name);
                    if e.attrs.is_dir() {
                        plan.stats.dirs += 1;
                        list(&mut listing, Folder { rel, from, to, attrs: e.attrs, new: !old.is_some_and(|o| o.attrs.is_dir() || o.attrs.is_symlink()) });
                    } else {
                        plan.add(Item { from, to, attrs: e.attrs, old }, o, progress);
                    }
                }
            }
            Err(e) => plan.stats.errors.push(format!("{}: {e:#}", folder.from)),
        }
        plan.folders.push(folder);
    }
    if !o.rules.empty_folders {
        let used: HashSet<&str> = plan.files.iter().flat_map(|f| std::iter::successors(Some(split_remote(&f.to).0), |p| Some(split_remote(p).0).filter(|_| p.len() > to.len()))).collect();
        plan.folders.retain(|f| f.rel.is_empty() || used.contains(f.to.as_str()));
    }
    plan.folders.sort_by_cached_key(|f| f.rel.split('/').filter(|p| !p.is_empty()).count());
    Ok(plan)
}

impl Plan {
    fn add(&mut self, item: Item, o: &Options, progress: &Progress) {
        if o.finished.as_ref().is_some_and(|f| f.has(&item.from, item.size(), item.attrs.mtime)) {
            self.stats.files += 1;
        } else if o.rules.replace != Replace::All && item.old.as_ref().is_some_and(|old| !old.attrs.is_dir() && !o.rules.replaces_attrs(&item.attrs, &old.attrs)) {
            self.stats.kept += 1;
        } else {
            self.files.push(item);
            return;
        }
        progress.skip(item.size());
    }
}

// ---- with commands ---------------------------------------------------------------------

/// `one` copies one file and `folder` several of a folder. (BusyBox's `cp` writes
/// through a link that leads to the source, and empties it.) `$t` is the temporary
/// name in use, which goes away when all this is stopped.
fn functions(id: &str, temporary: bool) -> String {
    format!(
        r#"unset CDPATH; trap '' PIPE; umask 077; id={id}; T={temporary}; t=
trap '[ -z "$t" ] || rm -rf "$t"; exit 1' TERM HUP INT
say() {{ echo "$id $*" || exit 1; }}
pieces() {{
cp -a --reflink=always "$s" "$q" 2>/dev/null && return
rm -f "$q"
cp -a --attributes-only "$s" "$q" 2>/dev/null && chmod u+rw "$q" || {{ rm -f "$q"; cp -a "$s" "$q"; return; }}
z=$(stat -c %s "$s"); i=0
while [ $((i * 1048576)) -lt "$z" ]; do
dd if="$s" of="$q" bs=1048576 skip=$i seek=$i count=64 conv=notrunc,sparse status=none || return 1
i=$((i + 64)); echo "$id +" || return 1
done
truncate -s "$z" "$q" || return 1
[ "$(stat -c %s "$s")" = "$z" ] || {{ echo "$s: changed while it was copied"; return 1; }}
cp -a --attributes-only "$s" "$q"
}}
one() (
s=$1; p=$2; q=$t; large=$3
if [ -h "$s" ] || [ ! -f "$s" ]; then
[ -h "$p" ] || [ ! -d "$p" ] || {{ echo "$p: Is a directory"; exit 1; }}
cp -a "$s" "$q" && {{ [ ! -h "$p" ] || rm -f "$p"; }} && mv -f "$q" "$p" || {{ rm -f "$q"; exit 1; }}
exit 0
fi
{LOOK}
[ -n "$T" ] && (set -C; : >"$q") 2>/dev/null || q=$p
if [ "$q" = "$p" ]; then
[ -e "$p" ] || {{ cp -a "$s" "$p"; exit; }}
a=$(LC_ALL=C ls -Lildn "$s"); b=$(LC_ALL=C ls -Lildn "$p")
[ "${{a%"$s"}}" != "${{b%"$p"}}" ] || {{ echo "$p: the same file"; exit 1; }}
cp "$s" "$p" || exit 1
touch -r "$s" "$p" 2>/dev/null; exit 0
fi
rm -f "$q"
if [ -n "$large" ]; then pieces; else cp -a "$s" "$q"; fi && mv -f "$q" "$p" || {{ rm -f "$q"; exit 1; }}
)
single() {{ if one "$2" "$3" "$4"; then say ok $1; else say no $1; fi; }}
together() (
cd "$d" || exit 1
[ -n "$T" ] || {{ cp -a "$@" "$e/"; exit; }}
mkdir "$t" && cp -a "$@" "$t/" && cd "$t" && mv -f "$@" "$e/"
)
folder() {{
i=$1; shift
if together "$@" 2>/dev/null; then rm -rf "$t"; say all $i $#; return; fi
rm -rf "$t"
for f; do single $i "$d/$f" "$e/$f" ""; i=$((i + 1)); done
}}
"#,
        temporary = if temporary { "1" } else { "" },
        LOOK = crate::shell::LOOK,
    )
}

/// What the script has said.
struct Answers<'a> {
    id: String,
    items: &'a [Item],
    open: HashSet<usize>,
    /// Of the file it is at.
    pieces: u64,
    text: Vec<String>,
    /// The commands see other files than SFTP does.
    other: bool,
    failed: bool,
}

impl Answers<'_> {
    fn line(&mut self, line: &str, stats: &mut TreeStats, o: &Options, progress: &Progress) {
        let Some(rest) = line.strip_prefix(&self.id).and_then(|l| l.strip_prefix(' ')) else {
            if !line.is_empty() {
                self.text.push(line.into());
            }
            return;
        };
        let mut words = rest.split(' ');
        let word = words.next();
        let mut number = || words.next().and_then(|n| n.parse::<usize>().ok());
        match (word, number(), number()) {
            (Some("+"), ..) => {
                self.pieces += PIECE;
                progress.add(PIECE);
            }
            (Some("ok"), Some(i), _) => self.ok(i, stats, o, progress),
            (Some("all"), Some(i), Some(n)) => (i..i.saturating_add(n).min(self.items.len())).for_each(|i| self.ok(i, stats, o, progress)),
            (Some("no"), Some(i), _) if self.open.remove(&i) => {
                progress.bytes.fetch_sub(std::mem::take(&mut self.pieces), Ordering::Relaxed);
                stats.errors.push(self.why(&self.items[i].from));
                self.text.clear();
            }
            (Some("other"), ..) => self.other = true,
            (Some("failed"), ..) => self.failed = true,
            _ => {}
        }
    }

    fn ok(&mut self, i: usize, stats: &mut TreeStats, o: &Options, progress: &Progress) {
        if self.open.remove(&i) {
            let item = &self.items[i];
            // The last piece is seldom a whole one.
            progress.bytes.fetch_sub(std::mem::take(&mut self.pieces), Ordering::Relaxed);
            progress.add(item.size());
            item.done(o, progress);
            stats.files += 1;
            stats.bytes += item.size();
            self.text.clear();
        }
    }

    fn why(&self, path: &str) -> String {
        match self.text.join(" ") {
            t if t.is_empty() => format!("{path}: it could not be copied"),
            t if t.contains(path) => t,
            t => format!("{path}: {t}"),
        }
    }
}

/// False: the server runs no commands, or they see other files.
async fn with_commands(pool: &Pool, plan: &mut Plan, from: &str, to: &str, o: &Options, progress: &Arc<Progress>) -> Result<bool> {
    let m = &pool.master;
    let id = format!("{:016x}", rand::random::<u64>());
    let mut answers = Answers { id: id.clone(), items: &plan.files, open: (0..plan.files.len()).collect(), pieces: 0, text: Vec::new(), other: false, failed: false };
    let head = functions(&id, o.temporary).into_bytes();

    let mut script = head.clone();
    script.extend([b"p=".as_slice(), &m.quote(from), b"\nq=", &m.quote(split_remote(to).0), b"\n"].concat());
    // In a shell of its own, whose end is not the end of the script.
    script.extend(b"( { [ -e \"$p\" ] || [ -h \"$p\" ]; } && [ -d \"$q\" ] || { say other; exit 0; }\n");
    let new: Vec<&str> = plan.folders.iter().filter(|f| f.new).map(|f| f.to.as_str()).collect();
    for some in crate::shell::chunks(&new, |p| p.len()) {
        script.extend(m.command_on("mkdir -p", some));
        script.extend(b" || { say failed; exit 0; }\n");
    }
    script.extend(b":)\n");
    if let Some(why) = crate::shell::run_lines(m, &script, progress, |l| answers.line(l, &mut plan.stats, o, progress)).await? {
        return if pool.session(0).shell().is_some() { Err(why) } else { Ok(false) };
    }
    if answers.other {
        return Ok(false);
    }
    if answers.failed {
        bail!("{}", answers.why(to));
    }

    let mut at = 0;
    while at < plan.files.len() {
        progress.gate().await?;
        let (mut script, begin, mut bytes) = (head.clone(), at, 0);
        while at < plan.files.len() && (at == begin || at - begin < PER_SCRIPT.0 && bytes < PER_SCRIPT.1) {
            let f = &plan.files[at];
            let ((dir, _), (target, _)) = (split_remote(&f.from), split_remote(&f.to));
            script.extend([b"e=".as_slice(), &m.quote(target), format!("; t=$e/.shellship-{id}-{at}{SUFFIX}\n").as_bytes()].concat());
            if !f.goes_together() {
                let large = if f.size() > PIECE { " 1\n" } else { " ''\n" };
                script.extend(m.command_on(&format!("single {at}"), &[&f.from, &f.to]));
                script.extend(large.bytes());
                bytes += f.size();
                at += 1;
                continue;
            }
            script.extend([b"d=".as_slice(), &m.quote(dir), format!("\nfolder {at}").as_bytes()].concat());
            let (mut size, mut names) = (0, 0);
            while let Some(f) = plan.files.get(at).filter(|f| f.goes_together() && split_remote(&f.from).0 == dir)
                && (names == 0 || size + f.size() <= PIECE && names < 50_000)
            {
                let name = m.quote(split_remote(&f.from).1);
                names += name.len() + 1;
                script.extend([b" ".as_slice(), &name].concat());
                size += f.size();
                at += 1;
            }
            script.extend(b"\n");
            bytes += size;
        }
        if let Some(why) = crate::shell::run_lines(m, &script, progress, |l| answers.line(l, &mut plan.stats, o, progress)).await? {
            return Err(why);
        }
        for i in begin..at {
            if answers.open.contains(&i) {
                answers.line(&format!("{id} no {i}"), &mut plan.stats, o, progress);
            }
        }
    }

    // From the inside out: a folder can lose the right to write or to enter.
    let mut script = Vec::new();
    for f in plan.folders.iter().rev() {
        script.extend([b"p=".as_slice(), &m.quote(&f.to), b"\n"].concat());
        if f.new {
            let mode = f.attrs.permissions.unwrap_or(0o755) & 0o7777;
            let owner = f.attrs.uid.zip(f.attrs.gid).map_or("false".into(), |(u, g)| format!("chown {u}:{g} \"$p\" 2>/dev/null"));
            script.extend(format!("{owner} && chmod {mode:o} \"$p\" || chmod {:o} \"$p\"\n", mode & 0o777).bytes());
        }
        if o.rules.folder_times {
            script.extend([b"touch -r ".as_slice(), &m.quote(&f.from), b" \"$p\" 2>/dev/null\n"].concat());
        }
    }
    if !script.is_empty() {
        answers.text.clear();
        script.extend(b":\n");
        if let Some(why) = crate::shell::run_lines(m, &script, progress, |l| answers.line(l, &mut plan.stats, o, progress)).await? {
            return Err(why);
        }
        plan.stats.errors.append(&mut answers.text);
    }
    Ok(true)
}

// ---- with the extension ------------------------------------------------------------------

async fn with_extension(pool: &Pool, plan: &mut Plan, o: &Options, progress: &Arc<Progress>) -> Result<()> {
    let s = pool.session(0);
    let mine = Attrs { permissions: Some(0o700), ..Default::default() };
    let made: Vec<_> = plan.folders.iter().filter(|f| f.new).map(|f| Ok((&f.to, s.send_mkdir(&f.to, &mine)?))).collect::<Result<_>>()?;
    for (path, p) in made {
        expect_ok(p.wait().await?).with_context(|| format!("mkdir {path}"))?;
    }
    let slots = Arc::new(Semaphore::new(o.files.clamp(1, 16)));
    let mut tasks = JoinSet::new();
    for item in std::mem::take(&mut plan.files) {
        progress.gate().await?;
        let permit = slots.clone().acquire_owned().await?;
        let (p, s, o, progress) = (pool.clone(), pool.any().clone(), o.clone(), progress.clone());
        tasks.spawn(async move {
            let _permit = permit;
            by_handle(&p, &s, &item, &o, &progress).await.with_context(|| item.from.clone())
        });
        while let Some(r) = tasks.try_join_next() {
            tally(&mut plan.stats, r?, pool)?;
        }
    }
    while let Some(r) = tasks.join_next().await {
        tally(&mut plan.stats, r?, pool)?;
    }
    if progress.is_cancelled() {
        return Err(Cancelled.into());
    }
    for f in plan.folders.iter().rev() {
        if f.new {
            let mode = own(s, &f.to, &f.attrs, &s.lstat(&f.to).await?).await?;
            let a = Attrs { permissions: Some(mode), ..Default::default() };
            if let Err(e) = expect_ok(s.send_setstat(&f.to, &a)?.wait().await?) {
                plan.stats.errors.push(format!("the permissions of {}: {e:#}", f.to));
            }
        }
        if o.rules.folder_times {
            // A time that can't be set is no failure.
            let _ = s.send_setstat(&f.to, &times(&f.attrs))?.wait().await?;
        }
    }
    Ok(())
}

fn times(a: &Attrs) -> Attrs {
    Attrs { atime: a.atime.or(a.mtime), mtime: a.mtime, ..Default::default() }
}

/// Give a new item the owner and group of its source, where the login may do
/// that. The mode that it can have then: a program must not run as another user
/// than before.
async fn own(s: &Session, path: &str, source: &Attrs, now: &Attrs) -> Result<u32> {
    let mode = source.permissions.unwrap_or(0o600) & 0o7777;
    if (source.uid, source.gid) == (now.uid, now.gid) {
        return Ok(mode);
    }
    let owner = Attrs { uid: source.uid, gid: source.gid, ..Default::default() };
    let given = expect_ok(s.send_setstat(path, &owner)?.wait().await?).is_ok();
    Ok(if given { mode } else { mode & 0o777 })
}

async fn by_handle(pool: &Pool, s: &Session, item: &Item, o: &Options, progress: &Arc<Progress>) -> Result<u64> {
    progress.gate().await?;
    if item.old.as_ref().is_some_and(|old| old.attrs.is_dir()) {
        bail!("{}: Is a directory", item.to);
    }
    if item.attrs.is_symlink() {
        let target = s.readlink(&item.from).await?;
        if item.old.is_none() {
            s.symlink(&target, &item.to).await?;
        } else {
            let (dir, name) = split_remote(&item.to);
            let name = TempName::new(&format!("{}\0{dir}", pool.master.label()), name);
            let temp = beside(&item.to, &name.name);
            let _ = s.remove(&temp).await;
            s.symlink(&target, &temp).await?;
            s.replace(&temp, &item.to, true).await?;
        }
        item.done(o, progress);
        return Ok(0);
    }
    // To open a pipe would wait for its other end.
    if !item.attrs.is_file() {
        bail!("not a file, folder or link");
    }
    // Under its other name (a link) the file would be emptied before it is read.
    if item.old.as_ref().is_some_and(|old| !old.can_go(None))
        && let Ok(there) = s.stat(&item.to).await
        && (there.size, there.mtime, there.uid) == (item.attrs.size, item.attrs.mtime, item.attrs.uid)
    {
        bail!("{} is probably another name of the same file", item.to);
    }
    let size = item.size();
    let from = s.open_file(&item.from, SSH_FXF_READ, &Attrs::default()).await?;
    let new = item.old.is_none();
    let (mut up, to) = match Upload::begin(s, pool, &item.to, item.old.clone(), item.attrs.permissions.unwrap_or(0o600) & 0o777, o).await {
        Ok(up) => up,
        Err(e) => {
            let _ = s.close(&from).await;
            return Err(e);
        }
    };
    let work = async {
        if new || up.path != item.to {
            up.mode = Some(own(s, &up.path, &item.attrs, &s.fstat(&to).await?).await?);
        }
        let mut at = 0;
        while at < size {
            progress.gate().await?;
            let len = PIECE.min(size - at);
            expect_ok(s.send_copy(&from, &to, at, len)?.wait().await?).context("copying on the server")?;
            progress.add(len);
            at += len;
        }
        Ok(())
    };
    let mut result: Result<()> = work.await;
    let _ = s.close(&from).await;
    let closed = s.close(&to).await;
    result = result.and(closed);
    up.finish(result, Some(times(&item.attrs)), progress).await?;
    item.done(o, progress);
    Ok(size)
}

/// Does moving within the server need a copy, after a rename that failed? It
/// goes to another file system then, or into a folder that is there.
pub fn needs_copy(e: &anyhow::Error) -> bool {
    e.downcast_ref::<crate::sftp::StatusError>().is_some_and(|s| matches!(s.code, crate::sftp::StatusCode::Failure | crate::sftp::StatusCode::Other(_)))
}
