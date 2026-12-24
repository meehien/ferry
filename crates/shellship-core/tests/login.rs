//! Logging in: prompts, keys, certificates, the agent, unknown and changed
//! servers, jump hosts. `scripts/test-integration.sh` sets up the servers
//! and runs this with both engines (SHELLSHIP_TEST_ENGINE); without
//! SHELLSHIP_LOGIN_DIR the tests are skipped.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use shellship_core::attributes;
use shellship_core::sftp::Session;
use shellship_core::ssh::{Engine, Master, Target};

/// What the servers' script made: keys in `dir`, and a server per port.
const PASSWORD: u16 = 2226;
const KEY_AND_PASSWORD: u16 = 2227;
const QUESTIONS: u16 = 2228;
const CERTIFICATES: u16 = 2229;
const KEYS: u16 = 2223;

struct Login {
    dir: PathBuf,
    tmp: PathBuf,
    target: Target,
}

impl Login {
    /// `answers`: one line per prompt; "-" cancels.
    fn new(name: &str, port: u16, answers: &str) -> Option<Login> {
        let dir = PathBuf::from(std::env::var_os("SHELLSHIP_LOGIN_DIR")?);
        // The control socket's path must stay short.
        let tmp = std::env::temp_dir().join(format!("fl-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("answers"), answers).unwrap();
        std::fs::write(tmp.join("asked"), "").unwrap();
        let mut target = Target::new("127.0.0.1");
        target.user = Some("dev".into());
        target.port = Some(port);
        target.engine = Engine::parse(&std::env::var("SHELLSHIP_TEST_ENGINE").unwrap_or_default());
        target.options = vec![
            format!("UserKnownHostsFile={}", tmp.join("known").display()),
            "GlobalKnownHostsFile=/dev/null".into(),
            "IdentityAgent=none".into(),
            "ConnectTimeout=5".into(),
            // Each test logs in by itself.
            format!("ControlPath={}/cm-%C", tmp.display()),
        ];
        target.env = vec![
            ("SSH_ASKPASS".into(), dir.join("askpass").display().to_string()),
            ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
            ("ANSWERS".into(), tmp.display().to_string()),
        ];
        Some(Login { dir, tmp, target })
    }

    fn option(mut self, o: impl Into<String>) -> Self {
        self.target.options.push(o.into());
        self
    }

    fn key(self, name: &str) -> Self {
        let f = self.dir.join(name).display().to_string();
        self.option(format!("IdentityFile={f}")).option("PreferredAuthentications=publickey")
    }

    fn trusting(self) -> Self {
        self.option("StrictHostKeyChecking=accept-new")
    }

    fn built_in(&self) -> bool {
        self.target.engine.is_built_in()
    }

    async fn connect(&self) -> Result<Master, String> {
        let master = Master::new(self.target.clone()).unwrap();
        let s = Session::open(&master).await.map_err(|e| format!("{e:#}"))?;
        assert!(s.realpath(".").await.unwrap().starts_with('/'));
        Ok(master)
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.tmp.join("asked")).unwrap()
    }

    fn known(&self) -> String {
        std::fs::read_to_string(self.tmp.join("known")).unwrap_or_default()
    }

    async fn end(self, m: Master) {
        m.close().await.unwrap();
        std::fs::remove_dir_all(&self.tmp).unwrap();
    }
}

macro_rules! login {
    ($($a:expr),*) => {
        match Login::new($($a),*) {
            Some(l) => l,
            None => {
                eprintln!("skipped: set SHELLSHIP_LOGIN_DIR");
                return;
            }
        }
    };
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap().trim().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_then_known_server() {
    let l = login!("unknown", KEYS, "yes\n").key("ed25519");
    let m = l.connect().await.unwrap();
    let asked = l.asked();
    assert!(asked.contains("The authenticity of host '[127.0.0.1]:2223") && asked.contains("ED25519 key fingerprint is: SHA256:") && asked.contains("continue connecting"), "{asked}");
    assert!(l.known().starts_with("[127.0.0.1]:2223 ssh-ed25519 "), "{}", l.known());
    m.close().await.unwrap();
    let m = l.connect().await.unwrap();
    assert_eq!(l.asked(), asked, "a known server is not asked about again");
    l.end(m).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn untrusted_server() {
    let l = login!("untrusted", KEYS, "-\n").key("ed25519");
    let e = l.connect().await.err().expect("must not connect");
    assert!(e.contains("Host key verification failed"), "{e}");
    assert_eq!(l.known(), "");
    let l = login!("strict", KEYS, "").key("ed25519").option("StrictHostKeyChecking=yes");
    let e = l.connect().await.err().expect("must not connect");
    assert!(e.contains("strict checking") && e.contains("Host key verification failed"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_server_key() {
    let l = login!("changed", KEYS, "").key("ed25519");
    let other = read(&l.dir.join("other.pub"));
    std::fs::write(l.tmp.join("known"), format!("# a comment\n[127.0.0.1]:2223 {other}\n")).unwrap();
    let e = l.connect().await.err().expect("must not connect");
    assert!(e.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") && e.contains("Host key verification failed"), "{e}");
    assert!(e.contains("sent by the remote host is\nSHA256:"), "{e}");
    assert!(e.contains(&format!("Offending ED25519 key in {}:2", l.tmp.join("known").display())), "{e}");
    assert_eq!(l.asked(), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn password() {
    let l = login!("password", PASSWORD, "wrong\nshellship-test-pw\n").trusting().option("PubkeyAuthentication=no");
    let m = l.connect().await.unwrap();
    assert_eq!(l.asked(), "dev@127.0.0.1's password: \n".repeat(2));
    if l.built_in() {
        // This server allows one channel per connection: more connections, no more questions.
        let (a, b) = tokio::join!(m.exec("echo a; sleep 0.2"), m.exec("echo b; sleep 0.2"));
        assert_eq!((a.unwrap(), b.unwrap()), (b"a\n".to_vec(), b"b\n".to_vec()));
        Session::open(&m.with_slot(1)).await.unwrap();
    } else {
        // It would have to ask again. (These tests fix the socket: another one here.)
        let mut t = l.target.clone();
        t.options.retain(|o| !o.starts_with("ControlPath="));
        t.options.push(format!("ControlPath={}/cm2-%C", l.tmp.display()));
        assert!(Session::open(&Master::new(t).unwrap().with_slot(1)).await.is_err());
    }
    assert_eq!(l.asked().lines().count(), 2);
    l.end(m).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_password() {
    let l = login!("batch", PASSWORD, "").trusting().option("BatchMode=yes").option("IdentityFile=none");
    let e = l.connect().await.err().expect("must not log in");
    assert!(e.contains("Permission denied (") && e.contains("password"), "{e}");
    let l = login!("cancel", PASSWORD, "-\n").trusting().option("PubkeyAuthentication=no").option("NumberOfPasswordPrompts=1");
    l.connect().await.err().expect("must not log in");
    assert_eq!(l.asked().lines().count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn key_types_and_passphrases() {
    for key in ["ed25519", "rsa", "ecdsa"] {
        let l = login!(key, KEYS, "").trusting().key(key);
        let m = l.connect().await.unwrap_or_else(|e| panic!("{key}: {e}"));
        l.end(m).await;
    }
    // Encrypted: OpenSSH's format and the older PEM.
    for key in ["locked", "locked_pem"] {
        let l = login!(key, KEYS, "wrong\nkey pass\n").trusting().key(key);
        let m = l.connect().await.unwrap_or_else(|e| panic!("{key}: {e}"));
        assert_eq!(l.asked(), format!("Enter passphrase for key '{}': \n", l.dir.join(key).display()).repeat(2));
        l.end(m).await;
    }
    // A key the server does not know: no question.
    let l = login!("refused", KEYS, "").trusting().key("other_locked");
    let e = l.connect().await.err().expect("must not log in");
    assert!(e.contains("Permission denied (publickey)"), "{e}");
    assert_eq!(l.asked(), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn key_then_password() {
    let mut l = login!("both", KEY_AND_PASSWORD, "shellship-test-pw\n").trusting().key("ed25519");
    l.target.options.retain(|o| !o.starts_with("Preferred"));
    let m = l.connect().await.unwrap();
    assert_eq!(l.asked(), "dev@127.0.0.1's password: \n");
    l.end(m).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn questions() {
    let l = login!("questions", QUESTIONS, "wrong\nshellship-test-pw\n").trusting().option("PubkeyAuthentication=no");
    let m = l.connect().await.unwrap();
    assert_eq!(l.asked(), "(dev@127.0.0.1) Password: \n".repeat(2));
    l.end(m).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agent() {
    let l = login!("agent", KEYS, "").trusting();
    let sock = read(&l.dir.join("agent"));
    let mut l = l.option("PreferredAuthentications=publickey").option("IdentityFile=none");
    l.target.options.retain(|o| !o.starts_with("IdentityAgent"));
    l.target.options.push(format!("IdentityAgent={sock}"));
    let m = l.connect().await.unwrap();
    m.close().await.unwrap();
    // Only the key named, by its public half.
    let named = l.dir.join("agent_only.pub");
    l.target.options.retain(|o| !o.starts_with("IdentityFile"));
    l.target.options.extend([format!("IdentityFile={}", named.display()), "IdentitiesOnly=yes".into()]);
    let m = l.connect().await.unwrap();
    m.close().await.unwrap();
    l.target.options.retain(|o| !o.starts_with("IdentityFile"));
    l.target.options.push(format!("IdentityFile={}", l.dir.join("other.pub").display()));
    let e = l.connect().await.err().expect("must not log in");
    assert!(e.contains("Permission denied"), "{e}");
}

/// The user's shell on a terminal, and a command on one.
#[tokio::test(flavor = "multi_thread")]
async fn shell_on_a_terminal() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = login!("shell", KEYS, "").trusting().key("ed25519");
    if !l.built_in() {
        return;
    }
    let m = l.connect().await.unwrap();
    for command in [None, Some(&b"exec \"$SHELL\""[..])] {
        let (mut ch, _size) = m.native().unwrap().open_terminal(0, command, "xterm", (80, 24)).await.unwrap();
        ch.stdin.as_mut().unwrap().write_all(b"echo $((40 + 2))-$TERM; exit 7\n").await.unwrap();
        let mut text = Vec::new();
        ch.stdout.take().unwrap().read_to_end(&mut text).await.unwrap();
        assert!(String::from_utf8_lossy(&text).contains("42-xterm"), "{}", String::from_utf8_lossy(&text));
        assert_eq!(ch.wait().await.unwrap(), 7);
    }
    l.end(m).await;
}

/// A server hangs up after a few keys. ShellShip then tries the next ones, and knows it by these words.
#[tokio::test(flavor = "multi_thread")]
async fn too_many_keys() {
    use shellship_core::native::keys::{Kind, new_key, save_pair};
    let mut l = login!("many", KEYS, "").trusting();
    l.target.options.retain(|o| !o.starts_with("Identity"));
    l = l.option("IdentityAgent=none");
    // The newest OpenSSH takes 12.
    for n in 0..14 {
        let path = l.tmp.join(format!("wrong{n}"));
        save_pair(&new_key(Kind::Ed25519, "").unwrap(), &path, "").unwrap();
        l = l.option(format!("IdentityFile={}", path.display()));
    }
    let e = l.connect().await.err().expect("no such key");
    assert!(e.contains("Too many authentication failures"), "{e}");
}

/// ShellShip's key store, behind its own agent and before the user's.
#[tokio::test(flavor = "multi_thread")]
async fn key_store() {
    use shellship_core::agent::{Keys, QUESTION, serve};
    use shellship_core::{keystore, native::keys, native::prompt::Prompter};
    let mut l = login!("store", KEYS, "key pass\nkey pass\n").trusting().option("IdentityFile=none").option("PreferredAuthentications=publickey");
    let ask = Prompter { env: l.target.env.clone(), silent: false };
    let store = keystore::Store::new(l.tmp.join("store"));
    store.create("master").unwrap();
    let mut prints = Vec::new();
    for name in ["other", "locked", "locked_pem"] {
        let (key, comment) = keys::read(&l.dir.join(name), &ask).await.unwrap();
        assert!(comment.starts_with("dev@"), "{comment}");
        prints.push(keystore::fingerprint(key.public_key()));
        store.add(key, &comment, name).unwrap();
    }
    let answers = |l: &Login, a: &str| std::fs::write(l.tmp.join("answers"), a).unwrap();
    let questions = |l: &Login| l.asked().matches(QUESTION).count();
    let store = std::sync::Arc::new(Keys::new(store, ask));
    let sock = l.tmp.join("our agent");
    let theirs = read(&l.dir.join("agent"));
    tokio::spawn(serve(tokio::net::UnixListener::bind(&sock).unwrap(), Some(store.clone()), Some(theirs.into()), std::sync::Arc::new(|_| false)));
    let ours = format!("IdentityAgent=\"{}\"", sock.display());
    l.target.options.retain(|o| !o.starts_with("IdentityAgent"));
    l.target.options.push(ours.clone());

    // Asked once, when the server takes the second key.
    store.store.lock();
    answers(&l, "wrong\nmaster\n");
    for _ in 0..2 {
        let m = l.connect().await.unwrap();
        m.close().await.unwrap();
    }
    assert_eq!(questions(&l), 2, "{}", l.asked());
    // An RSA key.
    store.store.remove(&prints[1]).unwrap();
    let m = l.connect().await.unwrap();
    m.close().await.unwrap();
    // A key of the user's agent needs no master password.
    store.store.remove(&prints[2]).unwrap();
    store.store.lock();
    let m = l.connect().await.unwrap();
    m.close().await.unwrap();
    assert_eq!(questions(&l), 2);

    // A jump host gets the agent as well: ssh hands its own on, the built-in
    // engine takes it from the environment.
    assert!(store.store.unlock("master").unwrap());
    let (key, _) = keys::read(&l.dir.join("ed25519"), &Prompter { env: vec![], silent: true }).await.unwrap();
    store.store.add(key, "", "ed25519").unwrap();
    store.store.lock();
    answers(&l, "master\n");
    l.target.options.retain(|o| !o.starts_with("Identity"));
    l.target.options.extend([if l.built_in() { "IdentityAgent=none".into() } else { ours.clone() }, format!("IdentityFile={}", l.dir.join("rsa").display()), "ProxyJump=itest-jump".into()]);
    l.target.env.push(("SSH_AUTH_SOCK".into(), sock.display().to_string()));
    let m = l.connect().await.unwrap();
    m.close().await.unwrap();
    assert_eq!(questions(&l), 3, "{}", l.asked());

    // Cancelled.
    store.store.lock();
    answers(&l, "-\n");
    l.target.options.retain(|o| !o.starts_with("Identity") && !o.starts_with("ProxyJump"));
    l.target.options.extend([ours, "IdentityFile=none".into()]);
    // The user's agent still has a key.
    let m = l.connect().await.unwrap();
    m.close().await.unwrap();
    assert_eq!(questions(&l), 4);
    assert!(!store.store.is_unlocked());
}

#[tokio::test(flavor = "multi_thread")]
async fn certificates() {
    let l = login!("cert", CERTIFICATES, "").key("signed");
    let ca = read(&l.dir.join("ca.pub"));
    std::fs::write(l.tmp.join("known"), format!("@cert-authority *.example,127.* {ca}\n")).unwrap();
    let l = l.option("HostKeyAlias=127.0.0.1").option("StrictHostKeyChecking=yes");
    let m = l.connect().await.unwrap();
    m.close().await.unwrap();
    // The certificate does not name this server.
    std::fs::write(l.tmp.join("known"), format!("@cert-authority * {ca}\n")).unwrap();
    let mut l = l;
    l.target.options.retain(|o| !o.starts_with("HostKeyAlias"));
    l.target.options.push("HostKeyAlias=elsewhere".into());
    let e = l.connect().await.err().expect("must not connect");
    assert!(e.contains("Host key verification failed"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn on_the_way() {
    // The jump host has its own settings in ~/.ssh/config.
    let l = login!("jump", KEYS, "").trusting().key("ed25519").option("ProxyJump=itest-jump");
    let m = l.connect().await.unwrap();
    l.end(m).await;
    let l = login!("jumps", KEYS, "").trusting().key("ed25519").option("ProxyJump=itest-jump,dev@itest-jump:2223");
    let m = l.connect().await.unwrap();
    l.end(m).await;
    let l = login!("command", KEYS, "").trusting().key("ed25519").option("ProxyCommand=busybox nc %h %p");
    let m = l.connect().await.unwrap();
    l.end(m).await;
}

/// What the Server Information window shows.
#[tokio::test(flavor = "multi_thread")]
async fn ciphers_and_server_key() {
    let l = login!("security", KEYS, "").trusting().key("ed25519").option("Ciphers=aes256-ctr").option("MACs=hmac-sha2-256-etm@openssh.com");
    let m = l.connect().await.unwrap();
    let s = m.security().await.unwrap();
    let o = std::process::Command::new("ssh-keygen").args(["-lf", "/etc/ssh/ssh_host_ed25519_key.pub"]).output().unwrap();
    let print = String::from_utf8(o.stdout).unwrap();
    assert_eq!((s.key.as_str(), s.fingerprint.as_str()), ("ssh-ed25519", print.split(' ').nth(1).unwrap()));
    assert_eq!((s.cipher.as_str(), s.mac.as_str(), s.compression.as_str()), ("aes256-ctr", "hmac-sha2-256-etm@openssh.com", "none"));
    assert!(s.software.starts_with("OpenSSH_") && !s.kex.is_empty(), "{s:?}");
    // Through another server: not that one's.
    let j = login!("security-jump", KEYS, "").trusting().key("ed25519").option("ProxyJump=itest-jump").option("Ciphers=aes128-gcm@openssh.com");
    let mj = j.connect().await.unwrap();
    let s = mj.security().await.unwrap();
    assert_eq!((s.cipher.as_str(), s.mac.as_str()), ("aes128-gcm@openssh.com", ""));
    assert_eq!(l.asked() + &j.asked(), "");
    l.end(m).await;
    j.end(mj).await;
}

/// A command in place of the server's SFTP subsystem.
#[tokio::test(flavor = "multi_thread")]
async fn own_sftp_command() {
    let mut l = login!("sftpcmd", KEYS, "").trusting().key("ed25519");
    let mark = l.tmp.join("used");
    l.target.sftp_server = Some(format!("touch '{}'; exec /usr/lib/ssh/sftp-server", mark.display()));
    let m = l.connect().await.unwrap();
    assert_eq!(Session::open(&m).await.unwrap().protocol(), "SFTP");
    assert!(mark.exists());
    m.close().await.unwrap();
    // Nothing goes past it with shell commands, which could have other rights.
    // This one refuses all changes of permissions.
    l.target.sftp_server = Some("exec /usr/lib/ssh/sftp-server -P setstat,fsetstat".into());
    let m = l.connect().await.unwrap();
    let s = Session::open(&m).await.unwrap();
    let file = l.tmp.join("file");
    std::fs::write(&file, "x").unwrap();
    let before = std::fs::metadata(&file).unwrap().mode();
    let target = attributes::Target { path: file.to_str().unwrap().to_string(), is_dir: false, is_link: false };
    let change = attributes::Change { modes: attributes::Modes::parse("0750").unwrap(), ..Default::default() };
    let errors = attributes::change_remote(&m, &s, &[target], &change, &Default::default(), &Default::default()).await.unwrap();
    assert_eq!((errors.len(), std::fs::metadata(&file).unwrap().mode()), (1, before), "{errors:?}");
    m.close().await.unwrap();
    // No other way in when it does not work: the user would be somebody else.
    l.target.sftp_server = Some("no-such-program".into());
    let e = l.connect().await.err().expect("must not connect");
    assert!(e.contains("no-such-program"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable() {
    let l = login!("refused2", 9, "").trusting();
    let e = l.connect().await.err().expect("nothing listens there");
    assert!(e.contains("ssh: connect to host 127.0.0.1 port 9: Connection refused"), "{e}");
    let mut l = login!("nohost", 22, "").trusting();
    l.target.host = "no-such-host.invalid".into();
    let e = l.connect().await.err().expect("no such host");
    assert!(e.contains("ssh: Could not resolve hostname no-such-host.invalid"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_end_as_they_should() {
    let l = login!("ends", KEYS, "").trusting().key("ed25519");
    let m = l.connect().await.unwrap();
    // More input than the command reads, or the connection takes.
    let big = vec![b'x'; 40 << 20];
    let out = m.open_exec(b"exit 7").await.unwrap().output(&big).await.unwrap();
    assert_eq!(out.code, 7);
    let out = m.open_exec(b"cat").await.unwrap().output(&big).await.unwrap();
    assert!(out.code == 0 && out.stdout == big);
    let out = m.open_exec(b"echo oops >&2; exit 3").await.unwrap().output(b"").await.unwrap();
    assert_eq!((out.code, out.stderr.as_str()), (3, "oops"));
    // Dropped while it runs: it goes away.
    let mut c = m.open_exec(b"echo $$; exec sleep 4711").await.unwrap();
    let mut pid = String::new();
    tokio::io::AsyncBufReadExt::read_line(&mut tokio::io::BufReader::new(c.stdout.take().unwrap()), &mut pid).await.unwrap();
    drop(c);
    // The server leaves a program alone that prints nothing.
    m.exec(&format!("kill {}", pid.trim())).await.unwrap();
    if l.built_in() {
        // The server's side of the connection dies.
        let e = m.exec("kill -9 $PPID; sleep 1").await.expect_err("the connection is gone");
        assert!(format!("{e:#}").starts_with("ssh: "), "{e:#}");
        assert!(!m.is_connected().await);
        assert_eq!(m.exec("echo back").await.unwrap(), b"back\n", "the next request logs in again");
    }
    l.end(m).await;
}

/// ShellShip's own key files and agent requests, checked with OpenSSH's tools.
#[tokio::test(flavor = "multi_thread")]
async fn keys_and_agent_agree_with_openssh() {
    use shellship_core::native::keys::{self, Kind};
    let l = login!("tools", KEYS, "wrong\nnew pass\n");
    let run = |program: &str, args: &[&str]| {
        let o = std::process::Command::new(program).args(args).output().unwrap();
        assert!(o.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let ask = shellship_core::native::prompt::Prompter { env: l.target.env.clone(), silent: false };
    for (kind, name) in [(Kind::Ed25519, "a"), (Kind::Rsa, "b"), (Kind::Ecdsa, "c")] {
        let path = l.tmp.join(name);
        let f = path.to_str().unwrap();
        keys::save_pair(&keys::new_key(kind, "a comment").unwrap(), &path, "pass").unwrap();
        let public = std::fs::read_to_string(l.tmp.join(format!("{name}.pub"))).unwrap();
        assert_eq!(run("ssh-keygen", &["-y", "-P", "pass", "-f", f]), public);
        keys::change_passphrase(&path, "pass", "new pass").unwrap();
        assert_eq!(run("ssh-keygen", &["-y", "-P", "new pass", "-f", f]), public);
        // And the other way round.
        run("ssh-keygen", &["-q", "-p", "-P", "new pass", "-N", "third", "-f", f]);
        keys::change_passphrase(&path, "third", "new pass").unwrap();
        std::fs::write(l.tmp.join("answers"), "wrong\nnew pass\n").unwrap();
        keys::agent_add(&path, &ask).await.unwrap();
        let print = run("ssh-keygen", &["-l", "-f", f]).split_whitespace().nth(1).unwrap().to_string();
        assert!(run("ssh-add", &["-l"]).contains(&print));
        assert!(keys::agent_fingerprints().await.unwrap().contains(&print));
        keys::agent_remove(&path).await.unwrap();
        assert!(!run("ssh-add", &["-l"]).contains(&print));
    }
    assert!(l.asked().contains(&format!("Bad passphrase, try again for {}: ", l.tmp.join("a").display())), "{}", l.asked());
}

/// The log at its longest has what a login did, and nothing that the user typed.
#[tokio::test(flavor = "multi_thread")]
async fn log_without_secrets() {
    use shellship_core::log::{CONNECTIONS, Level};
    CONNECTIONS.set_level(Level::Debug);
    let from = CONNECTIONS.after(0).last().map_or(0, |l| l.number);
    let secret = "s3cret-of-the-user";
    let l = login!("log-password", PASSWORD, &format!("{secret}-wrong\nshellship-test-pw\n")).trusting().option("PubkeyAuthentication=no");
    let m = l.connect().await.unwrap();
    m.exec("echo in the log").await.unwrap();
    let mut lines = 0;
    let progress = shellship_core::transfer::Progress::default();
    shellship_core::shell::run_command(&m, "/", &format!("echo {secret}"), &progress, &mut |_| lines += 1).await.unwrap();
    assert_eq!(lines, 1);
    l.end(m).await;
    // An encrypted key, a way there and an SFTP program that have a password in their commands.
    let mut l = login!("log-key", KEYS, "key pass wrong\nkey pass\n").trusting().key("locked").option(format!("ProxyCommand=sh -c 'x={secret}; exec busybox nc 127.0.0.1 {KEYS}'"));
    l.target.sftp_server = Some(format!("x={secret} /usr/lib/ssh/sftp-server"));
    let m = l.connect().await.unwrap();
    l.end(m).await;
    let l = login!("log-refused", PASSWORD, &format!("{secret}\n")).trusting().option("PubkeyAuthentication=no").option("NumberOfPasswordPrompts=1");
    let e = l.connect().await.err().expect("must not log in");
    CONNECTIONS.set_level(Level::Normal);
    let text: Vec<String> = CONNECTIONS.after(from).into_iter().map(|l| format!("{} {}", l.server, l.text)).collect();
    let text = text.join("\n");
    println!("{text}");
    for part in ["in the log", "a command of yours", "SFTP server command of this connection", "resolve .", "password", "ProxyCommand"] {
        assert!(text.contains(part) || part == "ProxyCommand" && text.contains("proxy command"), "{part}: {text}");
    }
    for part in [secret, "shellship-test-pw", "key pass", "PRIVATE KEY"] {
        assert!(!text.contains(part) && !e.contains(part), "{part}: {text}");
    }
}
