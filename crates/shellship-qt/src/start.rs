//! From the start of the program to its loop.

use std::ffi::{OsString, c_void};
use std::rc::Rc;

use shellship_ui::{Front, look};

use crate::bridge::{Host, List, Take, Text};
use crate::{HOST, exec, screen, system};

/// The program is asked by ssh for a password: the answer is given, and this is what the program ends with. Below 0: it
/// is not asked.
#[unsafe(no_mangle)]
pub extern "C" fn answer_ssh() -> i32 {
    shellship_ui::answer_ssh().unwrap_or(-1)
}

/// With what the program was called for: addresses and folders.
#[unsafe(no_mangle)]
pub extern "C" fn start(host: Host, open: List<Text>) {
    // It is called once.
    let _ = HOST.set(host);
    let open: Vec<OsString> = open.all().iter().map(|t| t.path().into_os_string()).collect();
    shellship_ui::start(Rc::new(screen::Window), &system::Desktop, Front::Qt, exec::QtLoop, open);
}

/// The program was called again: also with addresses and folders.
#[unsafe(no_mangle)]
pub extern "C" fn open_more(open: List<Text>) {
    shellship_ui::open(open.all().iter().map(|t| t.path().into_os_string()));
}

/// The loop runs.
#[unsafe(no_mangle)]
pub extern "C" fn begin() {
    shellship_ui::begin();
}

/// What `Host::redraw` asked for.
#[unsafe(no_mangle)]
pub extern "C" fn render() {
    shellship_ui::render();
}

/// The first picture of the window is there.
#[unsafe(no_mangle)]
pub extern "C" fn ready() {
    shellship_ui::ready();
}

#[unsafe(no_mangle)]
pub extern "C" fn set_dark(dark: bool) {
    shellship_ui::set_dark(dark);
}

/// The size that the window had at the end of the last time, and whether it was as large as the screen.
#[repr(C)]
pub struct WindowBefore {
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

#[unsafe(no_mangle)]
pub extern "C" fn window_before() -> WindowBefore {
    let ((width, height), maximized) = look::window();
    WindowBefore { width, height, maximized }
}

/// Gives what `keep_place` was told the last time.
#[unsafe(no_mangle)]
pub extern "C" fn place_before(to: *mut c_void, take: Take) {
    take(to, Text::new(look::place().as_bytes()));
}
#[unsafe(no_mangle)]
pub extern "C" fn keep_place(place: Text) {
    look::keep_place(place.str());
}

/// Gives the picture with this name as an SVG in this colour ("#rrggbb"), if it is one of lines.
#[unsafe(no_mangle)]
pub extern "C" fn line_picture(name: Text, colour: Text, to: *mut c_void, take: Take) {
    if let Some(svg) = look::svg(&name.str(), &colour.str()) {
        take(to, Text::new(svg.as_bytes()));
    }
}

/// Gives a folder in this colour as an SVG.
#[unsafe(no_mangle)]
pub extern "C" fn folder_picture(r: u8, g: u8, b: u8, to: *mut c_void, take: Take) {
    take(to, Text::new(look::folder(r, g, b).as_bytes()));
}

/// The usual distance between two things, for a line of text that is so high.
#[unsafe(no_mangle)]
pub extern "C" fn layout_unit(line: i32) -> i32 {
    look::unit(line)
}

/// How high a window can be on a screen that has so much room.
#[unsafe(no_mangle)]
pub extern "C" fn layout_highest(room: i32) -> i32 {
    look::highest(room)
}

/// The size of the picture of the program in the bar at the top of the window.
#[unsafe(no_mangle)]
pub extern "C" fn program_icon(beside_tools: bool, tool: i32, text: i32) -> i32 {
    look::program_icon(beside_tools, tool, text)
}

/// Where the button for a new tab is. `tabs`: where the last one ends; below 0: there is none.
#[unsafe(no_mangle)]
pub extern "C" fn new_tab_place(tabs: i32, start: i32, end: i32, width: i32, gap: i32) -> i32 {
    look::new_tab((tabs >= 0).then_some(tabs), start, end, width, gap)
}
