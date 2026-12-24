//! The Terminal button: a terminal in the current folder. On a server it
//! runs `ssh -t` over the tab's shared connection (or ShellShip's own relay, see
//! terminal_relay.rs), so it opens instantly, already logged in, in the same
//! folder.

use std::path::{Path, PathBuf};

use crate::cmdline::{self, Values};
use crate::settings::{self, Settings};
use crate::terminal_relay::{self, What};
use crate::vfs::Location;

/// Known terminals: id, label and command line. `{dir}` is the working
/// directory, `{cmd}` the command and its arguments, `{script}` a file that
/// runs them (see cmdline.rs).
#[cfg(not(any(windows, target_os = "macos")))]
pub const TERMINALS: &[(&str, &str, &str)] = &[
    ("konsole", "Konsole", "konsole --workdir {dir} -e {cmd}"),
    ("ptyxis", "Ptyxis", "ptyxis --new-window --working-directory={dir} -- {cmd}"),
    ("kgx", "Console (GNOME)", "kgx --working-directory={dir} -- {cmd}"),
    ("gnome-terminal", "GNOME Terminal", "gnome-terminal --working-directory={dir} -- {cmd}"),
    ("ghostty", "Ghostty", "ghostty --working-directory={dir} -e {cmd}"),
    ("kitty", "kitty", "kitty --directory {dir} {cmd}"),
    ("alacritty", "Alacritty", "alacritty --working-directory {dir} -e {cmd}"),
    ("wezterm", "WezTerm", "wezterm start --cwd {dir} -- {cmd}"),
    ("foot", "foot", "foot --working-directory={dir} {cmd}"),
    ("xfce4-terminal", "Xfce Terminal", "xfce4-terminal --working-directory={dir} -x {cmd}"),
    ("xterm", "XTerm", "xterm -e {cmd}"),
];
#[cfg(windows)]
pub const TERMINALS: &[(&str, &str, &str)] = &[
    ("wt", "Windows Terminal, new tab", "wt -w 0 new-tab -d {dir} {cmd}"),
    ("wt-window", "Windows Terminal, new window", "wt -w -1 new-tab -d {dir} {cmd}"),
    ("conhost", "Windows Console", "conhost {cmd}"),
    ("alacritty", "Alacritty", "alacritty --working-directory {dir} -e {cmd}"),
    ("wezterm", "WezTerm", "wezterm-gui start --cwd {dir} -- {cmd}"),
];
#[cfg(target_os = "macos")]
pub const TERMINALS: &[(&str, &str, &str)] = &[
    ("default", "Default terminal", "open {script}"),
    ("terminal", "Terminal", "open -a Terminal {script}"),
    ("iterm", "iTerm", "open -a iTerm {script}"),
    ("ghostty", "Ghostty", "open -a Ghostty {script}"),
    ("kitty", "kitty", "kitty --single-instance --directory {dir} {cmd}"),
    ("alacritty", "Alacritty", "alacritty --working-directory {dir} -e {cmd}"),
    ("wezterm", "WezTerm", "wezterm start --cwd {dir} -- {cmd}"),
];

/// For a line of the user's own.
pub(crate) const HINT: &str = if cfg!(windows) {
    "wt -w 0 new-tab -d {dir} {cmd}"
} else if cfg!(target_os = "macos") {
    "open -a Terminal {script}"
} else {
    "konsole --workdir {dir} -e {cmd}"
};

fn is_installed(line: &str) -> bool {
    let mut words = line.split(' ');
    let program = words.next().unwrap_or_default();
    if let (Some("-a"), Some(app)) = (words.next(), words.next()) {
        return ["/Applications", "/System/Applications/Utilities"].iter().any(|d| PathBuf::from(format!("{d}/{app}.app")).is_dir());
    }
    crate::util::find_program(program).is_some()
}

pub fn installed() -> Vec<(&'static str, &'static str)> {
    TERMINALS.iter().filter(|(_, _, line)| is_installed(line)).map(|(id, label, _)| (*id, *label)).collect()
}

/// The terminal "Automatic" picks: the desktop's own first.
fn automatic() -> Option<&'static str> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_ascii_lowercase();
    let mut order: Vec<&str> = Vec::new();
    if desktop.contains("kde") {
        order.push("konsole");
    }
    if desktop.contains("gnome") {
        order.extend(["ptyxis", "kgx", "gnome-terminal"]);
    }
    order.extend(TERMINALS.iter().map(|t| t.0));
    let installed = installed();
    order.into_iter().find(|id| installed.iter().any(|(i, _)| i == id))
}

/// The terminal in use: one of [`TERMINALS`], "custom", or "" if there is none.
fn in_use(s: &Settings) -> &str {
    match s.terminal.as_str() {
        "auto" => automatic().unwrap_or_default(),
        id => id,
    }
}

/// The command line that ShellShip has for the terminal in use.
fn ready_line(s: &Settings) -> &'static str {
    TERMINALS.iter().find(|t| t.0 == in_use(s)).map_or("", |t| t.2)
}

/// The command line of the terminal in use: the user's own, or the ready one.
pub(crate) fn line(s: &Settings) -> String {
    s.terminal_lines.get(in_use(s)).cloned().unwrap_or_else(|| ready_line(s).into())
}

/// Each terminal keeps its own line. The ready one is not stored.
pub(crate) fn set_line(s: &mut Settings, line: &str) {
    let id = in_use(s).to_string();
    if line == ready_line(s) || id.is_empty() {
        s.terminal_lines.remove(&id);
    } else {
        s.terminal_lines.insert(id, line.into());
    }
}

/// The user changed the line of the terminal in use.
pub(crate) fn line_is_own(s: &Settings) -> bool {
    s.terminal_lines.contains_key(in_use(s))
}

pub(crate) fn reset_line() {
    settings::update(settings::Change::Editing, |s| {
        let id = in_use(s).to_string();
        s.terminal_lines.remove(&id);
    });
}

fn arguments(v: &Values) -> Result<Vec<String>, String> {
    let line = settings::peek(|s| Some(line(s)).filter(|l| !l.trim().is_empty()).unwrap_or_else(|| ready_line(s).into()));
    if line.is_empty() {
        return Err(if settings::peek(|s| s.terminal == "custom") { "Enter a command line for the terminal in Settings > Editor and Terminal." } else { "No terminal found. Install one, or set a command line in Settings > Editor and Terminal." }.into());
    }
    if !["{cmd}", "{cmdline}", "{script}"].iter().any(|n| cmdline::has(&line, n)) {
        return Err("The terminal's command line needs {cmd}, the command that it runs.".into());
    }
    cmdline::arguments(&line, v).map_err(|e| format!("Terminal command: {e}"))
}

/// What starts for an example on a server.
pub(crate) fn example() -> String {
    let v = Values { cmd: [vec!["ssh".into()], more_options().unwrap_or_default(), ["-t", "web"].map(String::from).into()].concat(), dir: crate::places::home().display().to_string(), files: Vec::new(), script: "/tmp/ShellShip.command".into(), ..cmdline::example(true) };
    // It is shown in these settings.
    arguments(&v).map_or_else(|e| e.replace(" in Settings > Editor and Terminal", ""), |a| cmdline::shown(&a))
}

/// The user's shell for a terminal of this computer. None: the terminal knows.
fn own_shell() -> Vec<String> {
    if cfg!(windows) {
        if settings::peek(|s| line(s).starts_with("wt ")) {
            return Vec::new();
        }
        return vec![if crate::util::find_program("pwsh").is_some() { "pwsh" } else { "powershell" }.into()];
    }
    vec![std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()), "-l".into()]
}

/// Open a terminal for `loc`.
pub fn open(loc: &Location) -> Result<(), String> {
    let home = shellship_core::os::home();
    let (dir, cmd) = match loc {
        Location::Local(p) => (p.clone(), own_shell()),
        Location::Remote { server, path } => {
            // The same ControlPath as the tab's connection: instant when it is up, a normal
            // login in the terminal otherwise (also for servers without SFTP).
            // An open connection keeps its engine when the setting changes.
            let open = crate::conn::peek(server);
            let at_home = path.is_empty() || open.as_ref().is_some_and(|c| c.home == *path);
            let remote = (!at_home).then(|| shell_in(path));
            let built_in = match &open {
                Some(c) => c.master.native().is_some(),
                None => crate::engine::for_server(&server.label()).is_built_in(),
            };
            let cmd = if built_in {
                terminal_relay::command(What::Server(server.clone(), crate::sites::title(server), remote))
            } else {
                let master = match open {
                    Some(c) => c.master.clone(),
                    None => {
                        let offer = crate::offer::Offer::of(&server.label());
                        let target = crate::conn::target_for(server);
                        let first = crate::rt::block_on(async { offer.ready(target).await.map(|t| t.into_iter().next()) }).map_err(|e| e.to_string())?;
                        shellship_core::ssh::Master::new(first.ok_or("no way to log in")?).map_err(|e| e.to_string())?
                    }
                };
                let mut cmd = vec!["ssh".to_string()];
                cmd.extend(master.ssh_args());
                cmd.extend(more_options()?);
                // Interactive: a tty, and prompts (if the shared connection is gone) in the terminal.
                cmd.extend(["-t".into(), "--".into(), server.host.clone()]);
                cmd.extend(remote);
                named(&home, crate::sites::title(server), cmd)
            };
            (home, cmd)
        }
    };
    start(loc, &dir, cmd)
}

/// The command that starts the user's shell in a folder of a server. A server only shows its welcome text when it is asked
/// for a shell without a command, so this one shows it: the files that sshd, PAM and Dropbear print.
fn shell_in(path: &str) -> String {
    const WELCOME: &str = "[ -e ~/.hushlogin ] || { m=/run/motd.dynamic; for f in $m /etc/motd /run/motd.d/* /etc/motd.d/*; do \
                           [ -f \"$f\" ] || continue; [ \"$f\" != $m ] && [ \"$f\" -ef $m ] && continue; cat \"$f\"; done; } 2>/dev/null";
    // Not in the user's own shell, which can be one with other rules.
    format!("sh -c {}; cd {} && exec \"$SHELL\" -l", shellship_core::ssh::shell_quote(WELCOME), shellship_core::ssh::shell_quote(path))
}

/// What the user adds for ssh in Settings.
fn more_options() -> Result<Vec<String>, String> {
    let line = settings::peek(|s| s.terminal_ssh.clone());
    if line.trim().is_empty() { Ok(Vec::new()) } else { crate::util::shell_split(&line).map_err(|e| format!("The options for ssh: {e}")) }
}

/// Terminals of Windows read the command again, each in its own way.
fn easy_to_quote(dir: &Path, cmd: Vec<String>) -> Vec<String> {
    named(dir, String::new(), cmd)
}

/// The same, with a title for the terminal ("": its own). Elsewhere `ssh` and the shells give it one.
fn named(dir: &Path, title: String, cmd: Vec<String>) -> Vec<String> {
    if cfg!(windows) { terminal_relay::command(What::Here(dir.into(), title, cmd)) } else { cmd }
}

/// Open a terminal on this computer that runs `cmd`.
pub(crate) fn run(dir: &str, cmd: Vec<String>) -> Result<(), String> {
    let dir = Path::new(dir);
    start(&Location::Local(dir.into()), dir, easy_to_quote(dir, cmd))
}

/// A file that a terminal can open like a program. It deletes itself.
fn script(dir: &Path, cmd: &[String]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let quote = shellship_core::ssh::shell_quote;
    let folder = shellship_core::private::new_temp_dir("shellship-terminal")?;
    let file = folder.join("ShellShip.command");
    // No shell has read the user's own start files before it.
    let path = std::env::var("PATH").unwrap_or_default();
    let text = format!(
        "#!/bin/sh\nrm -rf {}\nexport PATH={}\ncd {}\nexec {}\n",
        quote(&folder.to_string_lossy()),
        quote(&path),
        quote(&dir.to_string_lossy()),
        cmd.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
    );
    shellship_core::os::create(&file, shellship_core::os::How::New, 0o700)?.write_all(text.as_bytes())?;
    Ok(file)
}

/// Start the terminal program with `cmd` in it.
fn start(loc: &Location, dir: &Path, cmd: Vec<String>) -> Result<(), String> {
    let line = settings::peek(line);
    let mut v = crate::commands::for_place(loc)?;
    if cmdline::needs_login(&line) && let Some(server) = loc.server() {
        crate::commands::add_login(&mut v, server, crate::rt::block_on(crate::sshconfig::resolve(crate::conn::target_for(server))))?;
    }
    if cmdline::has(&line, "{script}") {
        v.script = script(dir, &cmd).map_err(|e| e.to_string())?.display().to_string();
    }
    let script = v.script.clone();
    let argv = arguments(&Values { dir: dir.display().to_string(), cmd, ..v })?;
    #[cfg(target_os = "macos")]
    if let Some(app) = settings::peek(|s| if line_is_own(s) { None } else { bundle(in_use(s)) }) {
        in_place_of_the_shell(app, script.into(), argv, dir.into());
        return Ok(());
    }
    let _ = script;
    crate::util::start(&argv, Some(dir))
}

/// What terminal-on-macos.js knows a terminal by.
#[cfg(target_os = "macos")]
fn bundle(id: &str) -> Option<&'static str> {
    Some(match id {
        "default" => "default",
        "terminal" => "com.apple.Terminal",
        "iterm" => "com.googlecode.iterm2",
        "ghostty" => "com.mitchellh.ghostty",
        _ => return None,
    })
}

/// Terminals of macOS run a file inside a shell. Asked by a script they take the command alone, if the user
/// allows it: macOS has a question for this, once. `argv`: the usual way, for when that does not work.
#[cfg(target_os = "macos")]
fn in_place_of_the_shell(app: &'static str, script: PathBuf, argv: Vec<String>, dir: PathBuf) {
    use shellship_core::log::{Level, log};
    std::thread::spawn(move || {
        let r = std::process::Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", include_str!("terminal-on-macos.js"), app])
            .args([&script, &script.with_file_name("ShellShip.terminal")])
            .stdin(std::process::Stdio::null())
            .output();
        let why = match r {
            Ok(o) if o.status.success() => return,
            Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
            Err(e) => e.to_string(),
        };
        log(Level::Normal, "terminal", || format!("No window without a shell: {why}"));
        // The file is gone when it has run.
        if script.exists()
            && let Err(e) = crate::util::start(&argv, Some(&dir))
        {
            log(Level::Normal, "terminal", || e);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_lines() {
        let v = Values { dir: "/a b".into(), script: "/x y".into(), cmd: ["ssh", "-t", "host", "cd '/a b' && exec \"$SHELL\" -l"].map(String::from).into(), ..Values::default() };
        for (id, _, line) in TERMINALS {
            let argv = cmdline::arguments(line, &v).unwrap();
            assert!(line.starts_with(&argv[0]));
            if line.contains("{script}") {
                assert_eq!(argv.last().unwrap(), "/x y");
                continue;
            }
            assert!(argv.ends_with(&v.cmd), "{id}");
            assert_eq!(argv.iter().any(|a| a.ends_with("/a b")), !["xterm", "conhost"].contains(id));
        }
    }

    /// The file runs the command in the folder and is gone.
    #[cfg(unix)]
    #[test]
    fn as_a_file() {
        let dir = shellship_core::private::new_temp_dir("shellship it's").unwrap();
        let file = script(&dir, &["sh".into(), "-c".into(), "pwd -P; echo \"$1\"".into(), "x".into(), "a 'b; c".into()]).unwrap();
        let out = std::process::Command::new(&file).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{}\na 'b; c\n", dir.canonicalize().unwrap().display()));
        assert!(!file.parent().unwrap().exists());
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn own_lines() {
        let (first, second) = (TERMINALS[0], TERMINALS[3]);
        let mut s = Settings { terminal: first.0.into(), ..Settings::default() };
        assert_eq!(line(&s), first.2);
        let own = format!("{} --profile Work", first.2);
        set_line(&mut s, &own);
        assert!(line_is_own(&s) && line(&s) == own);
        // Another terminal has its own, and the first comes back.
        s.terminal = second.0.into();
        assert!(!line_is_own(&s) && line(&s) == second.2);
        s.terminal = first.0.into();
        assert_eq!(line(&s), own);
        set_line(&mut s, first.2);
        assert!(!line_is_own(&s));
    }
}
