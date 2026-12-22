//! Questions to the user while logging in, asked the way ssh asks them: the
//! `SSH_ASKPASS` program when there is one, else the terminal.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;

#[derive(Clone, Debug)]
pub struct Prompter {
    /// Added to the askpass program's environment.
    pub env: Vec<(String, String)>,
    /// Never ask (`BatchMode`, or an extra connection made in the background).
    pub silent: bool,
}

impl Prompter {
    fn var(&self, name: &str) -> Option<String> {
        self.env.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.clone()).or_else(|| std::env::var(name).ok()).filter(|v| !v.is_empty())
    }

    /// None: the user cancelled (or must not be asked).
    pub async fn ask(&self, prompt: &str, echo: bool) -> Result<Option<Secret>> {
        if self.silent {
            return Ok(None);
        }
        let require = self.var("SSH_ASKPASS_REQUIRE").unwrap_or_default();
        let tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok();
        let askpass = self.var("SSH_ASKPASS").filter(|_| {
            let display = self.var("DISPLAY").is_some() || self.var("WAYLAND_DISPLAY").is_some();
            require == "force" || (require != "never" && display && (tty.is_none() || require == "prefer"))
        });
        if let Some(program) = askpass {
            return self.run(&program, prompt).await;
        }
        let Some(tty) = tty else { bail!("ssh: no terminal to ask for a password") };
        let prompt = prompt.to_string();
        Ok(tokio::task::spawn_blocking(move || read_tty(tty, &prompt, echo)).await??)
    }

    async fn run(&self, program: &str, prompt: &str) -> Result<Option<Secret>> {
        let mut child = tokio::process::Command::new(program);
        child.arg(prompt).envs(self.env.iter().map(|(k, v)| (k, v)));
        child.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true);
        let out = child.output().await.with_context(|| format!("ssh: can't run {program}"))?;
        let text = Zeroizing::new(out.stdout);
        if !out.status.success() {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&text);
        Ok(Some(Zeroizing::new(text.split(['\r', '\n']).next().unwrap_or_default().to_string())))
    }
}

/// Restores the terminal's settings, also when reading fails.
struct Echo(std::fs::File, libc::termios);

impl Drop for Echo {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(self.0.as_raw_fd(), libc::TCSAFLUSH, &self.1) };
    }
}

fn read_tty(tty: std::fs::File, prompt: &str, echo: bool) -> std::io::Result<Option<Secret>> {
    let mut old: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(tty.as_raw_fd(), &mut old) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut tty = Echo(tty, old);
    if !echo {
        let mut quiet = old;
        quiet.c_lflag &= !(libc::ECHO | libc::ECHOE | libc::ECHOK | libc::ECHONL);
        unsafe { libc::tcsetattr(tty.0.as_raw_fd(), libc::TCSAFLUSH, &quiet) };
    }
    tty.0.write_all(prompt.as_bytes())?;
    let mut line = Zeroizing::new(Vec::with_capacity(256));
    let mut b = [0u8; 1];
    let ended = loop {
        if tty.0.read(&mut b)? == 0 {
            break false;
        }
        if b[0] == b'\n' {
            break true;
        }
        line.push(b[0]);
    };
    if !echo {
        tty.0.write_all(b"\n")?;
    }
    Ok((ended || !line.is_empty()).then(|| Zeroizing::new(String::from_utf8_lossy(&line).into_owned())))
}
