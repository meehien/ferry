//! The Terminal button: a terminal in the current folder. On a server it
//! runs `ssh -t` over the tab's shared connection (or ShellShip's own relay, see
//! terminal_relay.rs), so it opens instantly, already logged in, in the same
//! folder.

use std::path::PathBuf;
use std::process::Stdio;


use crate::settings;
use crate::vfs::Location;

/// Known terminals: id, label, argv template. `{dir}` is the working
/// directory, `{cmd}` the command and its arguments.
pub const TERMINALS: &[(&str, &str, &[&str])] = &[
    ("konsole", "Konsole", &["konsole", "--workdir", "{dir}", "-e", "{cmd}"]),
    ("ptyxis", "Ptyxis", &["ptyxis", "--new-window", "--working-directory={dir}", "--", "{cmd}"]),
    ("kgx", "Console (GNOME)", &["kgx", "--working-directory={dir}", "--", "{cmd}"]),
    ("gnome-terminal", "GNOME Terminal", &["gnome-terminal", "--working-directory={dir}", "--", "{cmd}"]),
    ("ghostty", "Ghostty", &["ghostty", "--working-directory={dir}", "-e", "{cmd}"]),
    ("kitty", "kitty", &["kitty", "--directory", "{dir}", "{cmd}"]),
    ("alacritty", "Alacritty", &["alacritty", "--working-directory", "{dir}", "-e", "{cmd}"]),
    ("wezterm", "WezTerm", &["wezterm", "start", "--cwd", "{dir}", "--", "{cmd}"]),
    ("foot", "foot", &["foot", "--working-directory={dir}", "{cmd}"]),
    ("xfce4-terminal", "Xfce Terminal", &["xfce4-terminal", "--working-directory={dir}", "-x", "{cmd}"]),
    ("xterm", "XTerm", &["xterm", "-e", "{cmd}"]),
];

pub fn installed() -> Vec<(&'static str, &'static str)> {
    TERMINALS.iter().filter(|(_, _, argv)| crate::util::find_program(argv[0]).is_some()).map(|(id, label, _)| (*id, *label)).collect()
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

/// Fill a template: `{dir}` anywhere in a word; a word that is exactly
/// `{cmd}` becomes the whole command; `{cmdline}` the command as one string.
pub fn expand(template: &[String], dir: &str, cmd: &[String]) -> Vec<String> {
    let cmdline = cmd.iter().map(|c| shellship_core::ssh::shell_quote(c)).collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    for word in template {
        if word == "{cmd}" {
            out.extend(cmd.iter().cloned());
        } else {
            out.push(word.replace("{dir}", dir).replace("{cmdline}", &cmdline));
        }
    }
    out
}

fn template() -> Result<Vec<String>, String> {
    let s = settings::get();
    if s.terminal == "custom" {
        return crate::util::shell_split(&s.terminal_custom).map_err(|e| format!("Terminal command: {e}"));
    }
    let id = if s.terminal == "auto" { automatic() } else { Some(s.terminal.as_str()) };
    let id = id.ok_or("No terminal found. Install one, or set a command in Settings > Editor and Terminal.")?;
    let t = TERMINALS.iter().find(|t| t.0 == id).ok_or_else(|| format!("Unknown terminal “{id}”"))?;
    Ok(t.2.iter().map(|s| s.to_string()).collect())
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
                return start(&home, &cmd);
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
    start(&dir, &cmd)
}

/// Start the terminal program with `cmd` in it.
fn start(dir: &str, cmd: &[String]) -> Result<(), String> {
    let argv = expand(&template()?, dir, cmd);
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
    fn templates() {
        let t: Vec<String> = ["konsole", "--workdir", "{dir}", "-e", "{cmd}"].iter().map(|s| s.to_string()).collect();
        let cmd = vec!["ssh".to_string(), "-t".into(), "host".into(), "cd '/a b' && exec \"$SHELL\" -l".into()];
        assert_eq!(expand(&t, "/home/u", &cmd), ["konsole", "--workdir", "/home/u", "-e", "ssh", "-t", "host", "cd '/a b' && exec \"$SHELL\" -l"]);
        let one: Vec<String> = ["x", "--cwd={dir}", "-x", "{cmdline}"].iter().map(|s| s.to_string()).collect();
        assert_eq!(expand(&one, "/d", &["ls".into(), "a b".into()]), ["x", "--cwd=/d", "-x", "'ls' 'a b'"]);
    }
}
