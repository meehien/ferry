//! The operating system draws the letters on Windows and macOS, on screens of every scale. When it cannot open a font, the
//! program draws them itself, which only looks a little different: this test says so. (Wine has no complete DirectWrite.)
#![cfg(all(feature = "shots", any(target_os = "macos", target_os = "windows")))]

use std::sync::atomic::Ordering;

use i_slint_renderer_software::{GLYPHS_DRAWN_BY_SYSTEM, GLYPHS_REFUSED_BY_SYSTEM};
use shellship_ui::inside::app::app;
use shellship_desktop::stage;

#[test]
fn the_system_draws_all_letters() {
    let stage = stage::open(1280.0, 800.0, 1.0);
    let scenes = stage::scenes();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for scene in ["main-with-everything", "submenu", "connections", "settings-appearance"] {
            let show = &scenes.iter().find(|(n, _)| *n == scene).expect(scene).1;
            stage::clear();
            stage.size(1280.0, 800.0, scale);
            show(&app());
            stage::settle();
            let _ = stage.draw();
        }
    }
    let (drawn, refused) = (GLYPHS_DRAWN_BY_SYSTEM.load(Ordering::Relaxed), GLYPHS_REFUSED_BY_SYSTEM.load(Ordering::Relaxed));
    println!("{drawn} glyphs drawn by the system, {refused} refused");
    assert!(drawn > 300 && refused == 0);
}
