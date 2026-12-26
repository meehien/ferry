//! Every window of the version for Windows and macOS is as reference.txt says: each text and each control with its state,
//! place and size. A change that is wanted is accepted with ACCEPT=1, and the commit shows it. scripts/reference.sh does the
//! same for GTK and Qt.
#![cfg(all(feature = "shots", target_os = "linux"))]

use std::collections::HashSet;
use std::fmt::Write;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use shellship_desktop::screen::window;
use shellship_desktop::stage;

mod common;
use common::{Area, below, layers};

/// Times, the user and the folder of the test.
fn plain(text: &str) -> String {
    // The home folder has the name of whoever runs the test.
    let user = shellship_core::os::user_name();
    if text == user {
        return "user".into();
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let mut out = String::new();
    // The fingerprint of a key that the test has made.
    let text = text.replace(&format!("“{user}”"), "“user”").replace(&home, "~").replace('\n', "\\n");
    let text = text.split_once("SHA256:").map_or(text.clone(), |(a, b)| format!("{a}SHA:{}", b.split_once(' ').map_or("", |b| b.1)));
    for c in text.chars() {
        if c.is_ascii_digit() { if !out.ends_with('0') { out.push('0') } } else { out.push(c) }
    }
    out
}

/// What the main window has in all scenes is only written down with the first one.
fn write_down(out: &mut String, layer: &ElementHandle, main: &mut HashSet<String>, first: bool) {
    let mut lines = Vec::new();
    let mut add = |e: &ElementHandle, kind: String, text: &str| {
        let a = Area::of(e);
        if e.computed_opacity() > 0.01 && a.is_seen() {
            lines.push((a.y as i32, a.x as i32, format!("{:4.0} {:4.0} {:4.0} {:4.0} {kind} {}", a.x, a.y, a.w, a.h, plain(text))));
        }
    };
    for e in below(layer, "Label") {
        add(&e, "text".into(), &e.accessible_label().unwrap_or_default());
    }
    for e in layer.query_descendants().match_predicate(|e| e.accessible_role().is_some_and(|r| !matches!(r, AccessibleRole::Text | AccessibleRole::None))).find_all() {
        let state = [e.accessible_checked().filter(|c| *c).map(|_| " on"), e.accessible_enabled().filter(|e| !*e).map(|_| " disabled")].into_iter().flatten().collect::<String>();
        let value = e.accessible_value().map(|v| format!(" = {v}")).unwrap_or_default();
        add(&e, format!("{:?}{state}", e.accessible_role().unwrap()), &format!("{}{value}", e.accessible_label().unwrap_or_default()));
    }
    lines.sort();
    lines.dedup();
    for (_, _, l) in lines {
        if first || !main.contains(&l) {
            writeln!(out, "{l}").unwrap();
        }
        if first {
            main.insert(l);
        }
    }
}

/// The four numbers of the place, and the rest of a line.
fn parts(line: &str) -> (Vec<i32>, String) {
    let words: Vec<&str> = line.split_whitespace().collect();
    (words.iter().take(4).filter_map(|w| w.parse().ok()).collect(), words[words.len().min(4)..].join(" "))
}

/// Those of `some` that `others` do not have. A pixel more or less is a matter of rounding.
fn missing<'a>(some: &'a [String], others: &[String]) -> impl Iterator<Item = &'a String> {
    let mut left: Vec<_> = others.iter().map(|l| parts(l)).collect();
    some.iter().filter(move |l| {
        let (at, text) = parts(l);
        let near = left.iter().position(|o| o.1 == text && o.0.iter().zip(&at).all(|(a, b)| (a - b).abs() <= 1));
        near.map(|n| left.swap_remove(n)).is_none()
    })
}

#[test]
fn every_window_is_as_it_was() {
    // The folder and the user are in the texts, and with them their widths.
    for (name, value) in [("SHELLSHIP_STAGE", "reference"), ("TMPDIR", "/tmp"), ("USER", "dev")] {
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var(name, value) };
    }
    stage::hold_time();
    let s = stage::open(1280.0, 800.0, 1.0);
    let (mut now, mut main) = (String::new(), HashSet::new());
    stage::walk(&s, |s, name| {
        stage::rest();
        let _ = s.draw();
        writeln!(now, "\n== {name}").unwrap();
        let first = main.is_empty();
        layers(&window().ui).iter().for_each(|l| write_down(&mut now, l, &mut main, first));
    });
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference.txt");
    if std::env::var_os("ACCEPT").is_some() {
        return std::fs::write(std::env::var("ACCEPT").ok().filter(|f| f.contains('/')).unwrap_or(file.into()), &now).unwrap();
    }
    let before = std::fs::read_to_string(file).unwrap();
    let windows = |s: &str| s.split("\n== ").skip(1).filter_map(|w| w.split_once('\n')).map(|(n, t)| (n.to_string(), t.lines().map(String::from).collect::<Vec<_>>())).collect::<Vec<_>>();
    let (a, b) = (windows(&before), windows(&now));
    let mut found = Vec::new();
    for (name, old) in &a {
        match b.iter().find(|w| w.0 == *name) {
            None => found.push(format!("{name}: it is not there any more")),
            Some((_, new)) => {
                found.extend(missing(old, new).map(|l| format!("{name} - {l}")));
                found.extend(missing(new, old).map(|l| format!("{name} + {l}")));
            }
        }
    }
    found.extend(b.iter().filter(|w| !a.iter().any(|o| o.0 == w.0)).map(|w| format!("{}: it is new", w.0)));
    println!("{} windows, {} elements", a.len(), a.iter().map(|w| w.1.len()).sum::<usize>());
    assert!(found.is_empty(), "{} differences (ACCEPT=1 when they are wanted):\n{}", found.len(), found.iter().take(300).cloned().collect::<Vec<_>>().join("\n"));
}
