//! Small system helpers: config and cache folders, PATH lookup, shell-style
//! argument splitting, unique numbers.

use std::path::{Path, PathBuf};

use shellship_core::os;
use shellship_core::rules::safe_name;

pub use shellship_core::os::{cache_dir, config_dir, data_dir, state_dir};

/// Where the local copy of a server file is kept: ~/.cache/shellship/KIND/SERVER/PATH.
/// `..` in a path from the server does not lead out of it.
pub fn server_copy(kind: &str, server: &str, path: &str) -> PathBuf {
    let name = |n: &str| if cfg!(windows) { safe_name(n) } else { n.into() };
    let server = match server {
        "." | ".." => "_".to_string(),
        s => name(&s.replace('/', "_")),
    };
    let mut p = cache_dir().join("shellship").join(kind).join(server);
    // Here “A” and “a” would have the same copy.
    if os::FOLDS_CASE && path.contains(char::is_uppercase) {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        path.hash(&mut h);
        p.push(format!("{:08x}", h.finish() as u32));
    }
    p.extend(path.split('/').filter(|n| !["", ".", ".."].contains(n)).map(name));
    p
}

/// The folder of [`server_copy`]'s `file`, made only for the user: on the
/// server others may not be allowed to read it.
pub fn make_copy_dir(file: &Path) -> std::io::Result<()> {
    shellship_core::private::make_dir(&cache_dir().join("shellship"))?;
    file.parent().map_or(Ok(()), std::fs::create_dir_all)
}

/// The full path of `program`: itself if it contains a slash, otherwise the
/// first executable match in $PATH.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let full = program.contains('/') || cfg!(windows) && program.contains('\\');
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = if full { vec![PathBuf::new()] } else { std::env::split_paths(&path).chain(more_folders()).collect() };
    let names: Vec<String> = match Path::new(program).extension().and_then(|e| e.to_str()) {
        Some(e) if cfg!(windows) && ENDINGS.iter().any(|x| x[1..].eq_ignore_ascii_case(e)) => vec![program.into()],
        _ if cfg!(windows) => ENDINGS.iter().map(|e| format!("{program}{e}")).collect(),
        _ => vec![program.into()],
    };
    dirs.iter().filter(|d| full || d.is_absolute()).flat_map(|d| names.iter().map(|n| d.join(n))).find(|p| os::is_program(p))
}

/// The files that Windows starts as programs, in its order.
const ENDINGS: [&str; 4] = [".com", ".exe", ".bat", ".cmd"];

/// Where programs are that $PATH leaves out: an application that the user
/// starts with a click has a short one on macOS.
fn more_folders() -> Vec<PathBuf> {
    if cfg!(windows) {
        let programs = os::folder_of("LOCALAPPDATA").map(|d| d.join("Programs")).into_iter().chain(os::folder_of("ProgramFiles"));
        let folders = ["Microsoft VS Code/bin", "WinMerge", "KDiff3", "KDiff3/bin", "Meld", "Beyond Compare 5", "WezTerm", "Alacritty"];
        programs.flat_map(|d| folders.map(|f| d.join(f))).chain(os::folder_of("LOCALAPPDATA").map(|d| d.join("Microsoft").join("WindowsApps"))).collect()
    } else if cfg!(target_os = "macos") {
        let code = "/Applications/Visual Studio Code.app/Contents/Resources/app/bin";
        let terminals = ["kitty", "WezTerm", "Alacritty"].map(|a| format!("/Applications/{a}.app/Contents/MacOS").into());
        ["/opt/homebrew/bin", "/usr/local/bin", code].map(PathBuf::from).into_iter().chain(terminals).collect()
    } else {
        Vec::new()
    }
}

/// Split a command line as a POSIX shell would, without expansions: quotes
/// ('…' literal, "…" with \" \\ \$ \` escapes), backslash escapes, # comments.
/// On Windows a backslash only belongs to a path.
pub fn shell_split(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            '#' if !in_word => break,
            '\\' if !cfg!(windows) => {
                in_word = true;
                match chars.next() {
                    Some('\n') => {}
                    Some(n) => cur.push(n),
                    None => return Err("Text ended just after a \\ character.".into()),
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(n) => cur.push(n),
                        None => return Err("Text ended before the matching quote was found for '.".into()),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if !cfg!(windows) => match chars.peek().copied() {
                            Some(n @ ('"' | '\\' | '$' | '`')) => {
                                chars.next();
                                cur.push(n);
                            }
                            Some('\n') => {
                                chars.next();
                            }
                            _ => cur.push('\\'),
                        },
                        Some(n) => cur.push(n),
                        None => return Err("Text ended before the matching quote was found for \".".into()),
                    }
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    if out.is_empty() {
        return Err("Text was empty (or contained only whitespace).".into());
    }
    Ok(out)
}

/// A number unlikely to repeat within this process or across processes.
pub fn unique() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_copies_stay_in_the_cache() {
        // Other tests have a home folder of their own for a while.
        let _alone = crate::settings::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let base = cache_dir().join("shellship").join("edit");
        assert_eq!(server_copy("edit", "host:2222", "/etc/a b"), base.join(if cfg!(windows) { "host%3A2222/etc/a b" } else { "host:2222/etc/a b" }));
        assert!(server_copy("edit", "h", r"/x/..\..\c:\y").starts_with(base.join("h").join("x")));
        assert_ne!(server_copy("edit", "h", "/A"), server_copy("edit", "h", "/a"));
        if os::FOLDS_CASE {
            assert_ne!(server_copy("edit", "h", "/A").to_string_lossy().to_lowercase(), server_copy("edit", "h", "/a").to_string_lossy().to_lowercase());
        }
        assert_eq!(server_copy("edit", "host", "/../../../.bashrc"), base.join("host/.bashrc"));
        assert_eq!(server_copy("edit", "..", "a/./../b"), base.join("_/a/b"));
        assert_eq!(server_copy("edit", "a/../b", "x"), base.join("a_.._b/x"));
    }

    #[test]
    fn shell_words() {
        assert_eq!(shell_split("kitty --directory {dir} -- {cmd}").unwrap(), ["kitty", "--directory", "{dir}", "--", "{cmd}"]);
        assert_eq!(shell_split(r#"code --wait "my file" 'a b'"#).unwrap(), ["code", "--wait", "my file", "a b"]);
        if cfg!(windows) {
            assert_eq!(shell_split(r#"C:\a\b.exe "C:\Program Files\" x"#).unwrap(), [r"C:\a\b.exe", r"C:\Program Files\", "x"]);
        } else {
            assert_eq!(shell_split(r"c\ d").unwrap(), ["c d"]);
            assert_eq!(shell_split(r#"x "a\"b\n""#).unwrap(), ["x", "a\"b\\n"]);
        }
        assert_eq!(shell_split("a ''").unwrap(), ["a", ""]);
        assert_eq!(shell_split("a # comment").unwrap(), ["a"]);
        assert!(shell_split("  ").is_err());
        assert!(shell_split("'open").is_err());
    }

    #[test]
    fn programs() {
        assert!(find_program(if cfg!(windows) { "cmd" } else { "sh" }).is_some());
        assert!(find_program("no-such-program-shellship").is_none());
    }
}

/// A command that starts an application (editor, VS Code, terminal) the way
/// desktops do: in its own systemd scope (`app-shellship-<name>-<n>.scope`) when
/// a systemd user session is there. Otherwise the application would run in
/// ShellShip's own unit, and what it leaves behind (VS Code's crash reporter)
/// would keep that unit alive after ShellShip quits, so a later D-Bus launch of
/// ShellShip reusing the unit's name fails ("unit is invalid"). `program` must
/// exist (check with `find_program`): errors after the scope starts are not
/// reported.
pub fn app_command(program: &str) -> std::process::Command {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let session = std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("systemd").is_dir());
    match find_program("systemd-run").filter(|_| session) {
        Some(run) => {
            let name: String = std::path::Path::new(program)
                .file_name()
                .map(|n| n.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect())
                .unwrap_or_default();
            let unit = format!("app-shellship-{name}-{}-{}.scope", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
            let mut cmd = std::process::Command::new(run);
            cmd.args(["--user", "--scope", "--collect", "--quiet", "--unit", &unit, "--"]).arg(program);
            cmd
        }
        None => std::process::Command::new(program),
    }
}

/// A program that works for ShellShip, without a window of its own.
pub fn tool(program: &str) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    os::quiet(&mut c);
    c
}

/// Start an application with its arguments. It goes on after ShellShip.
pub fn start(argv: &[String], dir: Option<&Path>) -> Result<(), String> {
    use std::process::Stdio;
    let Some((program, args)) = argv.split_first() else { return Err("The command is empty".into()) };
    let path = find_program(program).ok_or_else(|| format!("Can't start {program}: not found"))?;
    let mut c = if cfg!(target_os = "linux") { app_command(program) } else { std::process::Command::new(&path) };
    if cfg!(windows) && path.extension().is_some_and(|e| ["bat", "cmd"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
        // Only the program that it starts has a window.
        os::quiet(&mut c);
    }
    if let Some(d) = dir {
        c.current_dir(if d.is_dir() { d.into() } else { os::home() });
    }
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null());
    if cfg!(target_os = "macos") && program == "open" {
        // It ends when the program has started, and says why when it has not.
        let out = c.stderr(Stdio::piped()).output().map_err(|e| format!("Can't start {program}: {e}"))?;
        return if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) };
    }
    c.stderr(Stdio::null()).spawn().map(|_| ()).map_err(|e| format!("Can't start {program}: {e}"))
}

/// ShellShip as a program that runs in a terminal. The one with windows can't on
/// Windows, and has another beside it.
pub(crate) fn console_program() -> String {
    let me = std::env::current_exe().unwrap_or_else(|_| "shellship".into());
    let other = me.with_file_name("shellship-cli.exe");
    if cfg!(windows) && other.is_file() { other } else { me }.display().to_string()
}
