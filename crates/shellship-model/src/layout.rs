//! The measures of all windows: sizes in characters and lines of the font, and
//! one unit for spaces. A front end only adds the size of its font and of the
//! screen, so a window has no numbers of its own.

/// Of the screen, at most.
const SHARE: i32 = 90;

/// Window, width in characters, height in lines (0: as high as its content).
const WINDOWS: &[(&str, i32, i32)] = &[
    ("answer", 60, 0),
    ("form", 80, 0),
    ("command", 90, 0),
    ("info", 76, 0),
    ("tool-form", 76, 0),
    ("tool-list", 100, 42),
    ("quick-open", 76, 24),
    ("icons", 62, 36),
    ("workspaces", 66, 18),
    ("shortcuts", 72, 36),
    ("server", 84, 36),
    ("errors", 90, 20),
    ("view", 80, 38),
    ("checksums", 104, 24),
    ("checksums-two", 130, 24),
    ("output", 104, 28),
    ("log", 116, 30),
    ("settings", 116, 36),
    ("keys", 116, 38),
    ("connection", 128, 40),
    ("sync", 134, 44),
    ("saved", 124, 24),
    ("toolbar", 130, 32),
    ("preview", 120, 38),
];

/// The space between things that belong together; groups are two units apart.
/// Six pixels with a usual font.
#[must_use]
pub fn unit(line: i32) -> i32 {
    ((line + 1) / 3).max(4)
}

/// The size of a window in pixels, for a font with this character width and
/// line height, on a screen with this room. A height of 0 is that of the content.
#[must_use]
pub fn window(name: &str, character: i32, line: i32, room: (i32, i32)) -> (i32, i32) {
    let (columns, lines) = WINDOWS.iter().find(|w| w.0 == name).map_or((80, 0), |w| (w.1, w.2));
    let part = |all: i32| all * SHARE / 100;
    ((columns * character).min(part(room.0)), (lines * line).min(part(room.1)))
}

/// The most that a window may be high.
#[must_use]
pub fn highest(room: i32) -> i32 {
    room * SHARE / 100
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_the_font_and_stay_on_the_screen() {
        assert_eq!(window("settings", 8, 18, (1920, 1080)), (928, 648));
        assert_eq!(window("settings", 11, 25, (1920, 1080)), (1276, 900));
        assert_eq!(window("sync", 11, 25, (1024, 700)), (921, 630));
        assert_eq!(window("answer", 8, 18, (1920, 1080)).1, 0);
        for (name, ..) in WINDOWS {
            let (w, h) = window(name, 14, 40, (800, 600));
            assert!(w <= 720 && h <= 540, "{name}");
        }
    }

    #[test]
    fn units() {
        assert_eq!(unit(18), 6);
        assert_eq!(unit(25), 8);
        assert_eq!(unit(3), 4);
    }

    // A name that is not in the table would silently get the usual size.
    #[cfg(unix)]
    #[test]
    fn every_window_of_the_front_ends_is_known() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut used = std::collections::BTreeSet::new();
        for (folder, start) in [("shellship-qt/cpp", "ui::size("), ("shellship-app/src", "layout::size("), ("shellship-desktop/src/sheets", "fn size(&self) -> &'static str {")] {
            for f in std::fs::read_dir(crates.join(folder)).unwrap() {
                let Ok(text) = std::fs::read_to_string(f.unwrap().path()) else { continue };
                for call in text.split(start).skip(1) {
                    let end = call.find([';', '}']).unwrap_or(call.len());
                    used.extend(call[..end].split('"').skip(1).step_by(2).map(str::to_owned));
                }
            }
        }
        for name in &used {
            assert!(WINDOWS.iter().any(|w| w.0 == name), "{name}");
        }
        assert!(used.len() > 10, "{used:?}");
    }
}
