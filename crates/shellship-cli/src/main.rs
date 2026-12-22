//! `shellship-cli`: ShellShip's engine from the command line (tests, scripting, benchmarks).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use shellship_core::ssh::{Engine, Master, Protocol, Target};
use shellship_core::transfer::{self, Options, Pool, Progress};
use shellship_core::{sftp::Session, tarstream};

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

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut target = Target::new(&cli.host);
    target.port = cli.port;
    target.protocol = Protocol::parse(&cli.protocol);
    target.engine = Engine::parse(&cli.engine);
    target.options = cli.ssh_options.clone();
    let master = Master::new(target)?;
    let progress = Arc::new(Progress::default());
    // Ctrl+C: the transfer removes what is not complete. A second one ends at once.
    tokio::spawn({
        let p = progress.clone();
        async move {
            while tokio::signal::ctrl_c().await.is_ok() {
                if p.is_cancelled() {
                    std::process::exit(130);
                }
                p.cancel();
            }
        }
    });
    let start = Instant::now();
    if cli.stats {
        // Log in first, so that the speed is the transfer's.
        Session::open(&master).await?;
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

    match &cli.cmd {
        Cmd::Info => {
            let s = Session::open(&master).await?;
            let l = s.limits();
            println!("max read {}  max write {}  max packet {}  max handles {}", l.max_read, l.max_write, l.max_packet, l.max_handles);
            println!("protocol {}", s.protocol());
            println!("engine {}", if master.native().is_some() { "built-in" } else { "OpenSSH" });
            println!("home {}", s.realpath(".").await?);
        }
        Cmd::Ls { path } => {
            let s = Session::open(&master).await?;
            let mut entries = s.read_dir(path).await?;
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            for e in entries {
                println!("{}", e.long_name);
            }
        }
        Cmd::Get { remote, local, tune } => {
            let pool = Pool::open(master.clone(), tune.sessions()).await?;
            transfer::get_file(&pool, remote, local, &tune.options(), &progress).await?;
        }
        Cmd::Put { local, remote, tune } => {
            let pool = Pool::open(master.clone(), tune.sessions()).await?;
            transfer::put_file(&pool, local, remote, &tune.options(), &progress).await?;
        }
        Cmd::GetDir { remote, local, tar, tune } => {
            if *tar {
                tarstream::get_tree(&master, remote, local, progress.clone()).await?;
            } else {
                let pool = Pool::open(master.clone(), tune.sessions()).await?;
                let st = transfer::get_tree(&pool, remote, local, &tune.options(), &progress).await?;
                report_tree(&st);
            }
        }
        Cmd::PutDir { local, remote, tar, tune } => {
            if *tar {
                tarstream::put_tree(&master, local, remote, progress.clone()).await?;
            } else {
                let pool = Pool::open(master.clone(), tune.sessions()).await?;
                let st = transfer::put_tree(&pool, local, remote, &tune.options(), &progress).await?;
                report_tree(&st);
            }
        }
    }

    if let Some(t) = ticker {
        t.abort();
        eprintln!();
    }
    if cli.stats {
        let secs = start.elapsed().as_secs_f64();
        let b = progress.bytes.load(Ordering::Relaxed);
        let there = progress.skipped.load(Ordering::Relaxed);
        if there > 0 {
            eprintln!("{:.1} MiB were there from an earlier transfer", mib(there));
        }
        eprintln!("{:.1} MiB in {:.2} s = {:.1} MiB/s ({} files)", mib(b), secs, mib(b) / secs, progress.files.load(Ordering::Relaxed));
    }
    Ok(())
}

fn mib(b: u64) -> f64 {
    b as f64 / (1024.0 * 1024.0)
}

fn report_tree(st: &transfer::TreeStats) {
    if st.skipped_links > 0 {
        eprintln!("skipped {} symlinks", st.skipped_links);
    }
    for e in st.errors.iter().take(20) {
        eprintln!("error: {e}");
    }
    if !st.errors.is_empty() {
        eprintln!("{} errors", st.errors.len());
        std::process::exit(1);
    }
}
