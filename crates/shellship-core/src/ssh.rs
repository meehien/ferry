//! A server's shared connection.
//!
//! With OpenSSH, every connection to a host goes through one ControlMaster,
//! so `~/.ssh/config` (aliases, ProxyJump, agents, FIDO keys, certificates…)
//! applies unchanged, authentication happens once, and further channels
//! (more SFTP sessions, an `exec`, the terminal button) open instantly.
//! [`crate::native`] does the same without OpenSSH.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result, bail};
use tokio::process::Command;

use crate::channel::Channel;
use crate::log::{CONNECTIONS, Level, log};
use crate::native::config::Proxy;
use crate::native::{Native, Request};
use crate::shell::Caps;

/// What carries the connections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    /// OpenSSH where it is installed, else the built-in one.
    #[default]
    Auto,
    OpenSsh,
    BuiltIn,
}

impl Engine {
    pub fn parse(s: &str) -> Engine {
        match s {
            "openssh" => Engine::OpenSsh,
            "builtin" => Engine::BuiltIn,
            _ => Engine::Auto,
        }
    }

    pub fn is_built_in(self) -> bool {
        match self {
            // Without shared connections, OpenSSH on Windows logs in for each channel.
            Engine::Auto => cfg!(windows) || !openssh_installed(),
            Engine::OpenSsh => false,
            Engine::BuiltIn => true,
        }
    }
}

/// OpenSSH has shared connections, except on Windows.
const SHARED: bool = !cfg!(windows);

/// Seconds without a word from the server until it is asked for one, and how many questions it may leave without an
/// answer. Then the connection is lost, and the transfer goes on over a new one.
pub(crate) const ALIVE_INTERVAL: u64 = 20;
pub(crate) const ALIVE_MAX: usize = 3;
/// Seconds for a server to answer at all. Without a limit, the system asks a server that says nothing for minutes, and
/// one that takes the connection and then says nothing is waited for without an end.
pub(crate) const CONNECT_TIMEOUT: u64 = 30;

/// Is `ssh` in the PATH?
pub fn openssh_installed() -> bool {
    let name = if cfg!(windows) { "ssh.exe" } else { "ssh" };
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| crate::os::is_program(&d.join(name))))
}

/// How files are accessed on a server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Protocol {
    /// SFTP, or SCP when the server has no SFTP.
    #[default]
    Auto,
    Sftp,
    /// scp for file data, shell commands for everything else.
    Scp,
}

impl Protocol {
    pub fn parse(s: &str) -> Protocol {
        match s {
            "sftp" => Protocol::Sftp,
            "scp" => Protocol::Scp,
            _ => Protocol::Auto,
        }
    }
}

/// What worked for a server, so that later sessions start with it.
#[derive(Clone)]
pub(crate) enum Negotiated {
    Subsystem,
    ServerProgram,
    Shell(Arc<Caps>),
}

/// Where to connect. `host` is anything `ssh` accepts: an alias from
/// `~/.ssh/config`, `host`, or `user@host`.
#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    /// Extra `-o Key=Value` options (without the `-o`).
    pub options: Vec<String>,
    /// Environment for every `ssh` process, e.g. `SSH_ASKPASS` so a GUI can
    /// answer password and host-key prompts.
    pub env: Vec<(String, String)>,
    /// How the server encodes file names (None: UTF-8).
    pub codec: Option<crate::codec::NameCodec>,
    pub protocol: Protocol,
    /// The command that speaks SFTP, in place of the server's subsystem.
    pub sftp_server: Option<String>,
    pub engine: Engine,
}

impl Target {
    pub fn new(host: impl Into<String>) -> Self {
        Self { host: host.into(), port: None, user: None, options: Vec::new(), env: Vec::new(), codec: None, protocol: Protocol::Auto, sftp_server: None, engine: Engine::Auto }
    }
}

/// A host's shared connection.
#[derive(Clone)]
pub struct Master {
    target: Target,
    control_dir: PathBuf,
    /// Which of the host's parallel TCP connections this is (0 = the main one).
    slot: usize,
    negotiated: Arc<Mutex<Option<Negotiated>>>,
    /// The built-in engine, when it is in use.
    native: Option<Arc<Native>>,
    /// Further connections were tried and could not log in.
    no_helpers: Arc<AtomicBool>,
    /// The highest slot that was tried.
    last_slot: Arc<AtomicUsize>,
    /// The user has set how the connection is kept alive, and how long a server has to answer.
    given: Arc<OnceLock<(bool, bool, bool)>>,
}

impl Master {
    pub fn new(target: Target) -> Result<Self> {
        let control_dir = crate::private::runtime_dir();
        crate::private::make_dir(&control_dir).with_context(|| format!("creating {}", control_dir.display()))?;
        let native = target.engine.is_built_in().then(|| Arc::new(Native::new(target.clone())));
        Ok(Self { target, control_dir, slot: 0, negotiated: Default::default(), native, no_helpers: Default::default(), last_slot: Default::default(), given: Default::default() })
    }

    /// The same destination over a separate TCP connection (its own
    /// ControlMaster). On high-latency links one TCP connection's window caps
    /// throughput, whatever the number of SSH channels on it. It logs in with
    /// what needs no question, or not at all.
    pub fn with_slot(&self, slot: usize) -> Self {
        Self { slot, ..self.clone() }
    }

    /// A session on connection `slot`; None if it can't log in without a
    /// question. After one failure nobody tries again.
    pub(crate) async fn open_helper(&self, slot: usize) -> Option<crate::sftp::Session> {
        if self.no_helpers.load(Ordering::Relaxed) {
            return None;
        }
        self.last_slot.fetch_max(slot, Ordering::Relaxed);
        let m = self.with_slot(slot);
        let r = async {
            let s = crate::sftp::Session::open(&m).await?;
            // A shell session has not used its connection yet.
            s.realpath(".").await?;
            if s.shell().is_some() {
                m.exec(":").await?;
            }
            anyhow::Ok(s)
        };
        let r = r.await;
        let lost = r.as_ref().is_err_and(crate::transfer::has_lost);
        let r = r.map_err(|e| log(Level::Detail, &self.label(), || format!("No further connection without a question: {e:#}"))).ok();
        if r.is_some() {
            log(Level::Detail, &self.label(), || format!("Connection {} for large files", slot + 1));
        } else {
            // A network that is away says nothing about the login.
            if !lost {
                self.no_helpers.store(true, Ordering::Relaxed);
            }
        }
        r
    }

    /// The server in the log.
    pub fn label(&self) -> String {
        match self.target.port {
            Some(p) => format!("{}:{p}", self.target.host),
            None => self.target.host.clone(),
        }
    }

    /// A command of ShellShip's own goes to the server.
    pub(crate) fn log_command(&self, command: &[u8]) {
        log(Level::Detail, &self.label(), || format!("Runs: {}", crate::log::one_line(command)));
    }

    pub fn target(&self) -> &Target {
        &self.target
    }

    /// The files are seen through an SFTP server command of the user's own (for
    /// example with sudo), so that shell commands could have other rights.
    pub fn has_own_sftp(&self) -> bool {
        self.target.sftp_server.is_some() && self.target.protocol != Protocol::Scp
    }

    pub fn control_dir(&self) -> &Path {
        &self.control_dir
    }

    /// Options for every `ssh` ShellShip runs for this target (before the host).
    pub fn ssh_args(&self) -> Vec<String> {
        // %C is a hash of host, port, user and jump settings: one socket per destination.
        let control_path = match self.slot {
            0 => self.control_dir.join("cm-%C"),
            n => self.control_dir.join(format!("cm-%C-{n}")),
        };
        // ssh keeps the first value it sees for an option, so the target's own
        // options go first and override ShellShip's defaults below.
        let mut args = Vec::new();
        for opt in &self.target.options {
            args.push("-o".into());
            args.push(opt.clone());
        }
        if self.slot != 0 {
            args.extend(["-o".into(), "BatchMode=yes".into()]);
        }
        if SHARED {
            args.extend::<[String; 6]>([
                "-o".into(), "ControlMaster=auto".into(),
                "-o".into(), format!("ControlPath={}", control_path.display()),
                "-o".into(), "ControlPersist=300".into(),
            ]);
        } else {
            args.extend::<[String; 4]>(["-o".into(), "ControlMaster=no".into(), "-o".into(), "ControlPath=none".into()]);
        }
        // A network that goes away says nothing. Without these a download would wait for ever. An option goes before
        // the user's own config, so that is asked first.
        let (alive, timeout, qos) = *self.given.get_or_init(|| crate::native::config::resolve(&self.target).map_or((false, false, false), |c| {
            // With a jump host or a proxy command the time runs while the user answers its questions.
            (c.alive_given, c.timeout_given || !matches!(c.proxy, Proxy::None), c.qos_given)
        }));
        if !timeout {
            args.extend::<[String; 2]>(["-o".into(), format!("ConnectTimeout={CONNECT_TIMEOUT}")]);
        }
        if !alive {
            args.extend::<[String; 4]>(["-o".into(), format!("ServerAliveInterval={ALIVE_INTERVAL}"), "-o".into(), format!("ServerAliveCountMax={ALIVE_MAX}")]);
        }
        // Up to OpenSSH 10.0 files are marked as CS1, which Wi-Fi sends after everything else. "none" for the second value
        // would leave the first one, because ssh has already set it for the login.
        if !qos {
            args.extend::<[String; 2]>(["-o".into(), "IPQoS=ef cs0".into()]);
        }
        args.extend::<[String; 12]>([
            "-o".into(), "ForwardX11=no".into(),
            "-o".into(), "ForwardAgent=no".into(),
            // Settings in ~/.ssh/config meant for interactive logins that break
            // a file connection: a RemoteCommand (tmux attach…) makes ssh refuse
            // `-s sftp`; a LocalCommand's output would corrupt the SFTP stream;
            // forwards would make the shared connection fail when a terminal
            // already holds the ports (ExitOnForwardFailure).
            "-o".into(), "RemoteCommand=none".into(),
            "-o".into(), "PermitLocalCommand=no".into(),
            "-o".into(), "ClearAllForwardings=yes".into(),
            "-e".into(), "none".into(),
        ]);
        if let Some(port) = self.target.port {
            args.push("-p".into());
            args.push(port.to_string());
        }
        if let Some(user) = &self.target.user {
            args.push("-l".into());
            args.push(user.clone());
        }
        args
    }

    /// `ssh` with the shared-connection options and the target's settings,
    /// ready for a final command or `-s subsystem`.
    pub fn command(&self) -> Command {
        let mut cmd = std::process::Command::new("ssh");
        crate::os::quiet(&mut cmd);
        let mut cmd = Command::from(cmd);
        cmd.envs(self.target.env.iter().map(|(k, v)| (k, v)));
        cmd.args(self.ssh_args());
        cmd.kill_on_drop(true);
        cmd
    }

    pub(crate) fn negotiated(&self) -> Option<Negotiated> {
        self.negotiated.lock().unwrap().clone()
    }

    pub(crate) fn set_negotiated(&self, n: Negotiated) {
        *self.negotiated.lock().unwrap() = Some(n);
    }

    /// Start an SFTP subsystem channel. The caller speaks SFTP over stdin/stdout.
    pub async fn open_sftp(&self) -> Result<Channel> {
        if let Some(n) = &self.native {
            log(Level::Detail, &self.label(), || "Opens an SFTP channel".into());
            return n.open(self.slot, Request::Subsystem("sftp")).await;
        }
        log(Level::Detail, &self.label(), || "Opens an SFTP channel".into());
        let mut cmd = self.channel_command();
        // -T: no tty even if the config says RequestTTY yes (it would mangle the stream).
        cmd.arg("-T").arg("-s").arg("--").arg(&self.target.host).arg("sftp");
        self.spawn(cmd)
    }

    /// Start a remote command.
    pub async fn open_exec(&self, remote_command: &[u8]) -> Result<Channel> {
        if let Some(n) = &self.native {
            return n.open(self.slot, Request::Exec(remote_command)).await;
        }
        let mut cmd = self.channel_command();
        cmd.arg("-T").arg("--").arg(&self.target.host).arg(crate::os::argument(remote_command));
        self.spawn(cmd)
    }

    /// A remote command that streams file data, and may stand still while a
    /// transfer is paused.
    pub async fn open_bulk(&self, remote_command: &[u8]) -> Result<Channel> {
        self.log_command(remote_command);
        match &self.native {
            Some(n) => n.open_bulk(self.slot, remote_command).await,
            // OpenSSH gives each channel its own process and buffer.
            None => self.open_exec(remote_command).await,
        }
    }

    /// Does file data share the connection with everything else? The built-in
    /// engine keeps one for it, and without sharing each command has its own.
    pub(crate) fn shares_bulk(&self) -> bool {
        SHARED && self.native.is_none()
    }

    /// The built-in engine, if it carries this connection.
    pub fn native(&self) -> Option<&Arc<Native>> {
        self.native.as_ref()
    }

    fn channel_command(&self) -> Command {
        let mut cmd = self.command();
        if CONNECTIONS.wants(Level::Debug) {
            cmd.arg("-v");
        }
        cmd
    }

    fn spawn(&self, mut cmd: Command) -> Result<Channel> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut c = Channel::from_child(cmd.spawn().context("starting ssh (is OpenSSH installed?)")?)?;
        c.verbose = CONNECTIONS.wants(Level::Debug).then(|| self.label());
        Ok(c)
    }

    /// `path` in the server's file-name encoding.
    pub fn encode(&self, path: &str) -> Vec<u8> {
        match &self.target.codec {
            Some(c) => c.0.encode(path),
            None => path.as_bytes().to_vec(),
        }
    }

    /// A path from the server as text.
    pub fn decode(&self, path: &[u8]) -> String {
        match &self.target.codec {
            Some(c) => c.0.decode(path),
            None => String::from_utf8_lossy(path).into_owned(),
        }
    }

    /// `path` as a word of a [`Master::script`].
    pub fn quote(&self, path: &str) -> Vec<u8> {
        crate::shell::quote_path(&self.encode(path))
    }

    /// `command` followed by `paths`, for a [`Master::script`].
    pub fn command_on<S: AsRef<str>>(&self, command: &str, paths: &[S]) -> Vec<u8> {
        let mut s = command.as_bytes().to_vec();
        for p in paths {
            s.push(b' ');
            s.extend(self.quote(p.as_ref()));
        }
        s
    }

    /// Run POSIX shell commands on the server, whatever the login shell is,
    /// and return what they print.
    pub async fn exec(&self, script: impl AsRef<[u8]>) -> Result<Vec<u8>> {
        let out = self.script(script.as_ref()).await?;
        if out.code != 0 {
            let why = if out.stderr.is_empty() { format!("exit status {}", out.code) } else { out.stderr };
            bail!("remote command failed: {why}");
        }
        Ok(out.stdout)
    }

    /// Like [`Master::exec`], with the exit status. An error means the
    /// commands could not run at all.
    pub async fn script(&self, script: &[u8]) -> Result<crate::channel::Output> {
        crate::shell::run_script(self, script).await
    }

    /// Is the shared connection up?
    pub async fn is_connected(&self) -> bool {
        if let Some(n) = &self.native {
            return n.is_connected(self.slot).await;
        }
        if !SHARED {
            return true;
        }
        let mut cmd = self.command();
        cmd.arg("-O").arg("check").arg("--").arg(&self.target.host).stdout(Stdio::null()).stderr(Stdio::null());
        cmd.status().await.map(|s| s.success()).unwrap_or(false)
    }

    /// Is the login fine, when something after it is not?
    pub(crate) async fn logs_in(&self) -> bool {
        if SHARED || self.native.is_some() {
            return self.is_connected().await;
        }
        let mut cmd = self.command();
        cmd.arg("--").arg(&self.target.host).arg("exit").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // 255 is ssh's own.
        cmd.status().await.is_ok_and(|s| s.code() != Some(255))
    }

    /// Close the shared connection and the further ones.
    pub async fn close(&self) -> Result<()> {
        if let Some(n) = &self.native {
            n.close().await;
            return Ok(());
        }
        if !SHARED {
            return Ok(());
        }
        for slot in 0..=self.last_slot.load(Ordering::Relaxed) {
            let mut cmd = self.with_slot(slot).command();
            cmd.arg("-O").arg("exit").arg("--").arg(&self.target.host).stdout(Stdio::null()).stderr(Stdio::null());
            cmd.status().await?;
        }
        Ok(())
    }
}

/// Quote a string for a POSIX shell on the remote side.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_settings_come_before_the_defaults() {
        let named = |options: &[&str], name: &str| {
            let target = Target { options: options.iter().map(|o| o.to_string()).collect(), engine: Engine::OpenSsh, ..Target::new("shellship-test.invalid") };
            Master::new(target).unwrap().ssh_args().into_iter().filter(|a| a.starts_with(name)).collect::<Vec<_>>()
        };
        let (args, limit) = (|o: &[&str]| named(o, "ServerAlive"), |o: &[&str]| named(o, "ConnectTimeout"));
        assert_eq!(args(&[]), ["ServerAliveInterval=20", "ServerAliveCountMax=3"]);
        assert_eq!(args(&["ServerAliveInterval=300"]), ["ServerAliveInterval=300"]);
        assert_eq!(args(&["ServerAliveInterval=0"]), ["ServerAliveInterval=0"]);
        let qos = |o: &[&str]| named(o, "IPQoS");
        assert_eq!(qos(&[]), ["IPQoS=ef cs0"]);
        assert_eq!(qos(&["IPQoS=cs1"]), ["IPQoS=cs1"]);
        // The first one counts.
        assert_eq!(limit(&[]), ["ConnectTimeout=30"]);
        assert_eq!(limit(&["ConnectTimeout=7"]), ["ConnectTimeout=7"]);
    }
}
