//! The interface has one definition, and the versions for GTK, Qt, Windows and macOS only draw it. The compiler refuses most
//! of what would break this (draw.rs); the rest is here, so that it does not depend on anybody who remembers it.

use std::path::{Path, PathBuf};

/// The parts that draw: the folder, and where its sources are.
const VERSIONS: [(&str, &[&str]); 3] = [("shellship-app", &["src"]), ("shellship-qt", &["src", "cpp"]), ("shellship-desktop", &["src", "ui"])];

/// Only for the tests and the pictures of every window: they set up what is shown, and are in no program.
const TESTS: [&str; 2] = ["shellship-desktop/src/stage.rs", "shellship-desktop/src/shots.rs"];

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().into()
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

/// Name and text of each source of a version.
fn sources(name: &str, folders: &[&str]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut left: Vec<PathBuf> = folders.iter().map(|f| crates().join(name).join(f)).collect();
    while let Some(at) = left.pop() {
        for e in std::fs::read_dir(&at).unwrap() {
            let p = e.unwrap().path();
            let short = p.strip_prefix(crates()).unwrap().display().to_string().replace('\\', "/");
            if p.is_dir() {
                left.push(p);
            } else if p.extension().is_some_and(|x| ["rs", "cpp", "h", "slint"].iter().any(|e| x == *e)) && !TESTS.contains(&short.as_str()) {
                out.push((short, read(&p).split("#[cfg(test)]\nmod tests").next().unwrap().to_string()));
            }
        }
    }
    assert!(!out.is_empty(), "{name}");
    out.sort();
    out
}

fn report(rule: &str, faults: &[String]) {
    assert!(faults.is_empty(), "{rule}:\n  {}", faults.join("\n  "));
}

/// The crates that a program is made of, without those that only a feature or a test brings.
fn dependencies(name: &str) -> Vec<String> {
    let toml = read(crates().join(name).join("Cargo.toml"));
    let mut section = String::new();
    let mut out = Vec::new();
    for l in toml.lines().map(str::trim) {
        if let Some(s) = l.strip_prefix('[') {
            section = s.trim_end_matches(']').into();
        } else if section.ends_with("dependencies") && !section.ends_with("dev-dependencies") && !section.ends_with("build-dependencies") && !l.starts_with('#') && !l.contains("optional = true") {
            out.extend(l.split(['=', '.', ' ']).next().filter(|n| !n.is_empty()).map(String::from));
        }
    }
    out
}

#[test]
fn a_version_only_knows_the_shared_part() {
    let mut faults = Vec::new();
    for (name, folders) in VERSIONS {
        let all = dependencies(name);
        assert!(all.iter().any(|d| d == "shellship-ui"), "{name} has no shellship-ui");
        faults.extend(all.iter().filter(|d| ["shellship-core", "shellship-model"].contains(&d.as_str())).map(|d| format!("{name} depends on {d}")));
        for (file, text) in sources(name, folders) {
            for (n, l) in text.lines().enumerate().filter(|(_, l)| l.contains("shellship_core") || l.contains("shellship_model")) {
                faults.push(format!("{file}:{}: {}", n + 1, l.trim()));
            }
        }
    }
    report("A version goes around shellship-ui", &faults);
    let toolkits: Vec<_> = dependencies("shellship-ui").into_iter().filter(|d| ["gtk", "adw", "slint", "glib", "gio", "qt", "i-slint-core"].contains(&d.as_str())).collect();
    report("shellship-ui knows a toolkit", &toolkits);
}

/// Nobody outside can make a value that is drawn, or an entry of a menu.
#[test]
fn values_come_from_the_shared_part() {
    let mut faults = Vec::new();
    for file in ["draw.rs", "menu.rs"] {
        let text = read(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file));
        let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (n, l) in lines.iter().enumerate() {
            let above = lines[n.saturating_sub(6)..n].iter().rev().take_while(|l| l.trim_start().starts_with("#[") || l.trim_start().starts_with("///"));
            if l.trim_start().starts_with("pub struct") && !above.into_iter().any(|l| l.contains("non_exhaustive")) {
                faults.push(format!("{file}:{}: {} can be made anywhere", n + 1, l.trim()));
            }
            if l.contains("pub fn ") && (l.contains("-> Item") || l.contains("-> Self") || l.contains("-> Row ") || l.contains("-> Btn")) {
                faults.push(format!("{file}:{}: {} makes one for anybody", n + 1, l.trim()));
            }
            if l.contains("derive(") && l.contains("Default") {
                faults.push(format!("{file}:{}: a public Default makes one", n + 1));
            }
        }
        faults.extend(text.contains("impl Default for").then(|| format!("{file}: a public Default makes one")));
    }
    report("A version could make its own", &faults);
}

/// The kinds of draw.rs and menu.rs.
fn kinds() -> Vec<String> {
    let all = ["draw.rs", "menu.rs"].map(|f| read(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(f))).concat();
    all.lines().filter_map(|l| l.trim().strip_prefix("pub enum ")).map(|l| l.split([' ', '{']).next().unwrap().to_string()).collect()
}

/// A `match` or `switch` over a kind that has an answer for "all others" would hide a new kind.
#[test]
fn every_kind_is_drawn() {
    let kinds = kinds();
    assert!(kinds.iter().any(|k| k == "RowKind"));
    let mut faults = Vec::new();
    for (name, folders) in VERSIONS {
        for (file, text) in sources(name, folders) {
            let word = if file.ends_with(".cpp") || file.ends_with(".h") { "switch (" } else { "match " };
            for (at, _) in text.match_indices(word) {
                let Some(open) = text[at..].find('{').map(|n| at + n) else { continue };
                // Only what is directly in it.
                let (mut depth, mut own) = (0, String::new());
                for c in text[open..].chars() {
                    match c {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        c if depth == 1 => own.push(c),
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                }
                let of = kinds.iter().find(|k| own.contains(&format!("{k}::")));
                if let Some(k) = of.filter(|_| own.contains("_ =>") || own.contains("default:")) {
                    faults.push(format!("{file}:{}: {k}", text[..at].lines().count() + 1));
                }
            }
        }
    }
    report("Not every kind has its own answer", &faults);
}

/// The texts in quotes of a source, without comments, with their lines.
fn texts(source: &str) -> Vec<(usize, String)> {
    let c: Vec<char> = source.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let (mut out, mut line, mut i) = (Vec::new(), 1, 0);
    while i < c.len() {
        match c[i] {
            '/' if at(i + 1) == '/' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '\'' if at(i + 2) == '\'' => i += 2,
            '\'' if at(i + 1) == '\\' && at(i + 3) == '\'' => i += 3,
            '"' => {
                let (begin, mut text) = (line, String::new());
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' {
                        text.push(c[i]);
                        i += 1;
                    }
                    line += usize::from(at(i) == '\n');
                    text.push(at(i));
                    i += 1;
                }
                out.push((begin, text));
            }
            '\n' => line += 1,
            _ => {}
        }
        i += 1;
    }
    out
}

/// What a person would read: two words, or one that ends as the text of a button does.
fn is_for_people(t: &str) -> bool {
    let words: Vec<&str> = t.split(' ').filter(|w| w.len() > 1 && w.chars().all(|c| c.is_alphabetic() || "’'.,:?!…".contains(c)) && w.chars().next().is_some_and(char::is_alphabetic)).collect();
    t.ends_with('…') || words.len() >= 2 && !t.contains(['{', ';', '(', '<', '/', '=', '#', '@', '%', '_']) && t.chars().next().is_some_and(|c| c.is_uppercase())
}

/// Texts that no user sees, or that the system asks of its own version.
const NOT_WORDS: &[(&str, &str, &str)] = &[
    ("shellship-desktop/src/system/windows.rs", "Credential Manager", "the name of a part of Windows"),
    ("shellship-desktop/src/system/windows.rs", "Preferred DropEffect", "a form of the clipboard of Windows"),
    // This file is only in the tests, which run on Linux.
    ("shellship-desktop/src/system/other.rs", "Noto Sans Mono", "a font"),
    ("shellship-desktop/src/system/other.rs", "There is no trash here.", "only in tests"),
    ("shellship-desktop/src/system/other.rs", "There is no keyring here.", "only in tests"),
    ("shellship-desktop/src/system/other.rs", "File System", "only in tests"),
];

#[test]
fn a_version_has_no_words() {
    let mut faults = Vec::new();
    for (name, folders) in VERSIONS {
        for (file, text) in sources(name, folders) {
            for (n, t) in texts(&text) {
                let known = NOT_WORDS.iter().any(|(f, w, _)| *f == file && *w == t);
                // What a programmer reads when something is broken.
                let l = text.lines().nth(n - 1).unwrap_or("").trim();
                if is_for_people(&t) && !known && !["expect(", "panic!(", "qFatal(", "qWarning(", "eprintln!(", "assert", "log::", "#include"].iter().any(|w| l.contains(w)) {
                    faults.push(format!("{file}:{n}: “{t}”"));
                }
            }
        }
    }
    report("Words that stand in a version instead of shellship-ui", &faults);
}
