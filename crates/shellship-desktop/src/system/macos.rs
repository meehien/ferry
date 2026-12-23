use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use shellship_model::platform::App;

pub use super::store::{keep_secret, secret};

/// Where passwords go, in the text of a checkbox.
pub const STORE: &str = "the keychain";
pub const MONO: &str = "Menlo";

pub fn start() {
    if let Ok(s) = apple_native_keyring_store::keychain::Store::new() {
        keyring_core::set_default_store(s);
    }
}

pub fn trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// With the program that macOS has for it.
pub fn open(path: &Path) -> Result<(), String> {
    let out = Command::new("/usr/bin/open").arg(path).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// The system is dark. (Light has no value at all.)
pub fn dark() -> bool {
    Command::new("/usr/bin/defaults").args(["read", "-g", "AppleInterfaceStyle"]).stdin(Stdio::null()).output().is_ok_and(|o| o.stdout.starts_with(b"Dark"))
}

/// All applications: macOS says which open a file only to a program with its frameworks.
pub fn programs(_names: &[String]) -> Vec<App> {
    let mut dirs: Vec<PathBuf> = ["/Applications", "/System/Applications", "/Applications/Utilities", "/System/Applications/Utilities"].map(PathBuf::from).into();
    dirs.push(shellship_model::places::home().join("Applications"));
    let mut all: Vec<App> = Vec::new();
    for f in dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
        let path = f.path();
        if path.extension().is_some_and(|e| e == "app") {
            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            all.push(App { line: format!("/usr/bin/open -a {} {{files}}", shellship_core::ssh::shell_quote(&path.to_string_lossy())), name, fits: false });
        }
    }
    all.sort_by_key(|a| a.name.to_lowercase());
    all
}

/// Without a window of our own.
pub fn complain(text: &str) {
    let script = format!("display alert \"ShellShip\" message \"{}\"", text.replace(['"', '\\'], "'"));
    let _ = Command::new("/usr/bin/osascript").args(["-e", &script]).stdin(Stdio::null()).status();
}

/// The window hears where the pointer is.
pub fn pointer() -> Option<(i32, i32)> {
    None
}

/// Files on the clipboard of macOS are always copied; within ShellShip its own note says more.
pub fn mark_cut() {}
pub fn is_cut() -> bool {
    false
}

/// Give files to another program: it takes them where the button is let go.
pub fn drag(window: &impl slint::winit_030::winit::raw_window_handle::HasWindowHandle, files: Vec<PathBuf>) -> Result<(), String> {
    drag::start_drag(window, drag::DragItem::Files(files), drag::Image::Raw(include_bytes!("../../icon.png").to_vec()), |_, _| {}, drag::Options::default()).map_err(|e| e.to_string())
}

/// The disks that are there.
pub fn devices() -> Vec<(PathBuf, String)> {
    let all = std::fs::read_dir("/Volumes").into_iter().flatten().flatten();
    let mut all: Vec<(PathBuf, String)> = all.map(|v| {
        // The one of the system is a link to /.
        let to = v.path().canonicalize().unwrap_or_else(|_| v.path());
        (to, v.file_name().to_string_lossy().into_owned())
    }).collect();
    all.sort_by_key(|(p, name)| (p != Path::new("/"), name.to_lowercase()));
    all
}
