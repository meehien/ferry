//! ShellShip for Windows and macOS.
#![windows_subsystem = "windows"]

fn main() {
    // Started by ssh to ask for a password: answer it, without a window.
    if let Some(code) = shellship_ui::answer_ssh() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(done) = shellship_desktop::system::opened_with() {
        return done.unwrap_or_else(|e| shellship_desktop::system::complain(&e));
    }
    #[cfg(windows)]
    shellship_ui::become_portable();
    #[cfg(target_os = "macos")]
    shellship_desktop::system::find_programs();
    // Folders and addresses to open, each in a tab.
    if let Err(e) = shellship_desktop::start::program(std::env::args_os().skip(1)) {
        shellship_desktop::system::complain(&format!("ShellShip can't open its window: {e}"));
        std::process::exit(1);
    }
}
