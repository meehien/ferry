//! How a connection is protected: algorithms, and the server's key.

use std::process::Stdio;

use anyhow::{Context, Result, bail};

use crate::ssh::Master;

/// Names as SSH has them; "" is unknown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Security {
    /// The server's program, "OpenSSH_9.6".
    pub software: String,
    pub kex: String,
    /// The type of the server's key.
    pub key: String,
    /// "SHA256:…"
    pub fingerprint: String,
    pub cipher: String,
    /// "" too when it is a part of the cipher.
    pub mac: String,
    pub compression: String,
}

impl Master {
    /// The connection's algorithms and the server's key.
    ///
    /// ssh does not tell this about a connection that is up, so it makes
    /// another one and stops before the login, with the same options and so
    /// with the same result.
    pub async fn security(&self) -> Result<Security> {
        if let Some(n) = self.native() {
            return n.security().await;
        }
        let mut cmd = tokio::process::Command::new("ssh");
        cmd.envs(self.target().env.iter().map(|(k, v)| (k, v)));
        // The log in a file of its own: the server's banner and what a jump
        // host's ssh prints go to stderr.
        cmd.args(["-v", "-E", "/dev/stdout"]);
        // The first value counts.
        for o in ["ControlPath=none", "ControlMaster=no", "PreferredAuthentications=none", "BatchMode=yes", "ConnectTimeout=15"] {
            cmd.args(["-o", o]);
        }
        cmd.args(self.ssh_args()).args(["-T", "--"]).arg(&self.target().host).arg("exit");
        cmd.stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        let out = cmd.output().await.context("starting ssh")?;
        let s = parse_log(&String::from_utf8_lossy(&out.stdout));
        if s.cipher.is_empty() {
            bail!("ssh: the server did not answer a second connection");
        }
        Ok(s)
    }
}

/// The debug output of `ssh -v`.
fn parse_log(log: &str) -> Security {
    let mut s = Security::default();
    for line in log.lines() {
        let Some(line) = line.strip_prefix("debug1: ") else { continue };
        let words = |from: &str| line.strip_prefix(from).map(|r| r.split_whitespace().map(String::from).collect::<Vec<_>>());
        if let Some((_, v)) = line.split_once("remote software version ") {
            s.software = v.trim().into();
        } else if let Some(v) = words("kex: algorithm: ") {
            s.kex = v.concat();
        } else if let Some(v) = words("Server host key: ").or_else(|| words("Server host certificate: ")) {
            s.key = v.first().cloned().unwrap_or_default();
            s.fingerprint = v.get(1).map(|f| f.trim_end_matches(',').to_string()).unwrap_or_default();
        } else if let Some(v) = words("kex: server->client ") {
            let after = |name: &str| v.iter().position(|w| w == name).and_then(|i| v.get(i + 1)).cloned().unwrap_or_default();
            s.cipher = after("cipher:");
            s.mac = Some(after("MAC:")).filter(|m| m != "<implicit>").unwrap_or_default();
            s.compression = after("compression:");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_of_ssh() {
        let log = "OpenSSH_10.0p2, OpenSSL 3.5.0\r\ndebug1: Connecting to box [192.0.2.7] port 22.\r\n\
            debug1: Remote protocol version 2.0, remote software version OpenSSH_9.6 Debian-3\r\n\
            debug1: kex: algorithm: mlkem768x25519-sha256\r\ndebug1: kex: host key algorithm: ssh-ed25519\r\n\
            debug1: kex: server->client cipher: aes128-ctr MAC: umac-64-etm@openssh.com compression: none\r\n\
            debug1: kex: client->server cipher: aes128-ctr MAC: umac-64-etm@openssh.com compression: none\r\n\
            debug1: Server host key: ssh-ed25519 SHA256:abc\r\n";
        let s = parse_log(log);
        assert_eq!((s.software.as_str(), s.kex.as_str()), ("OpenSSH_9.6 Debian-3", "mlkem768x25519-sha256"));
        assert_eq!((s.key.as_str(), s.fingerprint.as_str()), ("ssh-ed25519", "SHA256:abc"));
        assert_eq!((s.cipher.as_str(), s.mac.as_str(), s.compression.as_str()), ("aes128-ctr", "umac-64-etm@openssh.com", "none"));
        let s = parse_log("debug1: kex: server->client cipher: chacha20-poly1305@openssh.com MAC: <implicit> compression: zlib@openssh.com\n");
        assert!(s.mac.is_empty() && s.compression == "zlib@openssh.com");
        assert_eq!(parse_log("ssh: connect to host box port 22: Connection refused"), Security::default());
    }
}
