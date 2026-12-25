//! The rules of docs/layout.md, checked on everything the window can show and at several sizes: no text is cut unless
//! its place has a fixed width, no two texts lie over each other, nothing leaves its place and no button is too small.
//! Every text is a `Label`, which says whether it fits while `Dbg.on` is set.
#![cfg(feature = "shots")]

use shellship_desktop::app::app;
use shellship_desktop::stage;
use shellship_desktop::ui::Dbg;
use slint::ComponentHandle;

mod common;
use common::{Area, below, faults, layers, uneven};

const SIZES: [(f32, f32); 4] = [(720.0, 440.0), (900.0, 600.0), (1280.0, 800.0), (1920.0, 1100.0)];

/// All scenes at one size.
#[test]
#[ignore = "started by everything_has_its_place"]
fn at_one_size() {
    let Some((w, h)) = std::env::var("PART").ok().and_then(|p| p.parse::<usize>().ok()).map(|n| SIZES[n]) else { return };
    let stage = stage::open(1280.0, 800.0, 1.0);
    app().ui.global::<Dbg>().set_on(true);
    let mut texts = 0;
    stage::walk(&stage, |stage, name| {
        stage.size(w, h, 1.0);
        let _ = stage.draw();
        let all = layers(&app().ui);
        assert!(!all.is_empty(), "{name}: nothing to look at");
        for l in all {
            texts += below(&l, "Label").len();
            for f in faults(&l, Area { x: 0.0, y: 0.0, w, h }).into_iter().chain(uneven(&l)) {
                println!("\nFAULT {name} {w}x{h} {}: {f}", l.type_name().unwrap_or_default());
            }
        }
        stage.size(1280.0, 800.0, 1.0);
    });
    println!("\nTEXTS {texts}");
}

#[test]
fn everything_has_its_place() {
    let parts: Vec<String> = (0..SIZES.len()).map(|n| n.to_string()).collect();
    let (mut found, mut texts) = (Vec::new(), 0);
    for (part, out) in common::run_parts("at_one_size", &parts, &[]) {
        let text = String::from_utf8_lossy(&out.stdout);
        found.extend(text.lines().filter_map(|l| l.strip_prefix("FAULT ")).map(String::from));
        match text.lines().find_map(|l| l.strip_prefix("TEXTS ")) {
            Some(n) => texts += n.parse::<usize>().unwrap(),
            None => found.push(format!("{:?} ended with {}: {}", SIZES[part.parse::<usize>().unwrap()], out.status, String::from_utf8_lossy(&out.stderr))),
        }
    }
    println!("{texts} texts at {} sizes", SIZES.len());
    if let Some(f) = std::env::var_os("LAYOUT_FAULTS") {
        std::fs::write(f, found.join("\n")).unwrap();
    }
    assert!(found.is_empty(), "{} faults:\n{}", found.len(), found.iter().take(400).cloned().collect::<Vec<_>>().join("\n"));
    assert!(texts > 5_000, "only {texts} texts: they are not found");
}
