//! ShellShip for Windows and macOS.
#![windows_subsystem = "windows"]

use shellship_model::vfs::Location;

fn main() {
    // Started by ssh to ask for a password: answer it, without a window.
    if let Some(code) = shellship_model::askpass::client_main() {
        std::process::exit(code);
    }
    shellship_core::renamed::take_over();
    #[cfg(windows)]
    if let Some(done) = shellship_desktop::system::opened_with() {
        return done.unwrap_or_else(|e| shellship_desktop::system::complain(&e));
    }
    #[cfg(windows)]
    shellship_core::private::become_portable();
    #[cfg(target_os = "macos")]
    shellship_desktop::system::find_programs();
    // Folders and addresses to open, each in a tab.
    let open = std::env::args_os().skip(1).filter_map(|a| {
        let text = a.to_string_lossy();
        Location::from_uri(&text).or_else(|| std::path::absolute(&a).ok().filter(|p| p.is_dir()).map(Location::Local))
    });
    if let Err(e) = shellship_desktop::start::program(open.collect()) {
        shellship_desktop::system::complain(&format!("ShellShip can't open its window: {e}"));
        std::process::exit(1);
    }
}
