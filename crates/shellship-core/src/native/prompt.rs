//! Questions to the user while logging in, asked the way ssh asks them: the
//! `SSH_ASKPASS` program when there is one, else the terminal.

use std::process::Stdio;

use anyhow::{Context, Result, bail};
use zeroize::Zeroizing;

use crate::os;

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
        let tty = os::Tty::open();
        let askpass = self.var("SSH_ASKPASS").filter(|_| {
            let display = os::has_display(|name| self.var(name));
            require == "force" || (require != "never" && display && (tty.is_none() || require == "prefer"))
        });
        if let Some(program) = askpass {
            return self.run(&program, prompt).await;
        }
        let Some(tty) = tty else { bail!("ssh: no terminal to ask for a password") };
        let prompt = prompt.to_string();
        Ok(tokio::task::spawn_blocking(move || tty.ask(&prompt, echo)).await??)
    }

    async fn run(&self, program: &str, prompt: &str) -> Result<Option<Secret>> {
        let mut child = std::process::Command::new(program);
        os::quiet(&mut child);
        let mut child = tokio::process::Command::from(child);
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
