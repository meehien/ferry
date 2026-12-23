//! The versions for GTK, Qt, Windows and macOS have the same options and actions. What only one of them can have is
//! listed here with the reason.

use std::collections::BTreeSet;
use std::path::Path;

use shellship_model::actions;
use shellship_model::options::{self, FrontEnd, PAGES};

const ALL: [(FrontEnd, &str); 3] = [(FrontEnd::Gtk, "shellship-app/src"), (FrontEnd::Qt, "shellship-qt/cpp"), (FrontEnd::Desktop, "shellship-desktop/src")];

/// Option, the one that has it or not, and why.
const DIFFERENT: &[(&str, &[FrontEnd], &str)] = &[
    ("theme", &[FrontEnd::Gtk, FrontEnd::Desktop], "Qt has qt-theme, which can also be the colours of the desktop"),
    ("qt-theme", &[FrontEnd::Qt], "see theme"),
    ("highlight", &[FrontEnd::Qt], "the others have it as the accent of their theme"),
    ("menu-bar", if cfg!(target_os = "macos") { &[FrontEnd::Qt] } else { &[FrontEnd::Qt, FrontEnd::Desktop] }, "GTK has gtk-menu-bar, which is off at first, and macOS always shows one"),
    ("gtk-menu-bar", &[FrontEnd::Gtk], "see menu-bar"),
    ("toolbar-icons", &[FrontEnd::Gtk, FrontEnd::Qt], "Windows and macOS have no icon theme"),
    ("front-end", &[FrontEnd::Gtk, FrontEnd::Qt], "there is only one on Windows and macOS"),
];

#[test]
fn options() {
    let of = |front| PAGES.iter().filter(|p| p.id != "shortcuts").flat_map(|p| options::rows(p.id, front)).map(|r| r.id).collect::<BTreeSet<_>>();
    let sets = ALL.map(|(front, _)| (front, of(front)));
    let every: BTreeSet<_> = sets.iter().flat_map(|(_, s)| s).collect();
    for id in every {
        let here: Vec<_> = sets.iter().filter(|(_, s)| s.contains(id)).map(|(f, _)| *f).collect();
        let wanted = DIFFERENT.iter().find(|d| d.0 == id).map_or(ALL.map(|a| a.0).to_vec(), |d| d.1.to_vec());
        assert_eq!(here, wanted, "{id}");
    }
}

fn sources(folder: &Path) -> String {
    let read = |e: std::io::Result<std::fs::DirEntry>| {
        let p = e.unwrap().path();
        if p.is_dir() { sources(&p) } else { std::fs::read_to_string(p).unwrap_or_default() }
    };
    std::fs::read_dir(folder).unwrap().map(read).collect()
}

/// Each action has its name in the code that does it.
#[test]
fn actions_are_done() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut missing = Vec::new();
    for (front, folder) in ALL {
        let code = sources(&crates.join(folder));
        for a in actions::ACTIONS.iter().filter(|a| actions::is_in(front, a.id)) {
            // "view-mode::list" is the action view-mode with a value.
            let name = a.id.split("::").next().unwrap();
            if !code.contains(&format!("\"{name}\"")) && !code.contains(&format!("\"{}\"", a.id)) {
                missing.push((folder, a.id));
            }
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
}
