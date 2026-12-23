//! The C interface, continued: the measures of windows (layout.rs of shellship-model).

use std::ffi::c_char;

use shellship_model::layout;

use crate::ffi::arg;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shellship_window_size(name: *const c_char, character: i32, line: i32, room_width: i32, room_height: i32, width: *mut i32, height: *mut i32) {
    let (w, h) = layout::window(&unsafe { arg(name) }, character, line, (room_width, room_height));
    unsafe {
        *width = w;
        *height = h;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_window_highest(room: i32) -> i32 {
    layout::highest(room)
}

#[unsafe(no_mangle)]
pub extern "C" fn shellship_layout_unit(line: i32) -> i32 {
    layout::unit(line)
}
