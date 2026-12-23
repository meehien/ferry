//! Files on a server without SFTP: `scp` moves the data and shell commands do
//! the rest (list, rename, delete, permissions…).
//!
//! Commands go to a plain `sh` on its stdin, so the user's login shell and
//! its quoting rules do not matter. Their output starts after a marker line,
//! so text printed by the shell's start-up files is skipped. Listings use
//! `stat` where the server has it (GNU, BusyBox, BSD) and `ls` elsewhere.

use std::fs::File;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;

use crate::log::{Level, log};
use crate::os::FileExt;
use crate::channel::{Channel, Output, Reader, Stderr, Writer};
use crate::sftp::{Attrs, DirEntry, SessionEnded, StatusCode, status_error, why_ended};
use crate::place::TempName;
use crate::ssh::Master;
use crate::transfer::{Progress, beside, split_remote};

/// Commands at once per session (OpenSSH allows 10 channels per connection).
const PARALLEL: usize = 4;
/// Longest list of names in one command (Linux allows 128 KiB per argument
/// list on small systems).
const MAX_NAMES: usize = 60_000;

const BEGIN: &[u8] = b"SHELLSHIP-BEGIN\n";
const END: &[u8] = b"\nSHELLSHIP-END ";

// ---- quoting ------------------------------------------------------------------------

/// A path as a word of a POSIX shell script.
pub fn quote_path(path: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(path.len() + 4);
    out.push(b'\'');
    match path.first() {
        None => out.push(b'.'),
        // Not an option.
        Some(b'-') => out.extend(b"./"),
        _ => {}
    }
    for &b in path {
        if b == b'\'' {
            out.extend(br"'\''");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// A command line that runs `body` in `sh` with `path` in `$p`, after
/// printing the marker. It holds no character that a login shell (sh, csh,
/// fish) could treat in its own way. (The x keeps newlines at the end of the
/// path, which $(…) would drop.)
pub(crate) fn command_line(path: &[u8], body: &str) -> Vec<u8> {
    command_line_on(&[('p', path)], body)
}

/// The same with several paths, each in a variable of one letter.
fn command_line_on(paths: &[(char, &[u8])], body: &str) -> Vec<u8> {
    debug_assert!(!body.contains(['\'', '!']));
    let set: String = paths.iter().map(|(v, path)| format!("{v}=$(printf \"{}x\"); {v}=${{{v}%x}}; ", printf_word(path))).collect();
    // Without a group of its own the command can stay when nobody reads it: see Remote.
    format!("exec sh -c 'kill -0 -$$ 2>/dev/null || echo \"SHELLSHIP-PID $$\"; printf \"SHELLSHIP-BEGIN\\n\"; {set}{body}'").into_bytes()
}

/// A path as the format of printf.
fn printf_word(path: &[u8]) -> String {
    let mut word = String::new();
    if path.is_empty() {
        word.push('.');
    }
    if path.first() == Some(&b'-') {
        word.push_str("./");
    }
    for &b in path {
        if b.is_ascii_alphanumeric() || b"/._-".contains(&b) {
            word.push(b as char);
        } else {
            word.push_str(&format!("\\{b:03o}"));
        }
    }
    word
}

/// Skip everything up to and including the marker line. The result is the end
/// of what was skipped, or None without a marker.
pub(crate) async fn skip_to_marker(r: &mut Reader) -> std::io::Result<Option<Vec<u8>>> {
    let mut last = Vec::new();
    // One byte at a time: what follows belongs to the command.
    let mut b = [0u8; 1];
    while r.read(&mut b).await? == 1 {
        last.push(b[0]);
        if last.ends_with(BEGIN) {
            return Ok(Some(last));
        }
        if last.len() > 4096 {
            last.drain(..2048);
        }
    }
    Ok(None)
}

/// A command of [`command_line`] that writes to us. OpenSSH closes the pipe of
/// a program that nobody reads any more, and that ends it. Dropbear leaves it
/// waiting, and the connection with it, so there it is ended when this is
/// dropped before its own end.
pub(crate) struct Remote {
    master: Master,
    pid: Option<u32>,
}

impl Remote {
    /// From what came before the marker.
    pub(crate) fn new(master: &Master, before: &[u8]) -> Remote {
        let text = String::from_utf8_lossy(before);
        let pid = text.lines().rev().find_map(|l| l.strip_prefix("SHELLSHIP-PID ")).and_then(|n| n.trim().parse().ok());
        Remote { master: master.clone(), pid }
    }

    /// It ended by itself, or does when its input ends.
    pub(crate) fn ended(&mut self) {
        self.pid = None;
    }

    /// End it now.
    pub(crate) async fn stop(mut self) {
        if let Some(pid) = self.pid.take() {
            stop(&self.master, pid).await;
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        if let Some(pid) = self.pid.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let master = self.master.clone();
            runtime.spawn(async move { stop(&master, pid).await });
        }
    }
}

/// Start a command that has a [`Remote`]. The start goes on when the caller is stopped meanwhile: only then is it known what
/// has to be ended, and that happens when the result is dropped.
pub(crate) async fn start<T: Send + 'static>(f: impl Future<Output = Result<T>> + Send + 'static) -> Result<T> {
    tokio::spawn(f).await?
}

async fn stop(master: &Master, pid: u32) {
    let _ = run_script(master, format!("p={pid}\n{STOP}").as_bytes()).await;
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

/// What ssh or the login shell said when a command could not run.
pub(crate) fn not_run(code: i32, stderr: &str) -> anyhow::Error {
    match (code, stderr) {
        (_, e) if e.starts_with("ssh:") => why_ended(e.into()),
        (255, "") => why_ended("ssh: connection closed".into()),
        (255, e) => why_ended(format!("ssh: {e}")),
        (_, "") => anyhow::anyhow!("the server does not run commands (exit status {code})"),
        (_, e) => anyhow::anyhow!("the server does not run commands: {e}"),
    }
}

/// What `sh` reads to run a script between the two markers. It ends with the
/// script's own status: only for a failed command is the whole stderr waited for.
fn framed(script: &[u8]) -> Vec<u8> {
    let mut input = Vec::with_capacity(script.len() + 128);
    // C messages and dates; the commands must not eat the rest of the script.
    input.extend(b"LC_ALL=C; TZ=UTC0; export LC_ALL TZ\nprintf 'SHELLSHIP-BEGIN\\n'\n{\n");
    input.extend(script);
    input.extend(b"\n} </dev/null\nshellship_status=$?\nprintf '\\nSHELLSHIP-END %s\\n' \"$shellship_status\"\nexit \"$shellship_status\"\n");
    input
}

pub(crate) async fn run_script(master: &Master, script: &[u8]) -> Result<Output> {
    master.log_command(script);
    finished(master.open_exec(b"exec sh").await?.output(&framed(script)).await?)
}

/// Run a script that goes on for long, and hand over each line that it prints
/// (errors too) as it comes. Stopping ends it on the server. The result is the
/// reason why it could not run at all, if so.
pub(crate) async fn run_lines(master: &Master, script: &[u8], progress: &Progress, line: impl FnMut(&str)) -> Result<Option<anyhow::Error>> {
    if master.has_own_sftp() {
        return Ok(Some(anyhow::anyhow!("the connection has its own SFTP server command")));
    }
    master.log_command(script);
    Ok(stream(master, &framed(&[b"echo $$\n{\n", script, b"\n} 2>&1"].concat()), progress, line).await?.err())
}

/// The same with `sh` on this computer.
pub(crate) async fn run_here(script: &[u8], progress: &Progress, mut line: impl FnMut(&str)) -> Result<()> {
    progress.gate().await?;
    let mut c = std::process::Command::new("sh");
    // A group of its own, so that Stop also ends what the script started.
    crate::os::own_group(&mut c);
    c.current_dir("/").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = tokio::process::Command::from(c).spawn().context("starting sh")?;
    let group = child.id();
    let (mut stdin, stdout) = (child.stdin.take().context("stdin")?, child.stdout.take().context("stdout")?);
    let input = framed(&[b"{\n", script, b"\n} 2>&1"].concat());
    let feed = async {
        let _ = stdin.write_all(&input).await;
        drop(stdin);
    };
    let read = async {
        let mut lines = tokio::io::BufReader::new(stdout);
        let mut buf = Vec::new();
        let mut begun = false;
        while lines.read_until(b'\n', &mut buf).await? > 0 {
            if begun && !buf.starts_with(&END[1..]) {
                line(String::from_utf8_lossy(&buf).trim_end());
            }
            begun = begun || buf == BEGIN;
            buf.clear();
        }
        Ok::<_, std::io::Error>(())
    };
    let end = tokio::select! {
        r = async { tokio::join!(feed, read) } => Some(r.1),
        _ = progress.stopped() => None,
    };
    if end.is_none()
        && let Some(g) = group
    {
        crate::os::end_group(g);
    }
    // It tidies up first.
    child.wait().await?;
    match end {
        Some(r) => Ok(r?),
        None => Err(crate::transfer::Cancelled.into()),
    }
}

/// Run a command of the user's in a folder (empty: the login folder), and hand
/// over each line that it prints. The result is its exit status. Stopping ends
/// everything that it started and that did not leave its group.
pub async fn run_command(master: &Master, dir: &str, text: &str, progress: &Progress, line: &mut (dyn FnMut(&str) + Send)) -> Result<i32> {
    // Its text can have a password in it.
    log(Level::Detail, &master.label(), || "Runs a command of yours".into());
    let mut input = b"printf 'SHELLSHIP-BEGIN\n%s\n' \"$$\"\n{ ".to_vec();
    if !dir.is_empty() {
        input.extend([b"cd ".as_slice(), &master.quote(dir), b" && "].concat());
    }
    // With eval, a mistake in the text ends only the ( ), and a long text is no argument.
    input.extend([b"(eval ".as_slice(), &quote_text(&master.encode(text)), b"); } </dev/null 2>&1\nshellship_status=$?\n"].concat());
    input.extend(b"printf '\nSHELLSHIP-END %s\n' \"$shellship_status\"\nexit \"$shellship_status\"\n");
    // An empty line is held back: the last one belongs to the end marker.
    let mut empty = false;
    stream(master, &input, progress, |l| {
        if std::mem::replace(&mut empty, l.is_empty()) {
            line("");
        }
        if !l.is_empty() {
            line(l);
        }
    })
    .await?
}

/// End the shell `$p` and all that it started. OpenSSH gives it a group of its
/// own. Under Dropbear the group is the connection's: the processes are then
/// found by their parents.
const STOP: &str = r#"kill -TERM -$p 2>/dev/null || {
t=$(grep ^PPid: /proc/[0-9]*/status 2>/dev/null | tr -s ':/\t' '   ')
all=" $p "; more=1
while [ -n "$more" ]; do
more=
while read -r _ pid _ _ parent; do
case "$all" in *" $pid "*) continue ;; esac
case "$all" in *" $parent "*) all="$all$pid "; more=1 ;; esac
done <<SHELLSHIP
$t
SHELLSHIP
done
kill -TERM $all
}"#;

/// Any text as a word of a shell.
pub(crate) fn quote_text(text: &[u8]) -> Vec<u8> {
    let mut out = vec![b'\''];
    for &b in text {
        if b == b'\'' { out.extend(br"'\''") } else { out.push(b) }
    }
    out.push(b'\'');
    out
}

/// Send `input` to `sh`, and hand over the lines between its two markers. The
/// first one is the number of the shell, for Stop. The result is the exit
/// status, or why nothing ran.
async fn stream(master: &Master, input: &[u8], progress: &Progress, mut line: impl FnMut(&str)) -> Result<Result<i32>> {
    progress.gate().await?;
    let mut channel = match master.open_exec(b"exec sh").await {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    let errors = channel.watch_stderr();
    let (mut stdin, stdout) = (channel.stdin.take().context("stdin")?, channel.stdout.take().context("stdout")?);
    let feed = async {
        let _ = stdin.write_all(input).await;
        let _ = stdin.shutdown().await;
    };
    let mut shell: Option<u32> = None;
    let read = async {
        let mut lines = tokio::io::BufReader::new(stdout);
        let (mut buf, mut begun) = (Vec::new(), false);
        loop {
            buf.clear();
            if lines.read_until(b'\n', &mut buf).await? == 0 {
                return Ok((begun, None));
            }
            if !begun {
                begun = buf.ends_with(BEGIN);
            } else if let Some(code) = buf.strip_prefix(&END[1..]) {
                return Ok((true, Some(String::from_utf8_lossy(code).trim().parse().unwrap_or(-1))));
            } else if shell.is_none() {
                shell = Some(String::from_utf8_lossy(&buf).trim().parse().unwrap_or(0));
            } else {
                line(master.decode(&buf).trim_end());
            }
        }
    };
    let end: Option<std::io::Result<(bool, Option<i32>)>> = tokio::select! {
        r = async { tokio::join!(feed, read) } => Some(r.1),
        _ = progress.stopped() => None,
    };
    let Some(end) = end else {
        if let Some(pid) = shell.filter(|p| *p > 1) {
            stop(master, pid).await;
        }
        return Err(crate::transfer::Cancelled.into());
    };
    match end {
        Ok((true, Some(code))) => Ok(Ok(code)),
        Ok((false, _)) => {
            let code = channel.wait().await?;
            Ok(Err(not_run(code, &errors.finish().await)))
        }
        _ => {
            let why = errors.finish().await;
            Err(SessionEnded::new(if why.is_empty() { "connection closed".into() } else { why }).into())
        }
    }
}

/// The script's own output and status.
fn finished(mut out: Output) -> Result<Output> {
    let begin = find(&out.stdout, BEGIN).map(|i| i + BEGIN.len());
    let end = rfind(&out.stdout, END);
    let (Some(begin), Some(end)) = (begin, end) else { return Err(not_run(out.code, &out.stderr)) };
    out.code = String::from_utf8_lossy(&out.stdout[end + END.len()..]).trim().parse().context("reading the exit status")?;
    out.stdout.truncate(end);
    // Nothing printed: the end marker's own newline directly follows the begin marker.
    out.stdout.drain(..begin.min(end));
    Ok(out)
}

/// An error from a command's messages (LC_ALL=C).
fn failure(code: i32, stderr: &str) -> anyhow::Error {
    let status = if stderr.contains("No such file") {
        StatusCode::NoSuchFile
    } else if stderr.contains("Permission denied") || stderr.contains("not permitted") {
        StatusCode::PermissionDenied
    } else {
        StatusCode::Failure
    };
    let message = if stderr.is_empty() { format!("the command failed (exit status {code})") } else { stderr.to_string() };
    status_error(status, message)
}

// ---- what the server has ------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    /// `stat -c` (GNU, BusyBox).
    StatC,
    /// `stat -f` (BSD, macOS).
    StatF,
    /// `ls -lan`, with `--full-time` where it exists.
    Ls { full_time: bool },
}

/// What a server's shell offers, found out once per connection.
#[derive(Debug)]
pub struct Caps {
    home: String,
    list: List,
    scp: bool,
    tar: bool,
    /// `dd` can write into the middle of a file.
    dd: bool,
    /// (is group, id) → name, for `ls -n`.
    names: Vec<(bool, u32, String)>,
}

const PROBE: &[u8] = br#"echo "home=$(pwd)"
case "$(find / -prune -exec stat -c '%f:%s' {} + 2>/dev/null)" in
*:*) echo list=c ;;
*) case "$(find / -prune -exec stat -f '%Xp:%z' {} + 2>/dev/null)" in
   *:*) echo list=f ;;
   *) if ls -land --full-time / >/dev/null 2>&1; then echo list=full; else echo list=ls; fi
      sed -n 's/^\([^:]*\):[^:]*:\([0-9][0-9]*\):.*/user=\2 \1/p' /etc/passwd 2>/dev/null
      sed -n 's/^\([^:]*\):[^:]*:\([0-9][0-9]*\):.*/group=\2 \1/p' /etc/group 2>/dev/null ;;
   esac ;;
esac
command -v scp >/dev/null 2>&1 && echo scp=1
command -v tar >/dev/null 2>&1 && echo tar=1
dd if=/dev/null of=/dev/null ibs=1 obs=1 conv=notrunc 2>/dev/null && echo dd=1
:"#;

impl Caps {
    fn parse(text: &str) -> Caps {
        let mut c = Caps { home: "/".into(), list: List::Ls { full_time: false }, scp: false, tar: false, dd: false, names: Vec::new() };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match (k, v) {
                ("home", v) if v.starts_with('/') => c.home = v.to_string(),
                ("list", "c") => c.list = List::StatC,
                ("list", "f") => c.list = List::StatF,
                ("list", "full") => c.list = List::Ls { full_time: true },
                ("scp", _) => c.scp = true,
                ("tar", _) => c.tar = true,
                ("dd", _) => c.dd = true,
                ("user" | "group", v) => {
                    if let Some((id, name)) = v.split_once(' ')
                        && let Ok(id) = id.parse()
                    {
                        c.names.push((k == "group", id, name.to_string()));
                    }
                }
                _ => {}
            }
        }
        c
    }

    fn name(&self, group: bool, id: u32) -> String {
        self.names.iter().find(|(g, i, _)| *g == group && *i == id).map(|n| n.2.clone()).unwrap_or_else(|| id.to_string())
    }
}

// ---- the session ---------------------------------------------------------------------

/// The shell side of a [`crate::sftp::Session`].
pub struct Shell {
    master: Master,
    caps: Arc<Caps>,
    slots: Semaphore,
    closed: Arc<AtomicBool>,
}

/// Joins script pieces and paths.
struct Script<'a>(&'a Master, Vec<u8>);

impl Script<'_> {
    fn add(mut self, text: &str) -> Self {
        self.1.extend(text.as_bytes());
        self
    }
    /// As it is, where a path would get `./` before a dash.
    fn text(mut self, text: &str) -> Self {
        self.1.extend(quote_text(&self.0.encode(text)));
        self
    }
    fn path(mut self, path: &str) -> Self {
        self.1.extend(self.0.quote(path));
        self
    }
}

impl Shell {
    /// Find out what the server offers (this logs in, if needed).
    pub(crate) async fn open(master: &Master, known: Option<Arc<Caps>>) -> Result<Shell> {
        let caps = match known {
            Some(c) => c,
            None => {
                let out = master.script(PROBE).await?;
                Arc::new(Caps::parse(&master.decode(&out.stdout)))
            }
        };
        Ok(Shell { master: master.clone(), caps, slots: Semaphore::new(PARALLEL), closed: Arc::default() })
    }

    pub(crate) fn caps(&self) -> Arc<Caps> {
        self.caps.clone()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// One tar stream is the quicker way to move a folder.
    pub(crate) fn has_tar(&self) -> bool {
        self.caps.tar
    }

    /// A large file can go over several connections. That needs exact file
    /// times too, to tell that they all lead to the same file.
    pub(crate) fn has_ranges(&self) -> bool {
        self.caps.dd && self.caps.list != List::Ls { full_time: false }
    }

    fn start(&self) -> Script<'_> {
        Script(&self.master, Vec::new())
    }

    /// Run a script; Err when it could not run or did not succeed.
    async fn run(&self, script: Script<'_>) -> Result<Vec<u8>> {
        let out = self.run_any(script).await?;
        if out.code != 0 {
            return Err(failure(out.code, &out.stderr));
        }
        Ok(out.stdout)
    }

    async fn run_any(&self, script: Script<'_>) -> Result<Output> {
        let _slot = self.slots.acquire().await?;
        let out = self.master.script(&script.1).await;
        if out.is_err() {
            self.closed.store(true, Ordering::Relaxed);
        }
        out
    }

    fn list_command(&self, follow: bool) -> &'static str {
        match (self.caps.list, follow) {
            (List::StatC, false) => "stat -c '%f|%s|%u|%g|%X|%Y|%U|%G|%n/' -- ",
            (List::StatC, true) => "stat -L -c '%f|%s|%u|%g|%X|%Y|%U|%G|%n/' -- ",
            (List::StatF, false) => "stat -f '%Xp|%z|%u|%g|%a|%m|%Su|%Sg|%N/' -- ",
            (List::StatF, true) => "stat -L -f '%Xp|%z|%u|%g|%a|%m|%Su|%Sg|%N/' -- ",
            (List::Ls { full_time: true }, false) => "ls -land --full-time -- ",
            (List::Ls { full_time: true }, true) => "ls -landL --full-time -- ",
            (List::Ls { full_time: false }, false) => "ls -land -- ",
            (List::Ls { full_time: false }, true) => "ls -landL -- ",
        }
    }

    fn parse(&self, out: &[u8]) -> Vec<DirEntry> {
        match self.caps.list {
            List::StatC | List::StatF => parse_stat(out),
            List::Ls { full_time } => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                out.split(|&b| b == b'\n').filter_map(|l| parse_ls(l, full_time, now, &self.caps)).collect()
            }
        }
    }

    pub(crate) async fn stat(&self, path: &str, follow: bool) -> Result<Attrs> {
        let out = self.run(self.start().add(self.list_command(follow)).path(path)).await?;
        self.parse(&out).into_iter().next().map(|e| e.attrs).context("unexpected output from stat")
    }

    /// Bytes that are free where `path` is, as `df` says.
    pub(crate) async fn free_space(&self, path: &str) -> Result<Option<u64>> {
        let out = self.run_any(self.start().add("df -Pk ").path(path).add(" 2>/dev/null")).await?;
        Ok(parse_df(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Attributes of what each path leads to (None: a broken link).
    pub(crate) async fn stat_many(&self, paths: &[String]) -> Result<Vec<Option<Attrs>>> {
        let mut found = std::collections::HashMap::new();
        for some in chunks(paths, |p| p.len()) {
            let mut s = self.start().add(self.list_command(true));
            for p in some {
                s = s.path(p).add(" ");
            }
            // Broken links make it fail; the others are printed all the same.
            let out = self.run_any(s).await?;
            found.extend(self.parse(&out.stdout).into_iter().map(|e| (e.raw_name, e.attrs)));
        }
        Ok(paths.iter().map(|p| {
            let raw = self.master.encode(p);
            let printed = if raw.first() == Some(&b'-') { [b"./", raw.as_slice()].concat() } else { raw };
            found.get(printed.as_slice()).cloned()
        }).collect())
    }

    pub(crate) async fn read_dir(&self, path: &str) -> Result<Vec<DirEntry>> {
        // `cd` does not say why it failed in every shell; ls does.
        let s = self.start().add("d=").path(path).add(
            "\nif cd \"$d\" 2>/dev/null; then\n[ -r . ] || { echo \"$d: Permission denied\" >&2; (exit 1); }\nelse ls -ld \"$d/.\" >&2; (exit 1); fi && ",
        );
        let s = match self.caps.list {
            // A file can vanish between find and stat: no error for that.
            List::StatC => s.add("{ find . ! -name . -prune -exec stat -c '%f|%s|%u|%g|%X|%Y|%U|%G|%n/' {} + 2>/dev/null; :; }"),
            List::StatF => s.add("{ find . ! -name . -prune -exec stat -f '%Xp|%z|%u|%g|%a|%m|%Su|%Sg|%N/' {} + 2>/dev/null; :; }"),
            List::Ls { full_time: true } => s.add("ls -lan --full-time"),
            List::Ls { full_time: false } => s.add("ls -lan"),
        };
        let out = self.run(s).await.with_context(|| format!("listing {path}"))?;
        Ok(self
            .parse(&out)
            .into_iter()
            .map(|mut e| {
                if e.raw_name.starts_with(b"./") {
                    e.raw_name = e.raw_name.slice(2..);
                    e.name = String::from_utf8_lossy(&e.raw_name).into_owned();
                }
                e
            })
            .filter(|e| e.name != "." && e.name != ".." && !e.name.is_empty())
            .collect())
    }

    pub(crate) async fn realpath(&self, path: &str) -> Result<String> {
        if path.is_empty() || path == "." {
            return Ok(self.caps.home.clone());
        }
        let s = self.start().add("p=").path(path).add(
            "\nif [ -d \"$p\" ]; then cd \"$p\" && pwd -P\nelse ls -ld \"$p\" >/dev/null && cd \"$(dirname \"$p\")\" && printf '%s/%s\\n' \"$(pwd -P)\" \"$(basename \"$p\")\"; fi",
        );
        let out = self.run(s).await.with_context(|| format!("realpath {path}"))?;
        let out = out.strip_suffix(b"\n").unwrap_or(&out);
        Ok(self.master.decode(out).replacen("//", "/", 1))
    }

    pub(crate) async fn readlink(&self, path: &str) -> Result<String> {
        let out = self.run(self.start().add("readlink ").path(path)).await?;
        Ok(self.master.decode(out.strip_suffix(b"\n").unwrap_or(&out)))
    }

    pub(crate) async fn symlink(&self, target: &str, path: &str) -> Result<()> {
        self.run(self.start().add("ln -s -- ").text(target).add(" ").path(path)).await.map(|_| ())
    }

    pub(crate) async fn make_file(&self, path: &str) -> Result<()> {
        self.run(self.start().add("set -C; : > ").path(path)).await.map(|_| ())
    }

    pub(crate) async fn mkdir(&self, path: &str) -> Result<()> {
        self.run(self.start().add("mkdir ").path(path)).await.map(|_| ())
    }

    /// Create folders with their parents; existing ones are fine.
    pub(crate) async fn mkdirs(&self, paths: &[String]) -> Result<()> {
        for some in chunks(paths, |p| p.len()) {
            let mut s = self.start().add("mkdir -p");
            for p in some {
                s = s.add(" ").path(p);
            }
            self.run(s).await?;
        }
        Ok(())
    }

    pub(crate) async fn remove(&self, path: &str) -> Result<()> {
        self.run(self.start().add("rm ").path(path)).await.map(|_| ())
    }

    pub(crate) async fn rmdir(&self, path: &str) -> Result<()> {
        self.run(self.start().add("rmdir ").path(path)).await.map(|_| ())
    }

    pub(crate) async fn remove_tree(&self, path: &str) -> Result<()> {
        // -f is silent about a missing path: ls says it.
        let s = self.start().add("p=").path(path).add("\nls -ld \"$p\" >/dev/null && rm -rf \"$p\"");
        self.run(s).await.map(|_| ())
    }

    /// Rename, replacing a file (or an empty folder) like rename(2); plain
    /// `mv` would move into an existing folder.
    pub(crate) async fn rename(&self, from: &str, to: &str) -> Result<()> {
        let s = self.start().add("a=").path(from).add("\nb=").path(to).add(
            "\nls -ld \"$a\" >/dev/null || exit_code=1\n\
             if [ -z \"$exit_code\" ] && [ -d \"$b\" ]; then\n\
             if [ -h \"$b\" ]; then rm \"$b\" || exit_code=1\n\
             elif [ -d \"$a\" ] && [ ! -h \"$a\" ]; then rmdir \"$b\" || exit_code=1\n\
             else echo \"$b: Is a directory\" >&2; exit_code=1; fi; fi\n\
             [ -z \"$exit_code\" ] && mv -f \"$a\" \"$b\"",
        );
        self.run(s).await.map(|_| ())
    }

    pub(crate) async fn setstat(&self, path: &str, a: &Attrs) -> Result<()> {
        let mut s = self.start().add("p=").path(path).add("\n:");
        if let (Some(u), Some(g)) = (a.uid, a.gid) {
            s = s.add(&format!(" && chown {u}:{g} \"$p\""));
        }
        if let Some(m) = a.permissions {
            s = s.add(&format!(" && chmod {:o} \"$p\"", m & 0o7777));
        }
        if let Some(t) = a.mtime {
            s = s.add(&format!(" && {{ {}; }}", touch(t as i64)));
        }
        self.run(s).await.map(|_| ())
    }

    // ---- file data -------------------------------------------------------------------

    /// Copy a remote file into `file`; returns its size.
    pub(crate) async fn get(&self, remote: &str, file: &File, progress: &Progress) -> Result<u64> {
        let _slot = self.slots.acquire().await?;
        let scp = self.caps.scp;
        let mut t = self.transfer(remote, if scp { "exec scp -f \"$p\"" } else { "exec cat \"$p\"" }).await?;
        let r = async {
            if !scp {
                let n = t.receive(file, u64::MAX, progress).await?;
                return Ok(n);
            }
            t.acknowledge().await?;
            let size = loop {
                let line = t.message().await?;
                match line.split_first() {
                    // Times are taken from the listing.
                    Some((b'T', _)) => t.acknowledge().await?,
                    Some((b'C', rest)) => {
                        let text = String::from_utf8_lossy(rest).into_owned();
                        break text.split(' ').nth(1).and_then(|s| s.parse::<u64>().ok()).context("unexpected answer from scp")?;
                    }
                    _ => bail!("unexpected answer from scp"),
                }
            };
            t.acknowledge().await?;
            let n = t.receive(file, size, progress).await?;
            if n < size {
                // All files that were on their way end so: none of them is at fault.
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "connection closed").into());
            }
            t.status().await?;
            t.acknowledge().await?;
            Ok(n)
        }
        .await;
        t.finish(r).await
    }

    /// Copy `file` (`size` bytes) to a remote file, replacing its content. A
    /// new file gets `mode` less the server's umask; an old one keeps its own.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn put(&self, file: &File, size: u64, mode: u32, mtime: Option<u32>, remote: &str, temporary: bool, progress: &Progress) -> Result<()> {
        let _slot = self.slots.acquire().await?;
        let scp = self.caps.scp;
        let name = temporary.then(|| self.temp_name(remote));
        let q = name.as_ref().map_or(remote.to_string(), |n| beside(remote, &n.name));
        let copy = if scp { "scp -t \"$q\"" } else { "cat >\"$q\"" };
        // An upload that ends early must not look complete, so its size is checked.
        let body = format!("{LOOK}{}{copy} || {{ [ \"$q\" = \"$p\" ] || rm -f \"$q\"; exit 1; }}; {}exit 0", create(mode), commit(size, mode, mtime));
        let line = command_line_on(&[('p', &self.master.encode(remote)), ('q', &self.master.encode(&q))], &body);
        let mut t = self.begin(line, true, true).await?;
        let r = async {
            if scp {
                t.status().await?;
                // The name does not matter: the target is a file.
                t.send(format!("C{:04o} {size} file\n", mode & 0o777).as_bytes()).await?;
                t.status().await?;
            }
            t.send_file(file, size, progress).await?;
            if scp {
                t.acknowledge().await?;
                t.status().await?;
            }
            Ok(())
        }
        .await;
        t.finish(r).await
    }

    fn temp_name(&self, remote: &str) -> TempName {
        let t = self.master.target();
        TempName::new(&format!("{:?}{}{:?}\0{}", t.user, t.host, t.port, split_remote(remote).0), split_remote(remote).1)
    }

    /// Make the file for an upload that has several streams: its path, which is
    /// `remote` itself where it has to be written in place.
    pub(crate) async fn prepare(&self, remote: &str, mode: u32, temporary: bool) -> Result<(String, Option<TempName>)> {
        let name = temporary.then(|| self.temp_name(remote));
        let q = name.as_ref().map_or(remote.to_string(), |n| beside(remote, &n.name));
        let s = self.start().add("p=").path(remote).add("\nq=").path(&q).add("\n(").add(LOOK).add(&create(mode)).add("[ \"$q\" = \"$p\" ] || echo temp)");
        let temp = !self.run(s).await?.is_empty();
        Ok(if temp { (q, name) } else { (remote.into(), None) })
    }

    /// The file at `path` is complete: it gets its mode, time and name.
    pub(crate) async fn commit(&self, path: &str, remote: &str, size: u64, mode: u32, mtime: Option<u32>) -> Result<()> {
        let s = self.start().add("p=").path(remote).add("\nq=").path(path).add("\n(w=$q; ").add(LOOK).add("q=$w; ").add(&commit(size, mode, mtime)).add(":)");
        self.run(s).await.map(|_| ())
    }

    /// The SHA-1 of parts of a file, given in units of 1 MiB (start and count).
    /// Shorter when the server can't tell.
    pub(crate) async fn sums(&self, path: &str, parts: &[(u64, u64)]) -> Result<Vec<String>> {
        Ok(sums_in(&self.run(sums_of(self.start(), path, parts)).await?))
    }

    pub(crate) async fn transfer(&self, path: &str, body: &str) -> Result<Transfer> {
        self.begin(command_line(&self.master.encode(path), body), true, false).await
    }

    /// The same on this session's own connection.
    pub(crate) async fn transfer_here(&self, path: &str, body: &str) -> Result<Transfer> {
        let command = command_line(&self.master.encode(path), body);
        self.master.log_command(&command);
        self.begin(command, false, false).await
    }

    /// With `bulk` on a connection for file data. One that is an `upload` ends with its input.
    async fn begin(&self, command: Vec<u8>, bulk: bool, upload: bool) -> Result<Transfer> {
        let (master, closed) = (self.master.clone(), self.closed.clone());
        start(async move {
            let mut channel = if bulk { master.open_bulk(&command).await? } else { master.open_exec(&command).await? };
            let errors = channel.watch_stderr();
            let stdin = channel.stdin.take().context("stdin")?;
            let mut stdout = channel.stdout.take().context("stdout")?;
            let Some(before) = skip_to_marker(&mut stdout).await? else {
                let code = channel.wait().await?;
                closed.store(true, Ordering::Relaxed);
                return Err(not_run(code, &errors.finish().await));
            };
            let t = Transfer { channel, errors, stdin, stdout, buf: Vec::new(), remote: Remote::new(&master, &before) };
            Ok(if upload { t.upload() } else { t })
        })
        .await
    }
}

/// The commands of [`Shell::sums`].
fn sums_of<'a>(s: Script<'a>, path: &str, parts: &[(u64, u64)]) -> Script<'a> {
    let mut s = s.add("p=").path(path).add("\n");
    for (at, n) in parts {
        s = s.add(&format!("dd if=\"$p\" bs=1048576 skip={at} count={n} 2>/dev/null | sha1sum\n"));
    }
    s.add(":\n")
}

fn sums_in(out: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(out).lines().filter_map(|l| l.split_whitespace().next()).map(String::from).collect()
}

/// The same as [`Shell::sums`] where the files are seen over SFTP.
pub(crate) async fn sums(master: &Master, path: &str, parts: &[(u64, u64)]) -> Result<Vec<String>> {
    Ok(sums_in(&master.exec(sums_of(Script(master, Vec::new()), path, parts).1).await?))
}

// The three steps of an upload to `$p`: LOOK, `create` and `commit`. `$q` is the
// temporary file, or the same as `$p` in place. Each ends with "; ".

/// May a new file take the place of `$p`? Not when that is a link, special, has
/// further names, an access list or another owner. `$keep` is its mode as `ls`
/// writes it, `$gid` its group and `$other` is set when new files get another one.
pub(crate) const LOOK: &str = "[ -d \"$p\" ] && { echo \"$p: Is a directory\" >&2; exit 1; }; set -f; keep=; gid=; other=; \
    if [ -h \"$p\" ]; then q=$p; elif [ -e \"$p\" ]; then set -- $(LC_ALL=C ls -ldn \"$p\"); keep=$1; gid=$4; \
    case \"$1/$2\" in -*[+sStT]*) q=$p ;; -*/1) i=$(id); case \"$i\" in uid=$3[\\(\\ ]*) ;; *) q=$p ;; esac; \
    case \"$i\" in *\\ gid=$4[\\(\\ ]*) ;; *) other=1 ;; esac ;; *) q=$p ;; esac; fi; ";

/// An empty file, never open for more users than at the end.
fn create(mode: u32) -> String {
    // The umask of a new file. Its owner has to write it, whatever its mode is.
    let mask = format!("$(printf %o $((0777 & ~(0{:o} & ~$m))))", mode & 0o777 | 0o600);
    format!(
        "m=$(umask); [ \"$q\" = \"$p\" ] || {{ [ ! -e \"$q\" ] || rm -f \"$q\"; [ -z \"$keep\" ] && u={mask} || u=077; \
         (umask $u; set -C; : >\"$q\") 2>/dev/null && {{ [ -z \"$other\" ] || chgrp \"$gid\" \"$q\" 2>/dev/null; }} || {{ rm -f \"$q\"; q=$p; }}; }}; \
         [ \"$q\" = \"$p\" ] && {{ n=; [ -e \"$p\" ] || n=1; [ -z \"$n\" ] || umask {mask}; : >\"$p\" || exit 1; umask $m; \
         [ -z \"$n\" ] || {}; }}; ",
        if needs_chmod(mode) { format!("chmod {} \"$p\"", new_mode(mode)) } else { ":".into() }
    )
}

/// Is a new file's mode more than a umask can give?
fn needs_chmod(mode: u32) -> bool {
    mode & 0o111 != 0 || mode & 0o600 != 0o600
}

/// A new file's mode: the source's less the umask `$m`.
fn new_mode(mode: u32) -> String {
    format!("$(printf %o $((0{:o} & ~$m)))", mode & 0o777)
}

fn commit(size: u64, mode: u32, mtime: Option<u32>) -> String {
    let time = mtime.map(|t| format!("(p=$q; {}); ", touch(t as i64))).unwrap_or_default();
    let new = if needs_chmod(mode) { format!("chmod {} \"$q\"", new_mode(mode)) } else { ":".into() };
    format!(
        "l=; [ \"$q\" = \"$p\" ] && l=L; set -- $(LC_ALL=C ls -ldn$l \"$q\"); [ \"$5\" = {size} ] || {{ [ \"$q\" = \"$p\" ] || rm -f \"$q\"; \
         echo \"the server has $5 of {size} bytes\" >&2; exit 1; }}; m=$(umask); \
         [ \"$q\" = \"$p\" ] || {{ if [ -z \"$keep\" ]; then {new}; else {{ [ \"$4\" = \"$gid\" ] || chgrp \"$gid\" \"$q\"; }} && \
         chmod $(echo \"$keep\" | sed \"s/^.\\(...\\)\\(...\\)\\(...\\).*/u=\\1,g=\\2,o=\\3/; s/-//g\") \"$q\"; fi; }} || {{ rm -f \"$q\"; exit 1; }}; \
         {time}[ \"$q\" = \"$p\" ] || mv -f \"$q\" \"$p\" || {{ rm -f \"$q\"; exit 1; }}; ",
    )
}

/// Set a file's time: `@seconds` (GNU, BusyBox), else the POSIX form.
fn touch(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    format!(
        "touch -d @{t} \"$p\" 2>/dev/null || TZ=UTC0 touch -t {y:04}{m:02}{d:02}{:02}{:02}.{:02} \"$p\" 2>/dev/null || :",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// Slices of `items` whose names fit one command line.
pub(crate) fn chunks<T>(items: &[T], len: impl Fn(&T) -> usize) -> Vec<&[T]> {
    let mut out = Vec::new();
    let (mut start, mut total) = (0, 0);
    for (i, it) in items.iter().enumerate() {
        let n = len(it) + 8;
        if total + n > MAX_NAMES && i > start {
            out.push(&items[start..i]);
            (start, total) = (i, 0);
        }
        total += n;
    }
    if start < items.len() {
        out.push(&items[start..]);
    }
    out
}

// ---- one scp or cat process ------------------------------------------------------------

pub(crate) struct Transfer {
    channel: Channel,
    errors: Stderr,
    stdin: Writer,
    stdout: Reader,
    buf: Vec<u8>,
    remote: Remote,
}

/// Bytes moved between two looks at pause, stop and the speed limit.
pub(crate) const BLOCK: usize = 256 * 1024;

impl Transfer {
    /// The end of its input ends it, and lets it tidy up.
    pub(crate) fn upload(mut self) -> Self {
        self.remote.ended();
        self
    }

    /// The rest is not needed.
    pub(crate) async fn stop(self) {
        let Transfer { channel, errors, stdin, stdout, remote, .. } = self;
        // Output that nobody reads would hold up the connection, and with it the request to stop.
        drop((channel, errors, stdin, stdout));
        remote.stop().await;
    }

    async fn send(&mut self, data: &[u8]) -> Result<()> {
        self.stdin.write_all(data).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn acknowledge(&mut self) -> Result<()> {
        self.send(&[0]).await
    }

    async fn line(&mut self) -> Result<Vec<u8>> {
        let mut line = Vec::new();
        loop {
            match self.stdout.read_u8().await? {
                b'\n' => return Ok(line),
                b if line.len() < 65536 => line.push(b),
                _ => bail!("unexpected answer from scp"),
            }
        }
    }

    /// The other side's status byte: 0, or 1 or 2 and a message.
    async fn status(&mut self) -> Result<()> {
        match self.stdout.read_u8().await? {
            0 => Ok(()),
            1 | 2 => {
                let line = self.line().await?;
                Err(failure(1, String::from_utf8_lossy(&line).trim_start_matches("scp: ")))
            }
            _ => bail!("unexpected answer from scp"),
        }
    }

    /// A control line, or the error sent in its place.
    async fn message(&mut self) -> Result<Vec<u8>> {
        let line = self.line().await?;
        match line.first() {
            Some(1 | 2) => Err(failure(1, String::from_utf8_lossy(&line[1..]).trim_start_matches("scp: "))),
            _ => Ok(line),
        }
    }

    /// `n` bytes into `file` at `at`; less at the end of the stream.
    pub(crate) async fn receive_block(&mut self, file: &File, at: u64, n: usize, progress: &Progress) -> Result<usize> {
        self.buf.resize(BLOCK, 0);
        let mut got = 0;
        while got < n {
            let m = self.stdout.read(&mut self.buf[..n - got]).await?;
            if m == 0 {
                break;
            }
            // Not an io::Error of the stream: see finish.
            file.write_all_at(&self.buf[..m], at + got as u64).map_err(|e| anyhow::anyhow!("writing the local file: {e}"))?;
            got += m;
            progress.add(m as u64);
        }
        Ok(got)
    }

    pub(crate) async fn send_block(&mut self, file: &File, at: u64, n: usize, progress: &Progress) -> Result<()> {
        self.buf.resize(BLOCK, 0);
        file.read_exact_at(&mut self.buf[..n], at).map_err(|e| anyhow::anyhow!("reading the local file: {e}"))?;
        self.stdin.write_all(&self.buf[..n]).await?;
        progress.add(n as u64);
        Ok(())
    }

    /// Up to `size` bytes of data; less at the end of the stream.
    async fn receive(&mut self, file: &File, size: u64, progress: &Progress) -> Result<u64> {
        let mut at = 0u64;
        while at < size {
            progress.gate().await?;
            let want = (size - at).min(BLOCK as u64) as usize;
            let n = self.receive_block(file, at, want, progress).await?;
            at += n as u64;
            if n < want {
                break;
            }
        }
        Ok(at)
    }

    async fn send_file(&mut self, file: &File, size: u64, progress: &Progress) -> Result<()> {
        let mut at = 0u64;
        while at < size {
            progress.gate().await?;
            let n = (size - at).min(BLOCK as u64) as usize;
            self.send_block(file, at, n, progress).await?;
            at += n as u64;
        }
        self.stdin.flush().await?;
        Ok(())
    }

    /// Close the stream, wait for the command, and pick the error that says most.
    pub(crate) async fn finish<T>(self, result: Result<T>) -> Result<T> {
        let Transfer { mut channel, errors, mut stdin, stdout, mut remote, .. } = self;
        match &result {
            Err(e) if crate::transfer::is_cancelled(e) || e.is::<crate::sftp::StatusError>() => return result,
            // Our side failed: ending the channel stops the command.
            Err(e) if !e.is::<std::io::Error>() => return result,
            _ => {}
        }
        let _ = stdin.shutdown().await;
        drop(stdin);
        drop(stdout);
        let code = channel.wait().await?;
        remote.ended();
        if code == 0 {
            return result;
        }
        let text = errors.finish().await;
        if code == 255 {
            return Err(not_run(code, &text));
        }
        let text = text.trim_start_matches("scp: ").trim_start_matches("cat: ");
        Err(failure(code, text))
    }
}

// ---- parsing ---------------------------------------------------------------------------

/// Records "mode|size|uid|gid|atime|mtime|user|group|name/\n" (no name holds a slash and a newline together).
fn parse_stat(out: &[u8]) -> Vec<DirEntry> {
    let mut entries = Vec::new();
    let mut rest = out;
    while !rest.is_empty() {
        let end = find(rest, b"/\n").unwrap_or(rest.len());
        let record = &rest[..end];
        rest = rest.get(end + 2..).unwrap_or(&[]);
        let f: Vec<&[u8]> = record.splitn(9, |&b| b == b'|').collect();
        let [mode, size, uid, gid, atime, mtime, user, group, name] = f[..] else { continue };
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let Ok(mode) = u32::from_str_radix(text(mode).trim_start_matches("0x"), 16) else { continue };
        let time = |b: &[u8]| text(b).parse::<i64>().ok().map(|t| t.clamp(0, u32::MAX as i64) as u32);
        let attrs = Attrs {
            size: text(size).parse().ok(),
            uid: text(uid).parse().ok(),
            gid: text(gid).parse().ok(),
            permissions: Some(mode),
            atime: time(atime),
            mtime: time(mtime),
        };
        entries.push(entry(name, attrs, &text(user), &text(group)));
    }
    entries
}

fn entry(name: &[u8], attrs: Attrs, user: &str, group: &str) -> DirEntry {
    let text = String::from_utf8_lossy(name).into_owned();
    // As in an SFTP listing: owner and group are its third and fourth words.
    let word = |s: &str| s.replace(char::is_whitespace, "_");
    let long_name = format!("{} 1 {} {} {} {text}", mode_text(attrs.permissions.unwrap_or(0)), word(user), word(group), attrs.size.unwrap_or(0));
    DirEntry { name: text, raw_name: Bytes::copy_from_slice(name), long_name, attrs }
}

fn mode_text(mode: u32) -> String {
    let kind = match mode & 0o170000 {
        0o040000 => 'd',
        0o120000 => 'l',
        0o060000 => 'b',
        0o020000 => 'c',
        0o010000 => 'p',
        0o140000 => 's',
        _ => '-',
    };
    let mut s = String::from(kind);
    for (i, c) in "rwxrwxrwx".chars().enumerate() {
        s.push(if mode & (0o400 >> i) != 0 { c } else { '-' });
    }
    s
}

/// "drwxr-xr-x" (and s, S, t, T) as mode bits.
fn parse_mode(s: &[u8]) -> Option<u32> {
    let kind = match s.first()? {
        b'd' => 0o040000,
        b'l' => 0o120000,
        b'b' => 0o060000,
        b'c' => 0o020000,
        b'p' => 0o010000,
        b's' => 0o140000,
        b'-' => 0o100000,
        _ => return None,
    };
    let mut mode = kind;
    for (i, &c) in s.get(1..10)?.iter().enumerate() {
        let bit = 0o400 >> i;
        let special = [0o4000, 0o2000, 0o1000][i / 3];
        mode |= match c {
            b'-' => 0,
            b'r' | b'w' | b'x' => bit,
            b's' | b't' => bit | special,
            b'S' | b'T' => special,
            _ => return None,
        };
    }
    Some(mode)
}

/// A line of `ls -lan` (LC_ALL=C, TZ=UTC0). None for "total 12" and the like.
fn parse_ls(line: &[u8], full_time: bool, now: i64, caps: &Caps) -> Option<DirEntry> {
    let mut at = 0;
    let mut next = || -> Option<&[u8]> {
        while line.get(at) == Some(&b' ') {
            at += 1;
        }
        let start = at;
        while line.get(at).is_some_and(|&b| b != b' ') {
            at += 1;
        }
        (at > start).then(|| &line[start..at])
    };
    let mode = parse_mode(next()?)?;
    let _links = next()?;
    let uid: u32 = std::str::from_utf8(next()?).ok()?.parse().ok()?;
    let gid: u32 = std::str::from_utf8(next()?).ok()?.parse().ok()?;
    let size = next()?;
    // A device has "major, minor" here.
    let size: u64 = if matches!(mode & 0o170000, 0o060000 | 0o020000) {
        if size.ends_with(b",") {
            next()?;
        }
        0
    } else {
        std::str::from_utf8(size).ok()?.parse().ok()?
    };
    let words = [next()?, next()?, next()?].map(|w| String::from_utf8_lossy(w).into_owned());
    let mtime = if full_time { parse_full_time(&words)? } else { parse_short_time(&words, now)? };
    let mut name = line.get(at + 1..)?;
    if mode & 0o170000 == 0o120000 {
        // "name -> target": the size is the target's length.
        let arrow = name.len().checked_sub(4).and_then(|n| n.checked_sub(usize::try_from(size).ok()?)).filter(|&i| name[i..].starts_with(b" -> ")).or_else(|| find(name, b" -> "));
        if let Some(i) = arrow {
            name = &name[..i];
        }
    }
    let attrs = Attrs { size: Some(size), uid: Some(uid), gid: Some(gid), permissions: Some(mode), atime: None, mtime: Some(mtime.clamp(0, u32::MAX as i64) as u32) };
    Some(entry(name, attrs, &caps.name(false, uid), &caps.name(true, gid)))
}

/// ["2026-01-31", "12:34:56" or "12:34:56.789", "+0000"].
fn parse_full_time(w: &[String; 3]) -> Option<i64> {
    let mut d = w[0].splitn(3, '-').map(|v| v.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    Some(day_start(y, m, day)? + clock(w[1].split('.').next()?)?)
}

/// ["Jan", "31", "12:34"] (the last months) or ["Jan", "31", "2025"].
fn parse_short_time(w: &[String; 3], now: i64) -> Option<i64> {
    let m = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == w[0])? as i64 + 1;
    let day: i64 = w[1].parse().ok()?;
    if let Ok(y) = w[2].parse::<i64>() {
        return day_start(y, m, day);
    }
    let (year, _, _) = civil_from_days(now.div_euclid(86400));
    let t = day_start(year, m, day)? + clock(&w[2])?;
    // Without a year the date is in the past (a day's grace for the clocks).
    Some(if t > now + 86400 { day_start(year - 1, m, day)? + clock(&w[2])? } else { t })
}

/// "12:34" or "12:34:56" in seconds.
fn clock(s: &str) -> Option<i64> {
    let mut t = 0;
    let mut n = 0;
    for part in s.split(':') {
        t = t * 60 + i64::from(part.parse::<u16>().ok()?);
        n += 1;
        if n > 3 {
            return None;
        }
    }
    match n {
        2 => Some(t * 60),
        3 => Some(t),
        _ => None,
    }
}

/// The Unix time when a day begins. A server can send any number.
fn day_start(y: i64, m: i64, d: i64) -> Option<i64> {
    ((0..100_000).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d) * 86400)
}

/// Days since 1970-01-01 of a Gregorian date, and back (Howard Hinnant's algorithms).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// "Filesystem 1024-blocks Used Available Capacity Mounted on" and a line of it.
fn parse_df(out: &str) -> Option<u64> {
    let words: Vec<&str> = out.lines().nth(1)?.split_whitespace().collect();
    // The name before it can have spaces.
    let percent = words.iter().position(|w| w.strip_suffix('%').is_some_and(|n| n.parse::<u32>().is_ok())).filter(|i| *i >= 4)?;
    words[percent - 1].parse::<u64>().ok()?.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command's message can arrive after its output and its exit status.
    #[cfg(unix)]
    #[tokio::test]
    async fn late_messages() {
        for (script, code, message) in [("rm /shellship/nope", 1, "No such file"), ("echo why >&2; false", 1, "why"), ("true", 0, "")] {
            let done = std::process::Command::new("sh").arg("-c").arg(std::str::from_utf8(&framed(script.as_bytes())).unwrap()).output().unwrap();
            let (mut late, stderr) = tokio::io::duplex(4096);
            let exit = async move {
                late.write_all(&done.stderr).await?;
                Ok(done.status.code().unwrap())
            };
            let channel = Channel::new(Box::new(tokio::io::sink()), Box::new(std::io::Cursor::new(done.stdout)), Box::new(stderr), exit);
            let out = finished(channel.output(b"").await.unwrap()).unwrap();
            assert_eq!(out.code, code, "{script}");
            assert!(out.stderr.contains(message), "{script}: {:?}", out.stderr);
        }
    }

    #[test]
    fn damaged_listings() {
        let caps = Caps::parse("home=/home/u\nlist=full\nscp=1\nuser=1000 u\ngroup=1000 g\n");
        let samples: Vec<Vec<u8>> = [
            &b"81a4|12|1000|1000|1700000000|1700000001|u|g|name/\n41ed|4096|0|0|1|2|root|root|a dir/\n"[..],
            b"-rw-r--r-- 1 1000 1000 12 2026-01-02 03:04:05.000000000 +0100 name",
            b"lrwxrwxrwx 1 0 0 4 Jan  2 03:04 a -> b",
            b"crw-rw-rw- 1 0 0 1, 3 Jan  2 2024 null",
            b"home=/x\nlist=c\nuser=0 root\n",
        ].iter().map(|s| s.to_vec()).collect();
        crate::noise::damaged(&samples, 200_000, |d| {
            parse_stat(d);
            parse_ls(d, true, 1_700_000_000, &caps);
            parse_ls(d, false, 1_700_000_000, &caps);
            Caps::parse(&String::from_utf8_lossy(d));
        });
    }

    fn caps() -> Caps {
        Caps::parse("home=/root\nlist=ls\nuser=0 root\ngroup=0 wheel\nuser=1000 ann\nscp=1\n")
    }

    #[test]
    fn words() {
        assert_eq!(quote_path(b"/a b/it's"), br"'/a b/it'\''s'");
        assert_eq!(quote_path(b"-rf"), b"'./-rf'");
        assert_eq!(quote_path(b""), b"'.'");
        let c = String::from_utf8(command_line("/é 'x'!\n".as_bytes(), "exec cat \"$p\"")).unwrap();
        assert_eq!(c, r#"exec sh -c 'kill -0 -$$ 2>/dev/null || echo "SHELLSHIP-PID $$"; printf "SHELLSHIP-BEGIN\n"; p=$(printf "/\303\251\040\047x\047\041\012x"); p=${p%x}; exec cat "$p"'"#);
    }

    #[cfg(unix)]
    #[test]
    fn command_lines_in_a_shell() {
        for path in ["/tmp", "a b", "-x", "it's", "100%", "back\\slash", "new\nline\n", "é!", "$HOME`id`", ""] {
            let line = String::from_utf8(command_line(path.as_bytes(), "printf %s \"$p\"")).unwrap();
            let out = std::process::Command::new("sh").arg("-c").arg(line).output().unwrap();
            let want = match path {
                "" => ".".to_string(),
                "-x" => "./-x".to_string(),
                p => p.to_string(),
            };
            let text = String::from_utf8(out.stdout).unwrap();
            assert_eq!(text.split_once("SHELLSHIP-BEGIN\n").unwrap().1, want);
        }
    }

    #[test]
    fn dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        for d in [-1, 0, 58, 59, 60, 11016, 11017, 20809, 40000] {
            let (y, m, day) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, day), d);
        }
        // 2026-01-10: "Dec 31" without a year is last year's, "Jan  9" this year's.
        let now = days_from_civil(2026, 1, 10) * 86400;
        let short = |a: &str, b: &str, c: &str| parse_short_time(&[a.into(), b.into(), c.into()], now).unwrap();
        assert_eq!(short("Dec", "31", "23:59"), days_from_civil(2025, 12, 31) * 86400 + 86340);
        assert_eq!(short("Jan", "9", "00:01"), days_from_civil(2026, 1, 9) * 86400 + 60);
        assert_eq!(short("Feb", "29", "2024"), days_from_civil(2024, 2, 29) * 86400);
        assert!(touch(1_000_000_000).contains("touch -t 200109090146.40 "));
    }

    #[test]
    fn stat_records() {
        let out = b"81a4|12|1000|1000|5|1000000000|ann|users|./a|b\nc/\n41ed|0|0|0|5|-3|root|DOM\\Domain Users|./d/\n";
        let e = parse_stat(out);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].name, "./a|b\nc");
        assert_eq!((e[0].attrs.size, e[0].attrs.mtime, e[0].attrs.is_file()), (Some(12), Some(1_000_000_000), true));
        assert!(e[1].attrs.is_dir());
        assert_eq!(e[1].attrs.mtime, Some(0));
        assert_eq!(e[1].long_name.split_whitespace().nth(3), Some("DOM\\Domain_Users"));
    }

    #[test]
    fn ls_lines() {
        let c = caps();
        let now = days_from_civil(2026, 6, 1) * 86400;
        let p = |l: &str, full| parse_ls(l.as_bytes(), full, now, &c);
        assert!(p("total 12", false).is_none());
        let d = p("drwxr-xr-x    2 0        0             4096 Jan  1  2024 with  two spaces", false).unwrap();
        assert_eq!(d.name, "with  two spaces");
        assert!(d.attrs.is_dir());
        assert_eq!(d.attrs.mtime, Some((days_from_civil(2024, 1, 1) * 86400) as u32));
        assert!(d.long_name.contains(" root wheel "));
        let l = p("lrwxrwxrwx    1 1000     1000             6 May 31 10:20 a -> b -> c -> d", false).unwrap();
        assert_eq!(l.name, "a -> b");
        assert!(l.attrs.is_symlink());
        let f = p("-rwsr-xr-T  1 1000 1000 7 2025-12-15 12:00:01.500000000 +0000 f", true).unwrap();
        assert_eq!(f.attrs.permissions, Some(0o105754));
        assert_eq!(f.attrs.mtime, Some((days_from_civil(2025, 12, 15) * 86400 + 43201) as u32));
        let n = p("crw-rw-rw-    1 0        0           1,   3 May 31 10:20 null", false).unwrap();
        assert_eq!((n.name.as_str(), n.attrs.size), ("null", Some(0)));
    }

    #[test]
    fn name_chunks() {
        let v: Vec<String> = (0..10).map(|_| "x".repeat(20_000)).collect();
        let c = chunks(&v, |s| s.len());
        assert_eq!(c.iter().map(|c| c.len()).sum::<usize>(), 10);
        assert!(c.iter().all(|c| c.len() <= 3));
        assert!(chunks(&Vec::<String>::new(), |s| s.len()).is_empty());
        assert_eq!(chunks(&["x".repeat(100_000)], |s| s.len()).len(), 1);
    }

    #[test]
    fn free_space_in_df() {
        let head = "Filesystem 1024-blocks Used Available Capacity Mounted on\n";
        assert_eq!(parse_df(&format!("{head}/dev/sda1 100 40 60 40% /\n")), Some(60 << 10));
        assert_eq!(parse_df(&format!("{head}my share 100 40 7 40% /a 5% b\n")), Some(7 << 10));
        assert_eq!((parse_df(""), parse_df(head), parse_df(&format!("{head}none - - - - /x\n"))), (None, None, None));
    }
}
