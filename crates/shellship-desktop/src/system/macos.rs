use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
use shellship_ui::system::{Program, home, shell_quote};

pub use super::mac_window::{dress, dress_beside, menus, zoomed};
pub use super::store::{keep_secret, secret};

/// Where passwords go, in the text of a checkbox.
pub const STORE: &str = "the keychain";
pub const MONO: &str = "Menlo";

/// Of a text, and of one that says less, in pixels.
pub fn text_sizes() -> (f32, f32) {
    (13.0, 12.0)
}

/// As Slint makes it, but without its menus, and with a main window that has our title bar from the start. Those beside it
/// have that of macOS.
/// ShellShip draws the window itself and only what has changed, as on Windows. With OpenGL the system keeps four pictures of the
/// window and more on the graphics card, together about 90 MB. SHELLSHIP_RENDERER=femtovg is that way, to compare them (examples/usage.rs).
pub fn backend() -> Result<(), slint::PlatformError> {
    let main = Cell::new(true);
    let backend = i_slint_backend_winit::Backend::builder().with_default_menu_bar(false).with_renderer_name(std::env::var("SHELLSHIP_RENDERER").unwrap_or("software".into())).with_window_attributes_hook(move |a| {
        let ours = main.take() && shellship_ui::look::blend();
        a.with_titlebar_transparent(ours).with_title_hidden(ours).with_fullsize_content_view(ours)
    });
    slint::platform::set_platform(Box::new(backend.build()?)).map_err(|e| slint::PlatformError::Other(e.to_string()))
}

pub fn start() {
    if let Ok(s) = apple_native_keyring_store::keychain::Store::new() {
        keyring_core::set_default_store(s);
    }
}

/// A program that the Finder or the Dock starts gets the folders of the system only. This adds those of a terminal,
/// so that editors and tools of Homebrew are found. Before any other thread runs.
pub fn find_programs() {
    let now = std::env::var("PATH").unwrap_or_default();
    // SAFETY: the program has only this thread.
    unsafe { std::env::set_var("PATH", with_folders(&now, &listed(), &home())) };
}

/// What macOS adds for a shell: /etc/paths and the files of /etc/paths.d.
fn listed() -> Vec<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir("/etc/paths.d").into_iter().flatten().flatten().map(|f| f.path()).collect();
    files.sort();
    files.insert(0, "/etc/paths".into());
    files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).flat_map(|t| t.lines().map(str::to_string).collect::<Vec<_>>()).collect()
}

fn with_folders(now: &str, listed: &[String], home: &Path) -> String {
    let own = [".local/bin", "bin", ".cargo/bin"].map(|d| home.join(d).display().to_string());
    let known = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/Applications/Visual Studio Code.app/Contents/Resources/app/bin"].map(String::from);
    let mut all: Vec<String> = now.split(':').filter(|d| !d.is_empty()).map(String::from).collect();
    for d in listed.iter().cloned().chain(known).chain(own) {
        if d.starts_with('/') && !d.contains(':') && !all.contains(&d) && Path::new(&d).is_dir() {
            all.push(d);
        }
    }
    all.join(":")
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
pub fn programs(_names: &[String]) -> Vec<Program> {
    let mut dirs: Vec<PathBuf> = ["/Applications", "/System/Applications", "/Applications/Utilities", "/System/Applications/Utilities"].map(PathBuf::from).into();
    dirs.push(home().join("Applications"));
    let mut all: Vec<Program> = Vec::new();
    for f in dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
        let path = f.path();
        if path.extension().is_some_and(|e| e == "app") {
            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            all.push(Program { line: format!("/usr/bin/open -a {} {{files}}", shell_quote(&path.to_string_lossy())), name, fits: false });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_programs() {
        let home = Path::new("/none");
        assert_eq!(with_folders("/usr/bin:/bin", &["/usr/bin".into(), "/usr/sbin".into(), "relative".into(), "/not/there".into()], home).split(':').take(3).collect::<Vec<_>>(), ["/usr/bin", "/bin", "/usr/sbin"]);
        assert!(!with_folders("", &[], home).contains("/none"));
    }
}
