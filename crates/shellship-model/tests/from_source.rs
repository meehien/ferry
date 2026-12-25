//! What can be said about all front ends from their source alone, without starting one (docs/testing.md).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().into()
}

fn files(folder: &str, ends: &[&str]) -> Vec<(String, String)> {
    fn walk(at: &Path, ends: &[&str], out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(at).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, ends, out);
            } else if p.extension().is_some_and(|x| ends.iter().any(|e| x == *e)) {
                out.push((p.strip_prefix(crates()).unwrap().display().to_string().replace('\\', "/"), std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(&crates().join(folder), ends, &mut out);
    assert!(!out.is_empty(), "{folder}");
    out.sort();
    out
}

fn report(rule: &str, faults: &[String]) {
    assert!(faults.is_empty(), "{rule}:\n  {}", faults.join("\n  "));
}

struct Parts {
    /// Line and content of each text in quotes.
    texts: Vec<(usize, String)>,
    /// The rest, without comments.
    code: String,
}

/// Texts, comments and code of Rust, C++ and Slint, up to the unit tests.
fn parts(source: &str) -> Parts {
    let source = source.split("#[cfg(test)]\nmod tests").next().unwrap();
    let c: Vec<char> = source.chars().collect();
    let (mut texts, mut code, mut line, mut i) = (Vec::new(), String::new(), 1, 0);
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    while i < c.len() {
        match c[i] {
            '/' if at(i + 1) == '/' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if at(i + 1) == '*' => {
                i += 2;
                while i < c.len() && !(c[i] == '*' && at(i + 1) == '/') {
                    line += usize::from(c[i] == '\n');
                    i += 1;
                }
                i += 2;
            }
            // 'a', '"' and '\n'; a lifetime has no second one.
            '\'' if at(i + 1) == '\\' || at(i + 2) == '\'' => {
                i += if at(i + 1) == '\\' { 3 } else { 2 };
                while i < c.len() && c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            }
            // r"…" and r#"…"#
            'r' if (at(i + 1) == '"' || at(i + 1) == '#') && (i == 0 || !c[i - 1].is_alphanumeric() && c[i - 1] != '_') && {
                let n = c[i + 1..].iter().take_while(|x| **x == '#').count();
                at(i + 1 + n) == '"'
            } =>
            {
                let n = c[i + 1..].iter().take_while(|x| **x == '#').count();
                let (from, begin) = (line, i + 2 + n);
                i = begin;
                while i < c.len() && !(c[i] == '"' && c[i + 1..].iter().take(n).filter(|x| **x == '#').count() == n) {
                    line += usize::from(c[i] == '\n');
                    i += 1;
                }
                texts.push((from, c[begin..i.min(c.len())].iter().collect()));
                i += 1 + n;
            }
            '"' => {
                let (from, begin) = (line, i + 1);
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' {
                        i += 1;
                    }
                    line += usize::from(at(i) == '\n');
                    i += 1;
                }
                texts.push((from, c[begin..i.min(c.len())].iter().collect()));
                code.push_str("\"\"");
                i += 1;
            }
            x => {
                line += usize::from(x == '\n');
                code.push(x);
                i += 1;
            }
        }
    }
    Parts { texts, code }
}

#[test]
fn texts_and_code_are_told_apart() {
    let p = parts("let a = \"one \\\" two\"; // \"three\"\n/* \"four\" */ let b: &'a str = r#\"five \"six\"\"#; let c = '\"'; f(\"seven\")");
    assert_eq!(p.texts, [(1, "one \\\" two".into()), (2, "five \"six\"".into()), (2, "seven".into())]);
    assert!(p.code.contains("&'a str") && !p.code.contains("three"));
}

/// How many arguments a function has, from the text between its brackets.
fn arguments(list: &str) -> usize {
    let list = list.trim().trim_end_matches(',');
    if list.is_empty() || list == "void" {
        return 0;
    }
    let mut depth = 0;
    1 + list
        .chars()
        .filter(|c| {
            depth += match c {
                '(' | '<' | '[' => 1,
                ')' | '>' | ']' => -1,
                _ => 0,
            };
            *c == ',' && depth == 0
        })
        .count()
}

/// Name and number of arguments of every `shellship_…(…)` that begins with `before`.
fn functions(code: &str, before: &str) -> BTreeMap<String, usize> {
    let code = code.replace("->", "  ");
    let mut out = BTreeMap::new();
    for (i, _) in code.match_indices(before) {
        let rest = &code[i + before.len() - "shellship_".len()..];
        let Some(open) = rest.find('(').filter(|o| rest[..*o].chars().all(|c| c.is_alphanumeric() || c == '_')) else { continue };
        let mut depth = 0;
        let end = rest[open..].find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        out.insert(rest[..open].into(), arguments(&rest[open + 1..open + end.unwrap()]));
    }
    out
}

/// The Qt front end is C++ and Rust, and no compiler sees both sides of what they call.
#[test]
fn both_sides_of_the_bridge_are_the_same() {
    let rust: String = files("shellship-qt/src", &["rs"]).iter().map(|(_, t)| parts(t).code).collect();
    let header = parts(&std::fs::read_to_string(crates().join("shellship-qt/cpp/bridge.h")).unwrap()).code;
    let (rust, cpp) = (functions(&rust, "extern \"\" fn shellship_"), functions(&header, "shellship_"));
    assert!(rust.len() > 250, "only {} functions", rust.len());
    let used: String = files("shellship-qt/cpp", &["cpp", "h"]).iter().filter(|(n, _)| !n.ends_with("bridge.h")).map(|(_, t)| parts(t).code).collect();
    let mut faults = Vec::new();
    for name in rust.keys().chain(cpp.keys()).collect::<BTreeSet<_>>() {
        match (rust.get(name), cpp.get(name)) {
            (Some(_), None) => faults.push(format!("{name} is not in bridge.h")),
            (None, Some(_)) => faults.push(format!("{name} is not in the Rust code")),
            (Some(a), Some(b)) if a != b => faults.push(format!("{name} has {a} arguments in Rust and {b} in bridge.h")),
            _ if !used.contains(name.as_str()) => faults.push(format!("{name} is never called")),
            _ => {}
        }
    }
    report("The bridge between C++ and Rust", &faults);
}

/// The names of our own styles in the GTK front end: each one is written down and used.
#[test]
fn styles_of_gtk_are_there_and_used() {
    let mut used = BTreeSet::new();
    for (_, source) in files("shellship-app/src", &["rs"]) {
        // css_class("…"), css_classes(["…", "…"]), add_css_class("…")
        for (i, _) in source.match_indices("css_class") {
            let list = source[i..].split(')').next().unwrap();
            used.extend(list.split('"').skip(1).step_by(2).flat_map(|t| t.split(' ')).filter(|t| t.starts_with("shellship-")).map(String::from));
        }
    }
    let mut there = BTreeSet::new();
    for (_, css) in files("shellship-app/src", &["css"]) {
        for (i, _) in css.match_indices(".shellship-") {
            there.insert(css[i + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>());
        }
    }
    assert!(there.len() > 10, "{there:?}");
    // The code writes some of them itself.
    let code: String = files("shellship-app/src", &["rs"]).into_iter().map(|(_, t)| t).collect();
    let faults: Vec<String> = there.iter().filter(|c| !code.contains(c.as_str())).map(|c| format!(".{c} is never used")).collect();
    // One that the code itself looks for is a mark.
    let missing = used.iter().filter(|c| !there.contains(*c) && !code.contains(&format!(".{c}")) && !code.contains(&format!("has_css_class(\"{c}\")"))).map(|c| format!("“{c}” has no style")).collect::<Vec<_>>();
    report("Styles", &[faults, missing].concat());
}

/// What the user reads: one spelling, real dots and quotes, and no word from the inside.
#[test]
fn texts_for_the_user() {
    const WRONG: &[(&str, &str)] = &[("colour", "color"), ("grey", "gray"), ("centre", "center"), ("favourite", "favorite"), ("behaviour", "behavior"), ("licence", "license"), ("...", "…"), (" ,", ","), ("  ", "one space")];
    let mut faults = Vec::new();
    let mut count = 0;
    for folder in ["shellship-model/src", "shellship-app/src", "shellship-qt/src", "shellship-qt/cpp", "shellship-desktop/src", "shellship-desktop/ui"] {
        for (file, source) in files(folder, &["rs", "cpp", "h", "slint"]) {
            for (line, t) in parts(&source).texts {
                // A sentence or a title, and no name, pattern, command or style.
                let first = t.chars().next().is_some_and(|c| c.is_uppercase());
                if !first || !t.contains(' ') || t.contains("::") || t.contains("--") || t.contains(['$', '\\', '\t', '\n', ';', '=']) {
                    continue;
                }
                count += 1;
                let low = t.to_lowercase();
                faults.extend(WRONG.iter().filter(|(w, _)| low.contains(w)).map(|(w, r)| format!("{file}:{line}: “{w}” instead of “{r}” in “{t}”")));
            }
        }
    }
    assert!(count > 700, "only {count} texts");
    report("Texts", &faults);
}
