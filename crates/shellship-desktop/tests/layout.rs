//! The rules of docs/layout.md, checked on everything the window can show and at several sizes: no text is cut unless
//! its place has a fixed width, no two texts lie over each other, nothing leaves its place and no button is too small.
//! Every text is a `Label`, which says whether it fits while `Dbg.on` is set.
#![cfg(feature = "shots")]

use shellship_desktop::screen::window;
use shellship_ui::inside::app::app;
use shellship_desktop::stage;
use shellship_desktop::ui::Dbg;
use i_slint_backend_testing::ElementRoot;
use slint::ComponentHandle;

mod common;
use common::{Area, below, faults, layers, uneven};

/// Width, height and the scale of the screen, as they are on Windows and macOS.
const SIZES: [(f32, f32, f32); 8] = [
    (720.0, 440.0, 1.0), (900.0, 600.0, 1.0), (1280.0, 800.0, 1.0), (1920.0, 1100.0, 1.0),
    (720.0, 440.0, 1.25), (1280.0, 800.0, 1.5), (900.0, 600.0, 1.75), (1280.0, 800.0, 2.0),
];

/// All scenes at one size.
#[test]
#[ignore = "started by everything_has_its_place"]
fn at_one_size() {
    let Some((w, h, scale)) = std::env::var("PART").ok().and_then(|p| p.parse::<usize>().ok()).map(|n| SIZES[n]) else { return };
    let stage = stage::open(1280.0, 800.0, 1.0);
    window().ui.global::<Dbg>().set_on(true);
    let mut texts = 0;
    stage::walk(&stage, |stage, name| {
        stage.size(w, h, scale);
        let _ = stage.draw();
        let all = layers(&window().ui);
        assert!(!all.is_empty(), "{name}: nothing to look at");
        for l in all {
            texts += below(&l, "Label").len();
            for f in faults(&l, Area { x: 0.0, y: 0.0, w, h }).into_iter().chain(uneven(&l)) {
                println!("\nFAULT {name} {w}x{h} at {scale} {}: {f}", l.type_name().unwrap_or_default());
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

/// A window that goes to a screen with another scale is the same there as one that was opened on it, also when it comes back.
#[test]
#[ignore = "started by from_screen_to_screen"]
fn on_one_screen() {
    let Ok(part) = std::env::var("PART") else { return };
    let scales: Vec<f32> = part.split(' ').map(|s| s.parse().unwrap()).collect();
    let stage = stage::open(1280.0, 800.0, scales[0]);
    for scene in ["main", "main-with-everything", "submenu", "icons", "connections", "settings-appearance", "sync"] {
        let show = stage::scenes().into_iter().find(|(n, _)| n == scene).expect(scene).1;
        stage::clear();
        stage.size(1280.0, 800.0, scales[0]);
        show(&app());
        stage::settle();
        for s in &scales {
            stage.size(1280.0, 800.0, *s);
            let _ = stage.draw();
        }
        let (w, h, pixels) = stage.draw();
        // The folder of the test has another name each time, which moves the rest of the path. The time and the free space change as well.
        let path = Area::of(&common::below(&window().ui.root_element(), "PaneView")[0]).y;
        let texts: Vec<_> = common::below(&window().ui.root_element(), "Label").iter().map(|e| { let a = Area::of(e); (e.accessible_label().unwrap_or_default().to_string(), a) }).collect();
        println!("\nSCREEN {scene} {w}x{h} {} {:?}", pixels.len(), texts.iter().filter(|(t, a)| !t.contains("stage-") && !t.contains(':') && !t.contains(" available") && !(path + 34.0..path + 62.0).contains(&a.y)).collect::<Vec<_>>());
    }
}

#[test]
fn from_screen_to_screen() {
    // The first of each pair was opened where the second one ends.
    let parts: Vec<String> = ["1.5", "1 1.5", "2 1 1.5", "1", "2 1", "1.25 1.75 1", "1.25", "2 1.25"].map(String::from).to_vec();
    let seen: Vec<(String, Vec<String>)> = common::run_parts("on_one_screen", &parts, &[]).into_iter().map(|(p, o)| (p, String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.starts_with("SCREEN ")).map(String::from).collect())).collect();
    let mut found = Vec::new();
    for (part, screens) in &seen {
        assert_eq!(screens.len(), 7, "{part}");
        let end = part.rsplit(' ').next().unwrap();
        let fresh = &seen.iter().find(|(p, _)| p == end).unwrap().1;
        for (a, b) in screens.iter().zip(fresh) {
            if a != b {
                let at = a.chars().zip(b.chars()).position(|(x, y)| x != y).unwrap_or(0);
                let around = |s: &str| s.chars().skip(at.saturating_sub(80)).take(200).collect::<String>();
                found.push(format!("{part}: {}\n   moved: {}\n  opened: {}", &a[..40.min(a.len())], around(a), around(b)));
            }
        }
    }
    assert!(found.is_empty(), "{} differences:\n{}", found.len(), found.join("\n"));
}
