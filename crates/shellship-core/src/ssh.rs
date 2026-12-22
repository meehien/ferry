//! OpenSSH as ShellShip's transport.
//!
//! Every connection to a host goes through one OpenSSH ControlMaster, so
//! `~/.ssh/config` (aliases, ProxyJump, agents, FIDO keys, certificates…)
//! applies unchanged, authentication happens once, and further channels
//! (more SFTP sessions, an `exec`, the terminal button) open instantly.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use tokio::process::Command;

use crate::channel::Channel;
use crate::shell::Caps;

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
}

impl Target {
    pub fn new(host: impl Into<String>) -> Self {
        Self { host: host.into(), port: None, user: None, options: Vec::new(), env: Vec::new(), codec: None, protocol: Protocol::Auto }
    }
}

/// A host's shared OpenSSH connection.
#[derive(Clone)]
pub struct Master {
    target: Target,
    control_dir: PathBuf,
    /// Which of the host's parallel TCP connections this is (0 = the main one).
    slot: usize,
    negotiated: Arc<Mutex<Option<Negotiated>>>,
}

impl Master {
    pub fn new(target: Target) -> Result<Self> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let control_dir = base.join("shellship");
        std::fs::create_dir_all(&control_dir).with_context(|| format!("creating {}", control_dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&control_dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { target, control_dir, slot: 0, negotiated: Default::default() })
    }

    /// The same destination over a separate TCP connection (its own
    /// ControlMaster). On high-latency links one TCP connection's window caps
    /// throughput, whatever the number of SSH channels on it.
    pub fn with_slot(&self, slot: usize) -> Self {
        Self { slot, ..self.clone() }
    }

    pub fn target(&self) -> &Target {
        &self.target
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
        args.extend::<[String; 18]>([
            "-o".into(), "ControlMaster=auto".into(),
            "-o".into(), format!("ControlPath={}", control_path.display()),
            "-o".into(), "ControlPersist=300".into(),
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
        let mut cmd = Command::new("ssh");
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
        let mut cmd = self.command();
        // -T: no tty even if the config says RequestTTY yes (it would mangle the stream).
        cmd.arg("-T").arg("-s").arg("--").arg(&self.target.host).arg("sftp");
        self.spawn(cmd)
    }

    /// Start a remote command.
    pub async fn open_exec(&self, remote_command: &[u8]) -> Result<Channel> {
        let mut cmd = self.command();
        cmd.arg("-T").arg("--").arg(&self.target.host).arg(OsStr::from_bytes(remote_command));
        self.spawn(cmd)
    }

    /// A remote command that streams file data, and may stand still while a
    /// transfer is paused.
    pub async fn open_bulk(&self, remote_command: &[u8]) -> Result<Channel> {
        self.open_exec(remote_command).await
    }

    fn spawn(&self, mut cmd: Command) -> Result<Channel> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        Channel::from_child(cmd.spawn().context("starting ssh (is OpenSSH installed?)")?)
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

    /// Is the shared connection up (`ssh -O check`)?
    pub async fn is_connected(&self) -> bool {
        let mut cmd = self.command();
        cmd.arg("-O").arg("check").arg("--").arg(&self.target.host).stdout(Stdio::null()).stderr(Stdio::null());
        cmd.status().await.map(|s| s.success()).unwrap_or(false)
    }

    /// Close the shared connection (`ssh -O exit`).
    pub async fn close(&self) -> Result<()> {
        let mut cmd = self.command();
        cmd.arg("-O").arg("exit").arg("--").arg(&self.target.host)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd.status().await?;
        Ok(())
    }
}

/// Quote a string for a POSIX shell on the remote side.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}
