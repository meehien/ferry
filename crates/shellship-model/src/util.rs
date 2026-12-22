//! Small system helpers: config and cache folders, PATH lookup, shell-style
//! argument splitting, unique numbers.

use std::path::{Component, Path, PathBuf};

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback))
}

/// `$XDG_CONFIG_HOME`, or ~/.config.
pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

/// `$XDG_CACHE_HOME`, or ~/.cache.
pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
}

/// Where the local copy of a server file is kept: ~/.cache/shellship/KIND/SERVER/PATH.
/// `..` in a path from the server does not lead out of it.
pub fn server_copy(kind: &str, server: &str, path: &str) -> PathBuf {
    let server = match server {
        "." | ".." => "_".to_string(),
        s => s.replace('/', "_"),
    };
    let mut p = cache_dir().join("shellship").join(kind).join(server);
    p.extend(Path::new(path).components().filter(|c| matches!(c, Component::Normal(_))));
    p
}

/// The folder of [`server_copy`]'s `file`, made only for the user: on the
/// server others may not be allowed to read it.
pub fn make_copy_dir(file: &Path) -> std::io::Result<()> {
    shellship_core::private::make_dir(&cache_dir().join("shellship"))?;
    file.parent().map_or(Ok(()), std::fs::create_dir_all)
}

/// `$XDG_DATA_HOME`, or ~/.local/share.
pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

/// `$XDG_STATE_HOME`, or ~/.local/state.
pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state")
}

/// The full path of `program`: itself if it contains a slash, otherwise the
/// first executable match in $PATH.
pub fn find_program(program: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |p: &std::path::Path| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if program.contains('/') {
        let p = PathBuf::from(program);
        return runnable(&p).then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(program)).find(|p| runnable(p))
}

/// Split a command line as a POSIX shell would, without expansions: quotes
/// ('…' literal, "…" with \" \\ \$ \` escapes), backslash escapes, # comments.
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
            '\\' => {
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
                        Some('\\') => match chars.peek().copied() {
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
        let base = cache_dir().join("shellship").join("edit");
        assert_eq!(server_copy("edit", "host:2222", "/etc/a b"), base.join("host:2222/etc/a b"));
        assert_eq!(server_copy("edit", "host", "/../../../.bashrc"), base.join("host/.bashrc"));
        assert_eq!(server_copy("edit", "..", "a/./../b"), base.join("_/a/b"));
        assert_eq!(server_copy("edit", "a/../b", "x"), base.join("a_.._b/x"));
    }

    #[test]
    fn shell_words() {
        assert_eq!(shell_split("kitty --directory {dir} -- {cmd}").unwrap(), ["kitty", "--directory", "{dir}", "--", "{cmd}"]);
        assert_eq!(shell_split(r#"code --wait "my file" 'a b' c\ d"#).unwrap(), ["code", "--wait", "my file", "a b", "c d"]);
        assert_eq!(shell_split(r#"x "a\"b\n""#).unwrap(), ["x", "a\"b\\n"]);
        assert_eq!(shell_split("a ''").unwrap(), ["a", ""]);
        assert_eq!(shell_split("a # comment").unwrap(), ["a"]);
        assert!(shell_split("  ").is_err());
        assert!(shell_split("'open").is_err());
    }

    #[test]
    fn programs() {
        assert!(find_program("sh").is_some());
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
