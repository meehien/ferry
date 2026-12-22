//! Changing permissions and owners, of single files and of everything in a
//! folder: with one `find` on servers that run commands, with many SFTP
//! requests in flight on others, and directly on this computer.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Context, Result, ensure};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::sftp::{Attrs, Session, expect_data, expect_ok};
use crate::ssh::Master;
use crate::transfer::Progress;

/// What happens to one of the twelve permission bits.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Bit {
    #[default]
    Keep,
    On,
    Off,
    /// On for a file that has an execute bit already (chmod's `X`).
    OnIfExecutable,
}

/// A change of a mode; the index is the number of the bit.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Modes(pub [Bit; 12]);

const USERS: [(char, u32); 3] = [('u', 6), ('g', 3), ('o', 0)];
const EXECUTE: u32 = 0o111;

impl Modes {
    /// What `text` means for files and for folders: "755" (three digits leave
    /// set-user-ID, set-group-ID and sticky alone), "0755" (four set them too)
    /// or chmod's symbolic form, "u+rwX,go-w".
    pub fn parse(text: &str) -> Result<(Modes, Modes), String> {
        let text = text.trim();
        let (mut files, mut folders) = (Modes::default(), Modes::default());
        if text.is_empty() {
            return Ok((files, folders));
        }
        if text.bytes().all(|b| b.is_ascii_digit()) {
            let mode = u32::from_str_radix(text, 8).ok().filter(|_| text.len() <= 4).ok_or("A number has three or four digits from 0 to 7")?;
            let bits = if text.len() == 4 { 12 } else { 9 };
            for (i, b) in files.0.iter_mut().enumerate().take(bits) {
                *b = if mode >> i & 1 == 1 { Bit::On } else { Bit::Off };
            }
            return Ok((files, files));
        }
        for clause in text.split(',') {
            let clause = clause.trim();
            let at = clause.find(['+', '-', '=']).ok_or_else(|| format!("“{clause}” needs +, - or ="))?;
            let (mut who, mut rest) = clause.split_at(at);
            if let Some(c) = who.chars().find(|c| !"ugoa".contains(*c)) {
                return Err(format!("“{c}” is none of u, g, o and a"));
            }
            if who.is_empty() || who.contains('a') {
                who = "ugo";
            }
            // One clause can have several steps, as in a-x+X.
            while let Some(op) = rest.chars().next() {
                let end = rest[1..].find(['+', '-', '=']).map_or(rest.len(), |i| i + 1);
                let letters = &rest[1..end];
                rest = &rest[end..];
                if let Some(c) = letters.chars().find(|c| !"rwxXst".contains(*c)) {
                    return Err(match c {
                        'u' | 'g' | 'o' => "Copying permissions with u, g or o is not possible here".into(),
                        c => format!("“{c}” is none of r, w, x, X, s and t"),
                    });
                }
                for (modes, folder) in [(&mut files, false), (&mut folders, true)] {
                    modes.step(who, op, letters, folder);
                }
            }
        }
        Ok((files, folders))
    }

    fn step(&mut self, who: &str, op: char, letters: &str, folder: bool) {
        let has = |c| letters.contains(c);
        let x = |i: usize| self.0[i];
        let all = [x(0), x(3), x(6)];
        // Whether X counts, from what the steps before leave of the execute bits.
        let any = if folder || all.contains(&Bit::On) {
            Bit::On
        } else if all == [Bit::Off; 3] {
            Bit::Keep
        } else {
            Bit::OnIfExecutable
        };
        for (_, shift) in USERS.iter().filter(|(c, _)| who.contains(*c)) {
            for (c, bit) in [('r', 2), ('w', 1), ('x', 0)] {
                let b = &mut self.0[(shift + bit) as usize];
                *b = match op {
                    '-' if has(c) || (c == 'x' && has('X')) => Bit::Off,
                    '-' => *b,
                    _ if has(c) => Bit::On,
                    _ if c == 'x' && has('X') && any != Bit::Keep => any,
                    '=' => Bit::Off,
                    _ => *b,
                };
            }
        }
        let special = if op == '-' { Bit::Off } else { Bit::On };
        if has('s') {
            for (c, i) in [('u', 11), ('g', 10)] {
                if who.contains(c) {
                    self.0[i] = special;
                }
            }
        }
        if has('t') {
            self.0[9] = special;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0 == [Bit::Keep; 12]
    }

    pub fn apply(&self, mode: u32) -> u32 {
        self.0.iter().enumerate().fold(mode, |m, (i, b)| match b {
            Bit::On => m | 1 << i,
            Bit::OnIfExecutable if mode & EXECUTE != 0 => m | 1 << i,
            Bit::Off => m & !(1 << i),
            _ => m,
        })
    }

    /// Only the bits that are switched on without a condition.
    fn additions(&self) -> Modes {
        Modes(self.0.map(|b| if b == Bit::On { b } else { Bit::Keep }))
    }

    /// The words for `chmod`, which mean the same for each of its versions: X
    /// is first, so that it looks at the mode as it was.
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        for (op, wanted) in [("+", Bit::OnIfExecutable), ("+", Bit::On), ("-", Bit::Off)] {
            // Users with the same letters go together.
            let mut groups: Vec<(String, String)> = Vec::new();
            for (who, shift) in USERS {
                let mut letters = String::new();
                for (c, bit) in [('r', 2), ('w', 1), ('x', 0)] {
                    if self.0[(shift + bit) as usize] == wanted {
                        letters.push(if wanted == Bit::OnIfExecutable { 'X' } else { c });
                    }
                }
                if (who == 'u' && self.0[11] == wanted) || (who == 'g' && self.0[10] == wanted) {
                    letters.push('s');
                }
                match groups.iter_mut().find(|(_, l)| *l == letters) {
                    _ if letters.is_empty() => {}
                    Some((w, _)) => w.push(who),
                    None => groups.push((who.into(), letters)),
                }
            }
            out.extend(groups.into_iter().map(|(w, l)| format!("{}{op}{l}", if w == "ugo" { "a" } else { &w })));
            if self.0[9] == wanted {
                out.push(format!("{op}t"));
            }
        }
        out.join(",")
    }
}

/// "rwsr-xr-t".
pub fn mode_text(m: u32) -> String {
    let mut s = String::with_capacity(9);
    for (shift, special, letter) in [(6, 11, 's'), (3, 10, 's'), (0, 9, 't')] {
        s.push(if m >> shift & 4 != 0 { 'r' } else { '-' });
        s.push(if m >> shift & 2 != 0 { 'w' } else { '-' });
        s.push(match (m >> special & 1 != 0, m >> shift & 1 != 0) {
            (true, true) => letter,
            (true, false) => letter.to_ascii_uppercase(),
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    s
}

/// What to change. Empty parts stay as they are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    /// Names or numbers.
    pub user: String,
    pub group: String,
    /// For the items themselves: as files, and as folders.
    pub modes: (Modes, Modes),
    /// For everything in the folders among them: files, and folders.
    pub enclosed: Option<(Modes, Modes)>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.user.is_empty() && self.group.is_empty() && [self.modes, self.enclosed.unwrap_or_default()].iter().all(|m| m.0.is_empty() && m.1.is_empty())
    }

    /// Is this the name or number of a user or group? It must not look like an
    /// option or like two names.
    pub fn is_name(s: &str) -> bool {
        !s.is_empty() && !s.starts_with('-') && !s.contains(|c: char| c == ':' || c == '/' || c.is_whitespace() || c.is_control())
    }

    fn owner(&self) -> Option<String> {
        match (self.user.as_str(), self.group.as_str()) {
            ("", "") => None,
            (u, "") => Some(u.into()),
            (u, g) => Some(format!("{u}:{g}")),
        }
    }
}

/// One item to change.
#[derive(Clone, Debug)]
pub struct Target<P> {
    pub path: P,
    pub is_dir: bool,
    /// A link: the change is for what it leads to, and not for the content of a folder there.
    pub is_link: bool,
}

impl<P> Target<P> {
    fn with_content(&self, c: &Change) -> bool {
        c.enclosed.is_some() && self.is_dir && !self.is_link
    }
}

/// Ids of users and groups by name.
#[derive(Clone, Debug, Default)]
pub struct Names {
    pub users: BTreeMap<String, u32>,
    pub groups: BTreeMap<String, u32>,
}

impl Names {
    /// From the lines of `passwd` and `group`.
    pub fn parse(passwd: &str, group: &str) -> Names {
        let table = |text: &str| {
            text.lines().filter_map(|l| {
                let mut f = l.split(':');
                let name = f.next().filter(|n| Change::is_name(n) && !n.starts_with(['#', '+']))?;
                Some((name.to_string(), f.nth(1)?.parse().ok()?))
            }).collect()
        };
        Names { users: table(passwd), groups: table(group) }
    }

    pub fn user(&self, id: u32) -> String {
        name_of(&self.users, id)
    }

    pub fn group(&self, id: u32) -> String {
        name_of(&self.groups, id)
    }

    /// The numbers that this change is about.
    fn ids(&self, c: &Change) -> Result<(Option<u32>, Option<u32>)> {
        let id = |names: &BTreeMap<String, u32>, name: &str, what: &str| match name {
            "" => Ok(None),
            n => names.get(n).copied().or_else(|| n.parse().ok()).map(Some).with_context(|| format!("no {what} “{n}” is known here, a number is possible")),
        };
        Ok((id(&self.users, &c.user, "user")?, id(&self.groups, &c.group, "group")?))
    }
}

fn name_of(names: &BTreeMap<String, u32>, id: u32) -> String {
    names.iter().find(|(_, i)| **i == id).map_or_else(|| id.to_string(), |(n, _)| n.clone())
}

/// The users and groups that a server knows, empty where it does not tell.
pub async fn remote_names(m: &Master, s: &Session) -> Names {
    // Large directories are cut: the rest can be given as numbers.
    let script = "for f in passwd group; do { getent $f 2>/dev/null || cat /etc/$f; } 2>/dev/null | head -n 5000; echo ::; done";
    if let Ok(out) = m.exec(script).await
        && let Some((passwd, group)) = m.decode(&out).split_once("::\n")
        && !passwd.is_empty()
    {
        return Names::parse(passwd, group);
    }
    let (passwd, group) = tokio::join!(small_file(s, "/etc/passwd"), small_file(s, "/etc/group"));
    Names::parse(&passwd.unwrap_or_default(), &group.unwrap_or_default())
}

/// The first MiB of a file, over SFTP.
async fn small_file(s: &Session, path: &str) -> Result<String> {
    let h = s.open_file(path, crate::sftp::proto::SSH_FXF_READ, &Attrs::default()).await?;
    let mut out = Vec::new();
    while out.len() < 1 << 20 {
        match expect_data(s.send_read(&h, out.len() as u64, 32 * 1024)?.wait().await?, 32 * 1024)? {
            Some(d) if !d.is_empty() => out.extend(&d),
            _ => break,
        }
    }
    s.close(&h).await?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

pub fn local_names() -> Names {
    let read = |f: &str| std::fs::read_to_string(f).unwrap_or_default();
    Names::parse(&read("/etc/passwd"), &read("/etc/group"))
}

/// Changes on a server. The result lists what could not be changed; an error
/// means that nothing could, or that the connection ended.
pub async fn change_remote(m: &Master, s: &Session, targets: &[Target<String>], c: &Change, names: &Names, progress: &Arc<Progress>) -> Result<Vec<String>> {
    let mut errors = Vec::new();
    let mut folder = "";
    let not_run = crate::shell::run_lines(m, &script(m, targets, c), progress, |line| {
        if let Ok(n) = line.parse::<u64>() {
            progress.files.fetch_add(n, Ordering::Relaxed);
        } else if let Some(t) = line.strip_prefix(IN_FOLDER).and_then(|n| targets.get(n.parse::<usize>().ok()?)) {
            folder = t.path.trim_end_matches('/');
        } else if !line.is_empty() {
            // `find` runs in the folder.
            errors.push(line.replacen("'./", &format!("'{folder}/"), 1).replacen(" ./", &format!(" {folder}/"), 1));
        }
    })
    .await?;
    match not_run {
        None => Ok(errors),
        Some(why) if s.shell().is_some() => Err(why),
        Some(_) => change_over_sftp(s, targets, c, names, progress).await,
    }
}

/// Starts a line with the number of the folder that the next ones are about.
const IN_FOLDER: &str = "in:";

/// Commands that print the number of changed items now and then, and errors.
fn script(m: &Master, targets: &[Target<String>], c: &Change) -> Vec<u8> {
    // When nobody reads the numbers any more, the user has stopped it.
    let mut out = b"unset CDPATH; trap '' PIPE\no=".to_vec();
    let owner = c.owner();
    out.extend(crate::ssh::shell_quote(owner.as_deref().unwrap_or_default()).bytes());
    let chown = |h: &str| if owner.is_some() { format!("chown {h}\"$o\" ") } else { ": ".into() };
    let chmod = |m: &Modes| if m.is_empty() { ": ".into() } else { format!("chmod {} ", m.text()) };
    let mode_of = |is_dir: bool| if is_dir { &c.modes.1 } else { &c.modes.0 };
    for is_dir in [false, true] {
        let plain: Vec<&str> = targets.iter().filter(|t| t.is_dir == is_dir && !t.with_content(c)).map(|t| t.path.as_str()).collect();
        for some in crate::shell::chunks(&plain, |p| p.len()) {
            out.extend(b"\n");
            out.extend(m.command_on("set --", some));
            out.extend(format!("\n{}\"$@\"\n{}\"$@\"\necho $# || exit 1", chown(""), chmod(mode_of(is_dir))).bytes());
        }
    }
    let Some((files, folders)) = &c.enclosed else { return out };
    // All that fit on a command line at once.
    let each = |m: &Modes| {
        let end = "echo $# || kill $PPID' sh \"$o\" {} + || [ $? -lt 128 ] || exit 1\n";
        format!("-exec sh -c 'o=$1; shift; {}\"$@\"; {}\"$@\"; {end}", chown("-h "), chmod(m))
    };
    for (i, t) in targets.iter().enumerate().filter(|(_, t)| t.with_content(c)) {
        let mode = mode_of(true);
        out.extend(format!("\necho {IN_FOLDER}{i}\np=").bytes());
        out.extend(m.quote(&t.path));
        // Before the content what opens the folder, after it what closes it.
        out.extend(format!("\n{}\"$p\"\n{}\"$p\"\n( cd \"$p\" || exit 0\n", chown(""), chmod(&mode.additions())).bytes());
        if folders.0[8] == Bit::On || folders.0[6] == Bit::On {
            out.extend(format!("find . ! -name . -type d ! -perm -500 -exec {}{{}} \\;\n", chmod(&folders.additions())).bytes());
        }
        if owner.is_some() || !files.is_empty() {
            out.extend(format!("find . ! -type d ! -type l {}", each(files)).bytes());
        }
        if owner.is_some() {
            out.extend(format!("find . -type l {}", each(&Modes::default())).bytes());
        }
        if owner.is_some() || !folders.is_empty() {
            out.extend(format!("find . -depth ! -name . -type d {}", each(folders)).bytes());
        }
        out.extend(format!(") || exit 1\n{}\"$p\"\necho 1", chmod(mode)).bytes());
    }
    out
}

/// For accounts without commands: read the folders, and send the changes for
/// all of their entries together.
async fn change_over_sftp(s: &Session, targets: &[Target<String>], c: &Change, names: &Names, progress: &Arc<Progress>) -> Result<Vec<String>> {
    let job = Arc::new(Walk { s: s.clone(), c: c.clone(), ids: names.ids(c)?, progress: progress.clone(), errors: Default::default(), folders: Default::default(), slots: Semaphore::new(16) });
    for t in targets {
        let attrs = match s.stat(&t.path).await {
            Ok(a) => a,
            Err(e) if s.is_closed() => return Err(e),
            Err(e) => {
                job.failed(&t.path, &e);
                continue;
            }
        };
        let mode = if attrs.is_dir() { c.modes.1 } else { c.modes.0 };
        if !(t.with_content(c) && attrs.is_dir()) {
            job.settle(job.send(&t.path, &attrs, &mode)?).await?;
            continue;
        }
        let opened = job.open_up(&t.path, attrs, &mode).await?;
        let mut tasks = JoinSet::new();
        tasks.spawn(job.clone().enclosed(t.path.clone(), 0));
        while let Some(r) = tasks.join_next().await {
            for (path, depth) in r?? {
                tasks.spawn(job.clone().enclosed(path, depth));
            }
        }
        // The folders from the inside out: a change can close them.
        let folders = std::mem::take(&mut *job.folders.lock().unwrap());
        let modes = c.enclosed.unwrap_or_default().1;
        for (_, level) in folders.into_iter().rev() {
            for many in level.chunks(256) {
                progress.gate().await?;
                let mut sent = Vec::new();
                for (path, attrs) in many {
                    sent.extend(job.send(path, attrs, &modes)?);
                }
                job.settle(sent).await?;
            }
        }
        job.settle(job.send(&t.path, &opened, &mode)?).await?;
    }
    let errors = std::mem::take(&mut *job.errors.lock().unwrap());
    Ok(errors)
}

type Sent = Vec<(String, Vec<crate::sftp::Pending>)>;

struct Walk {
    s: Session,
    c: Change,
    ids: (Option<u32>, Option<u32>),
    progress: Arc<Progress>,
    errors: std::sync::Mutex<Vec<String>>,
    /// The folders found, by depth.
    folders: std::sync::Mutex<BTreeMap<usize, Vec<(String, Attrs)>>>,
    slots: Semaphore,
}

impl Walk {
    fn failed(&self, path: &str, e: &anyhow::Error) {
        self.errors.lock().unwrap().push(format!("{path}: {e:#}"));
    }

    /// The requests for one item, none when it is as it should be.
    fn send(&self, path: &str, a: &Attrs, modes: &Modes) -> Result<Sent> {
        let mut sent = Vec::new();
        let (uid, gid) = (self.ids.0.or(a.uid), self.ids.1.or(a.gid));
        let new_owner = (uid, gid) != (a.uid, a.gid);
        if new_owner {
            ensure!(uid.is_some() && gid.is_some(), "the server does not tell who owns {path}");
            sent.push(self.s.send_setstat(path, &Attrs { uid, gid, ..Default::default() })?);
        }
        let old = a.permissions.unwrap_or(0) & 0o7777;
        let new = modes.apply(old);
        // A new owner takes set-user-ID away.
        if !modes.is_empty() && (new != old || new_owner) {
            sent.push(self.s.send_setstat(path, &Attrs { permissions: Some(new), ..Default::default() })?);
        }
        Ok(vec![(path.to_string(), sent)])
    }

    async fn settle(&self, sent: Sent) -> Result<()> {
        for (path, requests) in sent {
            for p in requests {
                if let Err(e) = p.wait().await.and_then(expect_ok) {
                    if self.s.is_closed() {
                        return Err(e);
                    }
                    self.failed(&path, &e);
                    break;
                }
            }
            self.progress.files.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Let the owner into a folder first, where that is part of the change.
    async fn open_up(&self, path: &str, mut a: Attrs, modes: &Modes) -> Result<Attrs> {
        let old = a.permissions.unwrap_or(0) & 0o7777;
        let new = modes.additions().apply(old);
        if old & 0o500 != 0o500 && new & 0o500 != old & 0o500 {
            let p = self.s.send_setstat(path, &Attrs { permissions: Some(new), ..Default::default() })?;
            if p.wait().await.and_then(expect_ok).is_ok() {
                a.permissions = Some(new);
            }
        }
        Ok(a)
    }

    /// Change the files of a folder; returns the folders in it.
    async fn enclosed(self: Arc<Self>, dir: String, depth: usize) -> Result<Vec<(String, usize)>> {
        let _slot = self.slots.acquire().await?;
        self.progress.gate().await?;
        let list = match self.s.read_dir(&dir).await {
            Ok(l) => l,
            Err(e) if self.s.is_closed() => return Err(e),
            Err(e) => {
                self.failed(&dir, &e);
                return Ok(Vec::new());
            }
        };
        let (files, folders) = self.c.enclosed.unwrap_or_default();
        let mut found = Vec::new();
        let mut sent = Vec::new();
        for e in list {
            let path = if dir.ends_with('/') { format!("{dir}{}", e.name) } else { format!("{dir}/{}", e.name) };
            if e.attrs.is_symlink() {
                // Only the link's own owner; plain SFTP would change what it leads to.
                let (uid, gid) = (self.ids.0.or(e.attrs.uid), self.ids.1.or(e.attrs.gid));
                if (uid, gid) != (e.attrs.uid, e.attrs.gid)
                    && let Some(p) = self.s.send_link_attrs(&path, &Attrs { uid, gid, ..Default::default() })?
                {
                    sent.push((path, vec![p]));
                }
                continue;
            }
            if e.attrs.is_dir() {
                let a = self.open_up(&path, e.attrs, &folders).await?;
                self.folders.lock().unwrap().entry(depth).or_default().push((path.clone(), a));
                found.push((path, depth + 1));
                continue;
            }
            sent.extend(self.send(&path, &e.attrs, &files)?);
            if sent.len() >= 256 {
                self.progress.gate().await?;
                self.settle(std::mem::take(&mut sent)).await?;
            }
        }
        self.settle(sent).await?;
        Ok(found)
    }
}

/// Changes on this computer; blocks. `gate` waits while the user has paused it
/// and fails once it is stopped.
pub fn change_local(targets: &[Target<PathBuf>], c: &Change, names: &Names, progress: &Progress, gate: &dyn Fn() -> Result<()>) -> Result<Vec<String>> {
    let mut w = LocalWalk { ids: names.ids(c)?, errors: Vec::new(), progress, gate };
    for t in targets {
        // A selected link stands for what it points to.
        let done = std::fs::metadata(&t.path).map_err(Into::into).and_then(|m| {
            let mode = if m.is_dir() { c.modes.1 } else { c.modes.0 };
            w.item(&t.path, &m, &mode, c.enclosed.as_ref().filter(|_| t.with_content(c) && m.is_dir()), false)
        });
        w.note(&t.path, done)?;
    }
    Ok(w.errors)
}

struct LocalWalk<'a> {
    ids: (Option<u32>, Option<u32>),
    errors: Vec<String>,
    progress: &'a Progress,
    gate: &'a dyn Fn() -> Result<()>,
}

impl LocalWalk<'_> {
    /// Only the end of all is an error here.
    fn note(&mut self, path: &Path, r: Result<()>) -> Result<()> {
        match r {
            Err(e) if crate::transfer::is_cancelled(&e) => return Err(e),
            Err(e) => self.errors.push(format!("{}: {e:#}", path.display())),
            Ok(()) => {}
        }
        Ok(())
    }

    fn content(&mut self, dir: &Path, inside: &(Modes, Modes)) -> Result<()> {
        for e in std::fs::read_dir(dir)? {
            (self.gate)()?;
            let path = e?.path();
            let done = path.symlink_metadata().map_err(Into::into).and_then(|m| {
                let (modes, enclosed) = if m.is_dir() { (&inside.1, Some(inside)) } else { (&inside.0, None) };
                self.item(&path, &m, modes, enclosed, m.is_symlink())
            });
            self.note(&path, done)?;
        }
        Ok(())
    }

    fn item(&mut self, path: &Path, m: &std::fs::Metadata, modes: &Modes, enclosed: Option<&(Modes, Modes)>, link: bool) -> Result<()> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, lchown};
        let set = |mode: u32| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
        let new_owner = self.ids.0.is_some_and(|u| u != m.uid()) || self.ids.1.is_some_and(|g| g != m.gid());
        if new_owner {
            if link { lchown(path, self.ids.0, self.ids.1)? } else { chown(path, self.ids.0, self.ids.1)? }
        }
        self.progress.files.fetch_add(1, Ordering::Relaxed);
        if link {
            return Ok(());
        }
        let mut old = m.mode() & 0o7777;
        let new = modes.apply(old);
        if let Some(inside) = enclosed {
            let open = modes.additions().apply(old);
            if old & 0o500 != 0o500 && open & 0o500 != old & 0o500 {
                set(open)?;
                old = open;
            }
            let done = self.content(path, inside);
            self.note(path, done)?;
        }
        // A new owner takes set-user-ID away.
        if !modes.is_empty() && (new != old || new_owner) {
            set(new)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn both(text: &str, file: u32, folder: u32) -> (u32, u32) {
        let (f, d) = Modes::parse(text).unwrap();
        (f.apply(file), d.apply(folder))
    }

    #[test]
    fn chmod_words() {
        assert_eq!(both("", 0o644, 0o755), (0o644, 0o755));
        assert_eq!(both("640", 0o4755, 0o2755), (0o4640, 0o2640));
        assert_eq!(both("0640", 0o4755, 0o2755), (0o640, 0o640));
        assert_eq!(both("u+rwX,g-w,o=", 0o464, 0o575), (0o640, 0o750));
        assert_eq!(both("u+rwX,g-w,o=", 0o474, 0o575), (0o750, 0o750));
        assert_eq!(both("u=rwX,go=rX", 0o666, 0o700), (0o644, 0o755));
        assert_eq!(both("u=rwX,go=rX", 0o767, 0o700), (0o755, 0o755));
        assert_eq!(both("a-x+X", 0o755, 0o644), (0o644, 0o755), "files lose x, folders get it");
        assert_eq!(both("-X", 0o755, 0o755), (0o644, 0o644));
        assert_eq!(both("+x", 0o644, 0o644), (0o755, 0o755));
        assert_eq!(both("u+s,g+s,+t", 0o755, 0o755), (0o7755, 0o7755));
        assert_eq!(both(" ug-s, o-t ", 0o7755, 0o7755), (0o755, 0o755));
        assert_eq!(both("u=rw", 0o4711, 0o2711), (0o4611, 0o2611), "what is not named stays");
        for bad in ["8", "77777", "rw", "u+q", "z+r", "g=u", "u+r,", "+r;id", "u+r -R"] {
            assert!(Modes::parse(bad).is_err(), "{bad}");
        }
        let text = |t: &str| Modes::parse(t).unwrap().0.text();
        assert_eq!(text("755"), "u+rwx,go+rx,go-w");
        assert_eq!(text("u+rwX,g-w,o="), "u+X,u+rw,g-w,o-rwx");
        assert_eq!(text("0000"), "ug-rwxs,o-rwx,-t");
        assert_eq!(mode_text(0o7754), "rwsr-sr-T");
    }

    /// The words mean the same for the chmod of this computer.
    #[test]
    fn as_chmod_does_it() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("shellship-attributes-{}", std::process::id()));
        std::fs::create_dir_all(base.join("dir")).unwrap();
        std::fs::write(base.join("file"), "").unwrap();
        for text in ["640", "4755", "0", "u+rwX,g-w,o=", "u=rwX,go=rX", "a-x+X", "ug+s,o+t", "-X", "u=rwxs,g=s", "a=X"] {
            let (files, folders) = Modes::parse(text).unwrap();
            for old in [0, 0o444, 0o644, 0o700, 0o755, 0o611, 0o4755, 0o7777] {
                for (name, m) in [("file", &files), ("dir", &folders)] {
                    let path = base.join(name);
                    std::fs::set_permissions(&path, PermissionsExt::from_mode(old)).unwrap();
                    if !m.is_empty() {
                        assert!(std::process::Command::new("chmod").arg(m.text()).arg(&path).status().unwrap().success());
                    }
                    let new = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
                    assert_eq!(format!("{new:o}"), format!("{:o}", m.apply(old)), "{text} on a {name} with {old:o}: chmod {}", m.text());
                }
            }
        }
        std::fs::set_permissions(base.join("dir"), PermissionsExt::from_mode(0o700)).unwrap();
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_local_tree() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let base = std::env::temp_dir().join(format!("shellship-tree-{}", std::process::id()));
        std::fs::create_dir_all(base.join("a/closed/deep")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        let mode = |p: &str| std::fs::metadata(base.join(p)).unwrap().permissions().mode() & 0o7777;
        let set = |p: &str, m: u32| std::fs::set_permissions(base.join(p), PermissionsExt::from_mode(m)).unwrap();
        for (f, m) in [("a/run", 0o700), ("a/text", 0o600), ("a/closed/deep/text", 0o666), ("other/text", 0o600)] {
            std::fs::write(base.join(f), "").unwrap();
            set(f, m);
        }
        symlink("../other", base.join("a/link")).unwrap();
        symlink("a", base.join("top")).unwrap();
        set("a/closed", 0);
        let run = |path: &str, is_link: bool, text: &str, inside: Option<&str>| {
            let c = Change { modes: Modes::parse(text).unwrap(), enclosed: inside.map(|t| Modes::parse(t).unwrap()), ..Change::default() };
            let t = Target { path: base.join(path), is_dir: true, is_link };
            let p = Progress::default();
            let errors = change_local(&[t], &c, &Names::default(), &p, &|| Ok(())).unwrap();
            assert!(errors.is_empty(), "{errors:?}");
            p.files.load(Ordering::Relaxed)
        };
        assert_eq!(run("a", false, "750", Some("u=rwX,go=rX")), 7);
        assert_eq!([mode("a"), mode("a/run"), mode("a/text"), mode("a/closed"), mode("a/closed/deep/text")], [0o750, 0o755, 0o644, 0o755, 0o644]);
        assert_eq!((mode("other"), mode("other/text")), (mode("other"), 0o600), "links are not followed");
        // A selected link: only the folder it leads to.
        assert_eq!(run("top", true, "700", Some("000")), 1);
        assert_eq!((mode("a"), mode("a/text")), (0o700, 0o644));
        // Folders close after their content.
        run("a", false, "u+rwx", Some("000"));
        assert_eq!(mode("a/closed"), 0);
        run("a", false, "u+rwx", Some("u+rwX"));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn names_and_numbers() {
        let n = Names::parse("root:x:0:0:r:/:/bin/sh\n+nis\nwww:x:33:33::/:\n", "wheel:x:10:me\n");
        assert_eq!((n.user(33), n.user(5), n.group(10)), ("www".into(), "5".into(), "wheel".into()));
        let ids = |u: &str, g: &str| n.ids(&Change { user: u.into(), group: g.into(), ..Change::default() });
        assert_eq!(ids("www", "").unwrap(), (Some(33), None));
        assert_eq!(ids("7", "wheel").unwrap(), (Some(7), Some(10)));
        assert!(ids("nobody-here", "").is_err());
        assert!(["www-data", "me@host.org", "1000"].iter().all(|s| Change::is_name(s)));
        assert!(!["", "-R", "a:b", "a b", "a\nb"].iter().any(|s| Change::is_name(s)));
    }
}
