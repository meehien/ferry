//! OpenSSH as ShellShip's transport.
//!
//! Every connection to a host goes through one OpenSSH ControlMaster, so
//! `~/.ssh/config` (aliases, ProxyJump, agents, FIDO keys, certificates…)
//! applies unchanged, authentication happens once, and further channels
//! (more SFTP sessions, an `exec`, the terminal button) open instantly.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use tokio::process::{Child, Command};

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
}

impl Target {
    pub fn new(host: impl Into<String>) -> Self {
        Self { host: host.into(), port: None, user: None, options: Vec::new(), env: Vec::new(), codec: None }
    }
}

/// A host's shared OpenSSH connection.
#[derive(Clone, Debug)]
pub struct Master {
    target: Target,
    control_dir: PathBuf,
    /// Which of the host's parallel TCP connections this is (0 = the main one).
    slot: usize,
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
        Ok(Self { target, control_dir, slot: 0 })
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

    /// Blocking variant of [`Master::command`], for use on worker threads.
    pub fn std_command(&self) -> std::process::Command {
        let mut cmd = std::process::Command::new("ssh");
        cmd.envs(self.target.env.iter().map(|(k, v)| (k, v)));
        cmd.args(self.ssh_args());
        cmd
    }

    /// Start an SFTP subsystem channel. The caller speaks SFTP over stdin/stdout.
    pub fn spawn_sftp(&self) -> Result<Child> {
        let mut cmd = self.command();
        // -T: no tty even if the config says RequestTTY yes (it would mangle the stream).
        cmd.arg("-T").arg("-s").arg("--").arg(&self.target.host).arg("sftp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.spawn().context("starting ssh (is OpenSSH installed?)")
    }

    /// Run a remote command with stdin/stdout piped (stderr captured).
    pub fn spawn_exec(&self, remote_command: &str) -> Result<Child> {
        let mut cmd = self.command();
        cmd.arg("-T").arg("--").arg(&self.target.host).arg(remote_command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.spawn().context("starting ssh (is OpenSSH installed?)")
    }

    /// Run a remote command to completion and return its stdout.
    pub async fn exec(&self, remote_command: &str) -> Result<Vec<u8>> {
        let child = self.spawn_exec(remote_command)?;
        let out = child.wait_with_output().await?;
        if !out.status.success() {
            bail!("remote command failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(out.stdout)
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
