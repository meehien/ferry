//! `shellship-cli`: ShellShip's engine from the command line (tests, scripting, benchmarks).

mod out;
mod sync;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use shellship_core::log::{CONNECTIONS, Level};
use shellship_core::ssh::{Engine, Master, Protocol, Target};
use shellship_core::transfer::{self, Options, Pool, Progress};
use shellship_core::{sftp::Session, tarstream};
use tokio::sync::Notify;

use out::{Exit, Json, LogFile, Out, code, code_of, done, plain};

#[derive(Parser)]
#[command(name = "shellship-cli", version, about = "ShellShip's SFTP engine on the command line")]
struct Cli {
    /// Host as for ssh: an alias from ~/.ssh/config, host or user@host.
    host: String,
    #[arg(short, long)]
    port: Option<u16>,
    /// Extra ssh option (like ssh -o), may be repeated.
    #[arg(short = 'o', long = "ssh-option")]
    ssh_options: Vec<String>,
    /// auto, sftp or scp.
    #[arg(long, default_value = "auto", value_parser = ["auto", "sftp", "scp"])]
    protocol: String,
    /// What carries the connection: auto (OpenSSH where installed), openssh or builtin.
    #[arg(long, default_value = "auto", value_parser = ["auto", "openssh", "builtin"])]
    engine: String,
    /// Print throughput when done.
    #[arg(long)]
    stats: bool,
    /// Never ask, for example for a password. This is always so without a terminal.
    #[arg(long, global = true)]
    batch: bool,
    /// Print one JSON object per line.
    #[arg(long, global = true)]
    json: bool,
    /// Add what happens to this file.
    #[arg(long, global = true, value_name = "FILE")]
    log: Option<PathBuf>,
    /// What the log has about the connection.
    #[arg(long, global = true, default_value = "normal", value_parser = ["errors", "normal", "details", "debug"])]
    log_level: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Args, Clone)]
struct Tune {
    /// Requests in flight per file and channel.
    #[arg(long, default_value_t = 64)]
    requests: usize,
    /// Bytes per request (default: the server's maximum).
    #[arg(long)]
    chunk: Option<u32>,
    /// SSH channels for one large file.
    #[arg(long, default_value_t = 4)]
    channels: usize,
    /// Files in flight for directory transfers.
    #[arg(long, default_value_t = 32)]
    files: usize,
    /// TCP connections for one large file.
    #[arg(long, default_value_t = 4)]
    connections: usize,
    /// Write over old files instead of replacing them with the complete new ones.
    #[arg(long)]
    in_place: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// List a remote directory.
    Ls { path: String },
    /// Download a file.
    Get { remote: String, local: PathBuf, #[command(flatten)] tune: Tune },
    /// Upload a file.
    Put { local: PathBuf, remote: String, #[command(flatten)] tune: Tune },
    /// Download a directory tree.
    GetDir {
        remote: String,
        local: PathBuf,
        /// Use one tar stream instead of SFTP.
        #[arg(long)]
        tar: bool,
        #[command(flatten)]
        tune: Tune,
    },
    /// Upload a directory tree.
    PutDir {
        local: PathBuf,
        remote: String,
        #[arg(long)]
        tar: bool,
        #[command(flatten)]
        tune: Tune,
    },
    /// Make two folders the same.
    Sync(sync::SyncArgs),
    /// Show what the server supports.
    Info,
}

impl Tune {
    fn options(&self) -> Options {
        Options { requests: self.requests, chunk: self.chunk, channels: self.channels, connections: self.connections, files: self.files, temporary: !self.in_place, ..Default::default() }
    }
    fn sessions(&self) -> usize {
        self.channels.max(1)
    }
}

/// Wait for Ctrl+C, or for the end that a service manager asks for.
async fn asked_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Is there somebody to answer a question?
fn has_terminal() -> bool {
    let name = if cfg!(windows) { "CONIN$" } else { "/dev/tty" };
    std::fs::File::options().read(true).write(true).open(name).is_ok()
}

fn main() {
    // On Windows, this program is what ShellShip's window starts in a terminal.
    if let Some(code) = shellship_model::askpass::client_main() {
        std::process::exit(code);
    }
    shellship_core::renamed::take_over();
    work();
}

#[tokio::main]
async fn work() {
    let cli = Cli::parse();
    CONNECTIONS.set_level(match cli.log_level.as_str() {
        "errors" => Level::Error,
        "details" => Level::Detail,
        "debug" => Level::Debug,
        _ => Level::Normal,
    });
    let log = cli.log.as_ref().map(|path| {
        LogFile::open(path).map(Arc::new).unwrap_or_else(|e| {
            Out::new(cli.json, None).error(&format!("{}: {e}", path.display()));
            Out::new(cli.json, None).exit(code::USAGE)
        })
    });
    if let Some(l) = &log {
        l.clone().follow();
    }
    let out = Rc::new(Out::new(cli.json, log));
    let progress = Arc::new(Progress::default());
    // The transfer removes what is not complete. A second Ctrl+C ends at once.
    let stop = Arc::new(Notify::new());
    tokio::spawn({
        let (p, stop) = (progress.clone(), stop.clone());
        async move {
            loop {
                asked_to_stop().await;
                if p.is_cancelled() {
                    std::process::exit(code::STOPPED);
                }
                p.cancel();
                stop.notify_one();
            }
        }
    });
    let code = match run(&cli, &out, &progress, &stop).await {
        Ok(code) => code,
        Err(e) => {
            let (text, code) = (format!("{e:#}"), code_of(&e));
            if code != code::STOPPED {
                done(true, text.clone());
                out.error(&text);
            }
            code
        }
    };
    out.exit(code)
}

fn target_of(cli: &Cli) -> Target {
    let mut target = Target::new(&cli.host);
    target.port = cli.port;
    target.protocol = Protocol::parse(&cli.protocol);
    target.engine = Engine::parse(&cli.engine);
    if cli.batch || !has_terminal() {
        // The first value counts.
        target.options.push("BatchMode=yes".into());
        target.env.push(("SSH_ASKPASS_REQUIRE".into(), "never".into()));
    }
    target.options.extend(cli.ssh_options.iter().cloned());
    target
}

/// What fails here is the connection or the login.
fn login<T>(r: Result<T>) -> Result<T> {
    r.map_err(|e| if shellship_core::transfer::is_cancelled(&e) { e } else { Exit(code::CONNECTION, format!("{e:#}")).into() })
}

/// Returns the exit code.
async fn run(cli: &Cli, out: &Rc<Out>, progress: &Arc<Progress>, stop: &Notify) -> Result<i32> {
    let target = target_of(cli);
    if let Cmd::Sync(args) = &cli.cmd {
        return sync::run(target, args, out, progress, stop.notified()).await;
    }
    let master = Master::new(target)?;
    let start = Instant::now();
    if cli.stats {
        // Log in first, so that the speed is the transfer's.
        login(Session::open(&master).await)?;
        eprintln!("login {:.2} s", start.elapsed().as_secs_f64());
    }
    let start = Instant::now();

    let ticker = (cli.stats && std::io::IsTerminal::is_terminal(&std::io::stderr())).then(|| {
        let p = progress.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let b = p.bytes.load(Ordering::Relaxed);
                eprint!("\r{:>10.1} MiB  {:>8} files  {:>8.1} MiB/s ", mib(b), p.files.load(Ordering::Relaxed), mib(b) / start.elapsed().as_secs_f64());
            }
        })
    });

    let result = tokio::select! {
        r = command(cli, &master, out, progress) => r,
        // Nothing is half done yet, or a transfer would say so itself.
        () = async { stop.notified().await; if matches!(cli.cmd, Cmd::Info | Cmd::Ls { .. }) { return } std::future::pending().await } => return Ok(code::STOPPED),
    };
    if let Some(t) = ticker {
        t.abort();
        eprintln!();
    }
    let errors = result?;
    for e in &errors {
        done(true, e.clone());
    }
    report_errors(out, &errors);
    let (bytes, files) = (progress.bytes.load(Ordering::Relaxed), progress.files.load(Ordering::Relaxed));
    if !matches!(cli.cmd, Cmd::Info | Cmd::Ls { .. }) {
        let there = progress.skipped.load(Ordering::Relaxed);
        out.object(|| Json::event("summary").count("files_copied", files).count("bytes_copied", bytes).count("bytes_there_before", there).count("errors", errors.len() as u64));
        if cli.stats {
            let secs = start.elapsed().as_secs_f64();
            if there > 0 {
                eprintln!("{:.1} MiB were there from an earlier transfer", mib(there));
            }
            eprintln!("{:.1} MiB in {:.2} s = {:.1} MiB/s ({files} files)", mib(bytes), secs, mib(bytes) / secs);
        }
    }
    Ok(if errors.is_empty() { code::DONE } else { code::FAILED })
}

/// Returns what went wrong with single files.
async fn command(cli: &Cli, master: &Master, out: &Out, progress: &Arc<Progress>) -> Result<Vec<String>> {
    let pool = async |tune: &Tune| login(Pool::open(master.clone(), tune.sessions()).await);
    let copied = |from: &str, to: &str| done(false, format!("Copied {from} to {to}"));
    let (host, mut errors) = (master.label(), Vec::new());
    match &cli.cmd {
        Cmd::Sync(_) => unreachable!("see run"),
        Cmd::Info => {
            let s = login(Session::open(master).await)?;
            let l = s.limits();
            let engine = if master.native().is_some() { "built-in" } else { "OpenSSH" };
            let home = s.realpath(".").await?;
            out.say(
                || format!("max read {}  max write {}  max packet {}  max handles {}\nprotocol {}\nengine {engine}\nhome {}", l.max_read, l.max_write, l.max_packet, l.max_handles, s.protocol(), plain(&home)),
                || Json::event("info").text("protocol", s.protocol()).text("engine", engine).text("home", &home),
            );
        }
        Cmd::Ls { path } => {
            let s = login(Session::open(master).await)?;
            let mut entries = s.read_dir(path).await?;
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            for e in entries {
                let a = &e.attrs;
                let kind = if a.is_dir() { "folder" } else if a.is_symlink() { "link" } else { "file" };
                out.say(
                    || plain(&e.long_name),
                    || {
                        Json::event("entry")
                            .text("name", &e.name)
                            .text("type", kind)
                            .maybe(a.size, |j, n| j.count("size", n))
                            .maybe(a.mtime, |j, t| j.number("modified", t))
                            .maybe(a.permissions, |j, p| j.text("mode", &format!("{:04o}", p & 0o7777)))
                    },
                );
            }
        }
        Cmd::Get { remote, local, tune } => {
            let pool = pool(tune).await?;
            transfer::get_file(&pool, remote, local, &tune.options(), progress).await?;
            copied(&format!("{host}:{remote}"), &local.display().to_string());
        }
        Cmd::Put { local, remote, tune } => {
            let pool = pool(tune).await?;
            transfer::put_file(&pool, local, remote, &tune.options(), progress).await?;
            copied(&local.display().to_string(), &format!("{host}:{remote}"));
        }
        Cmd::GetDir { remote, local, tar, tune } => {
            let pool = pool(tune).await?;
            errors = if *tar && transfer::keeps_names(local) {
                tarstream::get_tree(master, remote, local, false, progress.clone()).await?
            } else {
                transfer::get_tree(&pool, remote, local, &tune.options(), progress).await?.errors
            };
            if errors.is_empty() {
                copied(&format!("{host}:{remote}"), &local.display().to_string());
            }
        }
        Cmd::PutDir { local, remote, tar, tune } => {
            let pool = pool(tune).await?;
            if *tar {
                tarstream::put_tree(master, local, remote, progress.clone()).await?;
            } else {
                errors = transfer::put_tree(&pool, local, remote, &tune.options(), progress).await?.errors;
            }
            if errors.is_empty() {
                copied(&local.display().to_string(), &format!("{host}:{remote}"));
            }
        }
    }
    Ok(errors)
}

fn mib(b: u64) -> f64 {
    b as f64 / (1024.0 * 1024.0)
}

/// People get the first ones, and programs all.
fn report_errors(out: &Out, errors: &[String]) {
    let shown = if out.json { errors.len() } else { 20 };
    errors.iter().take(shown).for_each(|e| out.error(e));
    if !errors.is_empty() {
        out.note(&format!("{} errors", errors.len()));
    }
}
