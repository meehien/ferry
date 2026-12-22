//! Command lines that the user writes, with placeholders: for the editor, the
//! terminal and the custom commands (commands.rs).
//!
//! The values can come from a server, and a file name can hold anything. In a
//! command line that ShellShip starts itself each placeholder stays inside one
//! argument. In text that a shell reads (a custom command, or `sh -c "…"`) the
//! value is quoted for that place, and a place where no quoting is safe is
//! refused.

use std::sync::LazyLock;

/// What the placeholders stand for. What does not apply is empty.
#[derive(Clone, Debug, Default)]
pub struct Values {
    /// {files}, and {file} if there is one.
    pub files: Vec<String>,
    /// {dir}: the folder.
    pub dir: String,
    /// {server}: the name that ssh knows it by.
    pub server: String,
    pub user: String,
    pub port: String,
    /// {path}: the file or folder on the server.
    pub path: String,
    /// {cmd}: the command for a terminal to run, and {cmdline} the same as one argument.
    pub cmd: Vec<String>,
}

const NAMES: [&str; 9] = ["{files}", "{file}", "{dir}", "{server}", "{user}", "{port}", "{path}", "{cmdline}", "{cmd}"];

/// It has this placeholder.
pub fn has(line: &str, name: &str) -> bool {
    line.contains(name)
}

/// It needs the user or port of a server, which can take a moment to find out.
pub fn needs_login(line: &str) -> bool {
    has(line, "{user}") || has(line, "{port}")
}

enum Part<'a> {
    Text(&'a str),
    Name(&'static str),
}

fn parts(text: &str) -> Vec<Part<'_>> {
    let (mut out, mut rest, mut from) = (Vec::new(), text, 0);
    while let Some(at) = rest[from..].find('{').map(|i| i + from) {
        match NAMES.iter().find(|n| rest[at..].starts_with(**n)) {
            Some(n) => {
                if at > 0 {
                    out.push(Part::Text(&rest[..at]));
                }
                out.push(Part::Name(n));
                (rest, from) = (&rest[at + n.len()..], 0);
            }
            None => from = at + 1,
        }
    }
    if !rest.is_empty() {
        out.push(Part::Text(rest));
    }
    out
}

/// Safe in a shell as it is.
fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-:@%+,=".contains(&b))
}

fn quote(s: &str) -> String {
    if plain(s) { s.into() } else { shellship_core::ssh::shell_quote(s) }
}

fn all_quoted(v: &[String]) -> String {
    v.iter().map(|s| quote(s)).collect::<Vec<_>>().join(" ")
}

impl Values {
    fn list(&self, name: &str) -> Vec<String> {
        let one = |s: &str| vec![s.to_string()];
        match name {
            "{files}" => self.files.clone(),
            "{file}" => one(self.files.first().map_or("", String::as_str)),
            "{dir}" => one(&self.dir),
            "{server}" => one(&self.server),
            "{user}" => one(&self.user),
            "{port}" => one(&self.port),
            "{path}" => one(&self.path),
            "{cmdline}" => one(&all_quoted(&self.cmd)),
            _ => self.cmd.clone(),
        }
    }
}

fn program_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn is_shell(word: &str) -> bool {
    ["sh", "bash", "dash", "zsh", "ksh", "mksh", "ash", "fish", "csh", "tcsh"].contains(&program_name(word))
}

/// `-c`, `-lc`: what follows is a script.
fn is_script_option(word: &str) -> bool {
    word.len() > 1 && word.starts_with('-') && !word.starts_with("--") && word.ends_with('c') && word[1..].bytes().all(|b| b.is_ascii_alphabetic())
}

/// The program and its arguments for a command line. A word that is only
/// {files} or {cmd} becomes one argument for each.
pub fn arguments(line: &str, v: &Values) -> Result<Vec<String>, String> {
    let words = crate::util::shell_split(line)?;
    // A file from a server must not be what starts.
    if words.first().is_some_and(|w| parts(w).iter().any(|p| matches!(p, Part::Name(_)))) {
        return Err("The first word has to be a program.".into());
    }
    let (mut out, mut shell, mut ssh) = (Vec::new(), false, false);
    for (i, word) in words.iter().enumerate() {
        let parts = parts(word);
        let script = (shell && i > 0 && is_script_option(&words[i - 1]))
            || parts.iter().any(|p| matches!(p, Part::Text(t) if t.contains(|c: char| c.is_whitespace() || ";|&<>()$`\"'".contains(c))));
        match parts.as_slice() {
            [Part::Name("{cmd}")] => out.extend(v.cmd.iter().cloned()),
            [Part::Name("{files}")] if ssh => out.extend(v.files.iter().map(|f| quote(f))),
            [Part::Name("{files}")] if !script => out.extend(v.files.iter().cloned()),
            _ if script && parts.len() > usize::from(!shell) => out.push(self::script(word, v)?),
            _ => {
                let mut s = String::new();
                for p in &parts {
                    match p {
                        Part::Text(t) => s.push_str(t),
                        // ssh hands its arguments to a shell on the server.
                        Part::Name(n) if ssh && *n != "{cmdline}" => s.push_str(&all_quoted(&v.list(n))),
                        Part::Name(n) => s.push_str(&v.list(n).join(" ")),
                    }
                }
                out.push(s);
            }
        }
        shell |= is_shell(word);
        ssh |= program_name(word) == "ssh";
    }
    Ok(out)
}

/// Words that hand their arguments to another shell.
fn runs_another_shell(line: &str) -> bool {
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || ";|&()\"'`".contains(c)).filter(|w| !w.is_empty()).collect();
    words.iter().enumerate().any(|(i, w)| {
        let with_option = is_shell(w) || ["flock", "script", "runuser", "sg"].contains(&program_name(w));
        ["ssh", "eval", "su", "watch", "parallel", "tmux", "xterm", "uxterm", "hyperfine"].contains(&program_name(w)) || (with_option && words[i + 1..].iter().any(|w| is_script_option(w)))
    })
}

/// The text for `sh`, with each value quoted for where it stands.
pub fn script(line: &str, v: &Values) -> Result<String, String> {
    // What the shell is in at this place, from the outside in.
    #[derive(Clone, Copy, PartialEq)]
    enum In {
        Single,
        Double,
        /// $(…) in double quotes.
        Command,
        /// ${…} in double quotes.
        Variable,
    }
    let nested = runs_another_shell(line);
    let has_case = line.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == "case");
    let mut out = String::new();
    let mut at: Vec<In> = Vec::new();
    let (mut escaped, mut backquote, mut comment, mut unsure) = (false, false, false, None);
    let mut before = ' ';
    for part in parts(line) {
        match part {
            Part::Text(t) => {
                for c in t.chars() {
                    let top = at.last().copied();
                    if comment {
                        comment = c != '\n';
                    } else if escaped {
                        escaped = false;
                    } else {
                        match (top, c) {
                            (Some(In::Single), '\'') | (Some(In::Double), '"') | (Some(In::Command), ')') | (Some(In::Variable), '}') => {
                                at.pop();
                            }
                            (Some(In::Single), _) => {}
                            (_, '\\') => escaped = true,
                            (_, '`') => backquote = !backquote,
                            (Some(In::Variable), '\'' | '"') => unsure = Some("after quotes in ${…}"),
                            (Some(In::Double), '(' | '{') if before == '$' => {
                                at.push(if c == '(' { In::Command } else { In::Variable });
                                // The ) of "case" does not end the $(…).
                                if has_case {
                                    unsure = Some("in a command with “case” in \"$(…)\"");
                                }
                            }
                            (Some(In::Double), _) => {}
                            (_, '\'') if before == '$' => return Err("$'…' can't be used here. Use '…' or \"…\".".into()),
                            (_, '\'') => at.push(In::Single),
                            (_, '"') => at.push(In::Double),
                            (Some(In::Command), '(') => at.push(In::Command),
                            (_, '#') if before.is_whitespace() || ";|&()".contains(before) => comment = true,
                            (_, '<' | '(') if before == c => unsure = Some("after << or (("),
                            _ => {}
                        }
                    }
                    before = c;
                    out.push(c);
                }
            }
            Part::Name(n) => {
                before = 'x';
                let list = v.list(n);
                if n != "{cmdline}" && list.iter().all(|s| plain(s)) {
                    out.push_str(&list.join(" "));
                    continue;
                }
                // {cmdline} is quoted already.
                let quoted = if n == "{cmdline}" { list[0].clone() } else { all_quoted(&list) };
                let place = if comment {
                    Some("in a comment")
                } else if escaped {
                    Some("after a \\")
                } else if backquote {
                    Some("between ` and `")
                } else if at.len() > 1 || matches!(at.last(), Some(In::Command | In::Variable)) {
                    Some("in $(…) or ${…} between double quotes")
                } else if nested {
                    Some("in a command that starts another shell")
                } else {
                    unsure
                };
                if let Some(place) = place {
                    return Err(format!("{n} can't be used {place}: “{}” has characters that the shell would read as commands.", list.join(" ")));
                }
                match at.last() {
                    Some(In::Single) => out.push_str(&format!("'{quoted}'")),
                    Some(In::Double) => out.push_str(&format!("\"{quoted}\"")),
                    _ => out.push_str(&quoted),
                }
            }
        }
    }
    if !at.is_empty() {
        return Err("A quote is not closed.".into());
    }
    Ok(out)
}

/// The values that the settings window shows an example with.
pub fn example(on_server: bool) -> Values {
    static HOME: LazyLock<String> = LazyLock::new(|| crate::places::home().display().to_string());
    let files = ["My notes.txt", "todo.txt"];
    let mut v = Values { files: files.iter().map(|f| format!("{}/{f}", *HOME)).collect(), dir: HOME.clone(), ..Values::default() };
    if on_server {
        v.files = files.iter().map(|f| format!("/var/www/{f}")).collect();
        v.dir = "/var/www".into();
    }
    (v.server, v.user, v.port, v.path) = ("web".into(), "you".into(), "22".into(), "/var/www/My notes.txt".into());
    v
}

/// Arguments as one line, to show them.
pub fn shown(argv: &[String]) -> String {
    all_quoted(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(name: &str) -> Values {
        let file = format!("/d/{name}");
        Values { files: vec![file.clone(), "/d/two".into()], dir: "/d".into(), server: "box".into(), user: "me".into(), port: "22".into(), path: file, cmd: vec!["ls".into(), "a b".into()] }
    }

    #[test]
    fn one_argument_each() {
        let args = |line: &str| arguments(line, &values("a; b")).unwrap();
        assert_eq!(args("kate -n {files}"), ["kate", "-n", "/d/a; b", "/d/two"]);
        assert_eq!(args("code --goto={file} -p {port}"), ["code", "--goto=/d/a; b", "-p", "22"]);
        assert_eq!(args("konsole --workdir {dir} -e {cmd}"), ["konsole", "--workdir", "/d", "-e", "ls", "a b"]);
        assert_eq!(args("x --cwd={dir} -x {cmdline}"), ["x", "--cwd=/d", "-x", "ls 'a b'"]);
        assert_eq!(args("x {nothing} {} {"), ["x", "{nothing}", "{}", "{"]);
        // What a shell reads is quoted for it.
        assert_eq!(args("xterm -e \"vi {file}\""), ["xterm", "-e", "vi '/d/a; b'"]);
        assert_eq!(args("sh -c {cmdline}"), ["sh", "-c", "ls 'a b'"]);
        assert_eq!(args("sh -c {file}"), ["sh", "-c", "'/d/a; b'"]);
        assert_eq!(args("konsole -e ssh -p {port} {user}@{server} tail -f {path}"), ["konsole", "-e", "ssh", "-p", "22", "me@box", "tail", "-f", "'/d/a; b'"]);
        assert_eq!(args("ssh {server} 'cat {path}'"), ["ssh", "box", "cat '/d/a; b'"]);
        assert!(arguments("sh -c 'ssh box cat {path}'", &values("a; b")).is_err());
        assert!(arguments("kate 'open", &values("a")).is_err());
        assert!(arguments("{file}", &values("a")).is_err() && arguments("{dir}/run {file}", &values("a")).is_err());
    }

    /// Each script gets the name as it is, whatever is in it, and no part of
    /// the name runs. The shell itself is the judge.
    #[test]
    fn names_in_scripts() {
        let dir = shellship_core::private::new_temp_dir("shellship-cmdline").unwrap();
        let proof = dir.join("ran");
        let bad = format!("touch {}", proof.display());
        let names = [
            "plain".to_string(), "a b".into(), "-n".into(), "it's".into(), "\"".into(), "\\".into(), "a\\'b".into(), "*".into(), "~".into(), "#x".into(), "é ü".into(), " ".into(),
            format!("a;{bad}"), format!("$({bad})"), format!("`{bad}`"), format!("';{bad};'"), format!("\";{bad};\""), format!("a\n{bad}\n"), format!("a&{bad}&"), format!("\\';{bad};'"),
            format!("a\\\";{bad};\""), format!("$'\\'';{bad}"), format!("a[$({bad})]"),
        ];
        let lines = [
            ("printf %s {path}", true), ("printf %s \"{path}\"", true), ("printf %s '{path}'", true), ("printf %s \"\"{path}''", true),
            ("true; x={path}; printf %s \"$x\"", true), ("printf %s $(printf %s {path} | od -An -tx1 | wc -c) >/dev/null; printf %s {path}", true),
            ("printf %s \"a\\\"{path}\" | sed 's/^a.//'", false), ("printf %s `printf %s {path}`", false), ("printf %s \"$(printf %s {path})\"", false),
            ("printf %s \"$(printf %s \"{path}\")\"", false), ("printf %s {path} # {path}", false), ("printf %s \\{path}", false), ("cat <<x {path}\nx", false),
            ("printf %s $(({path}))", false), ("eval printf %s {path}", false), ("sh -c \"printf %s {path}\"", false), ("sh -xc 'printf %s {path}'", false), ("flock lock -c \"printf %s {path}\"", false),
            ("printf %s \"${x:-{path}}\"", false), ("y=\"$(date \"+%F\")\"; printf %s {path}", true), ("printf %s \"$(case a in a) printf %s \"{path}\";; esac)\"", false),
            ("printf %s \"${x:-\"a\"}\" {path}", false), ("# it's {path}\nprintf %s {path}", false),
        ];
        let (mut same, mut refused) = (0, 0);
        for name in &names {
            let v = Values { path: name.clone(), ..Values::default() };
            for (line, exact) in lines {
                match script(line, &v) {
                    Ok(text) => {
                        let out = std::process::Command::new("sh").arg("-c").arg(&text).current_dir(&dir).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().unwrap();
                        assert!(!proof.exists(), "{line:?} ran a part of {name:?}: {text}");
                        if exact {
                            assert_eq!(String::from_utf8_lossy(&out.stdout), *name, "{line:?} became {text}");
                            same += 1;
                        }
                    }
                    Err(e) => {
                        assert!(!exact, "{line:?} with {name:?}: {e}");
                        refused += 1;
                    }
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(same, names.len() * 7);
        assert!(refused > names.len() * 8, "{refused}");
    }

    /// Programs that give their argument to a shell of their own.
    #[test]
    fn programs_with_a_shell() {
        for line in ["tmux new \"vi {file}\"", "xterm -e 'vi {file}'", "/usr/bin/watch ls {file}", "script -qc \"vi {file}\" log", "runuser -u me -c 'cat {file}'"] {
            assert!(script(line, &values("a; b")).is_err(), "{line}");
            assert!(script(line, &values("a")).is_ok(), "{line}");
        }
        for line in ["flock lock cat {file}", "nohup cat {file} &", "xargs -a {file} ls"] {
            assert!(script(line, &values("a; b")).is_ok(), "{line}");
        }
    }

    #[test]
    fn several_files_in_a_script() {
        assert_eq!(script("tar -cf x.tar {files}", &values("a b")).unwrap(), "tar -cf x.tar '/d/a b' /d/two");
        assert_eq!(script("cd {dir} && ls -p{port}", &values("a")).unwrap(), "cd /d && ls -p22");
        assert!(script("echo 'x", &values("a")).is_err());
    }
}
