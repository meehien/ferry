//! The Terminal button: a terminal in the current folder. On a server it
//! runs `ssh -t` over the tab's shared connection (or ShellShip's own relay, see
//! terminal_relay.rs), so it opens instantly, already logged in, in the same
//! folder.

use std::path::PathBuf;
use std::process::Stdio;

use crate::cmdline::{self, Values};
use crate::settings::{self, Settings};
use crate::vfs::Location;

/// Known terminals: id, label and command line. `{dir}` is the working
/// directory, `{cmd}` the command and its arguments (see cmdline.rs).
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

pub fn installed() -> Vec<(&'static str, &'static str)> {
    TERMINALS.iter().filter(|(id, _, _)| crate::util::find_program(id).is_some()).map(|(id, label, _)| (*id, *label)).collect()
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
    if !line.contains("{cmd}") && !line.contains("{cmdline}") {
        return Err("The terminal's command line needs {cmd}, the command that it runs.".into());
    }
    cmdline::arguments(&line, v).map_err(|e| format!("Terminal command: {e}"))
}

/// What starts for an example on a server.
pub(crate) fn example() -> String {
    let v = Values { cmd: ["ssh", "-t", "web"].map(String::from).into(), dir: crate::places::home().display().to_string(), files: Vec::new(), ..cmdline::example(true) };
    // It is shown in these settings.
    arguments(&v).map_or_else(|e| e.replace(" in Settings > Editor and Terminal", ""), |a| cmdline::shown(&a))
}

/// Open a terminal for `loc`.
pub fn open(loc: &Location) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let (dir, cmd): (String, Vec<String>) = match loc {
        Location::Local(p) => (p.display().to_string(), vec![shell, "-l".into()]),
        Location::Remote { server, path } => {
            // The same ControlPath as the tab's connection: instant when it is up, a normal
            // login in the terminal otherwise (also for servers without SFTP).
            let remote = if path.is_empty() {
                "exec \"$SHELL\" -l".to_string()
            } else {
                format!("cd {} && exec \"$SHELL\" -l", shellship_core::ssh::shell_quote(path))
            };
            // An open connection keeps its engine when the setting changes.
            let open = crate::conn::peek(server);
            let built_in = match &open {
                Some(c) => c.master.native().is_some(),
                None => crate::engine::for_server(&server.label()).is_built_in(),
            };
            if built_in {
                let cmd = crate::terminal_relay::command(server, &remote);
                return start(loc, &home, cmd);
            }
            let master = match open {
                Some(c) => c.master.clone(),
                None => shellship_core::ssh::Master::new(crate::conn::target_for(server)).map_err(|e| e.to_string())?,
            };
            let mut cmd = vec!["ssh".to_string()];
            cmd.extend(master.ssh_args());
            // Interactive: a tty, and prompts (if the shared connection is gone) in the terminal.
            cmd.extend(["-t".into(), "--".into(), server.host.clone()]);
            cmd.push(remote);
            (home, cmd)
        }
    };
    start(loc, &dir, cmd)
}

/// Open a terminal on this computer that runs `cmd`.
pub(crate) fn run(dir: &str, cmd: Vec<String>) -> Result<(), String> {
    start(&Location::Local(dir.into()), dir, cmd)
}

/// Start the terminal program with `cmd` in it.
fn start(loc: &Location, dir: &str, cmd: Vec<String>) -> Result<(), String> {
    let login = settings::peek(|s| cmdline::needs_login(&line(s)));
    let place = loc.clone();
    let mut v = crate::commands::for_place(&place)?;
    if login && let Some(server) = loc.server() {
        crate::commands::add_login(&mut v, server, crate::rt::block_on(crate::sshconfig::resolve(crate::conn::target_for(server))))?;
    }
    let argv = arguments(&Values { dir: dir.into(), cmd, ..v })?;
    let Some((program, args)) = argv.split_first() else { return Err("The terminal command is empty".into()) };
    let cwd = PathBuf::from(dir);
    if crate::util::find_program(program).is_none() {
        return Err(format!("Can't start {program}: not found"));
    }
    crate::util::app_command(program)
        .args(args)
        .current_dir(if cwd.is_dir() { cwd } else { "/".into() })
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Can't start {program}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_lines() {
        let v = Values { dir: "/a b".into(), cmd: ["ssh", "-t", "host", "cd '/a b' && exec \"$SHELL\" -l"].map(String::from).into(), ..Values::default() };
        for (id, _, line) in TERMINALS {
            let argv = cmdline::arguments(line, &v).unwrap();
            assert_eq!(argv[0], *id);
            assert!(argv.ends_with(&v.cmd), "{id}");
            assert_eq!(argv.iter().any(|a| a.ends_with("/a b")), *id != "xterm");
        }
    }

    #[test]
    fn own_lines() {
        let mut s = Settings { terminal: "konsole".into(), ..Settings::default() };
        assert_eq!(line(&s), "konsole --workdir {dir} -e {cmd}");
        set_line(&mut s, "konsole --new-tab --profile Work --workdir {dir} -e {cmd}");
        assert!(line_is_own(&s) && line(&s).contains("--profile Work"));
        // Another terminal has its own, and the first comes back.
        s.terminal = "kitty".into();
        assert!(!line_is_own(&s) && line(&s).starts_with("kitty "));
        s.terminal = "konsole".into();
        assert!(line(&s).contains("--profile Work"));
        set_line(&mut s, "konsole --workdir {dir} -e {cmd}");
        assert!(!line_is_own(&s));
    }
}
