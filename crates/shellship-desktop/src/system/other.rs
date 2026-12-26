//! Linux has the GTK and Qt front ends. Here this one only draws pictures and runs its tests.

use std::path::{Path, PathBuf};

use shellship_ui::system::Program;

pub const STORE: &str = "the keyring";
pub const MONO: &str = "Noto Sans Mono";

/// Of a text, and of one that says less, in pixels.
pub fn text_sizes() -> (f32, f32) {
    (13.0, 12.0)
}

pub fn start() {}
pub fn backend() -> Result<(), slint::PlatformError> {
    Ok(())
}
pub fn menus() {}
pub fn dress(_window: &slint::winit_030::winit::window::Window, _bar: crate::top::Bar) {}
pub fn dress_beside(_window: &slint::winit_030::winit::window::Window, _dark: bool, _bar: shellship_ui::draw::Colour, _text: shellship_ui::draw::Colour) {}
pub fn zoomed(_window: &slint::winit_030::winit::window::Window) -> bool {
    false
}

pub fn trash(_path: &Path) -> Result<(), String> {
    Err("There is no trash here.".into())
}

pub fn open(_path: &Path) -> Result<(), String> {
    Err("not here".into())
}

pub fn dark() -> bool {
    true
}

pub fn programs(names: &[String]) -> Vec<Program> {
    let app = |name: &str, fits| Program { name: name.into(), line: format!("{} {{file}}", name.to_lowercase()), fits };
    vec![app("Notepad", !names.is_empty()), app("Paint", false)]
}

pub fn complain(text: &str) {
    eprintln!("{text}");
}
pub fn pointer() -> Option<(i32, i32)> {
    None
}

pub fn mark_cut() {}
pub fn is_cut() -> bool {
    false
}

pub fn secret(_account: &str) -> Option<String> {
    None
}
pub fn keep_secret(_account: &str, _secret: &str) -> Result<(), String> {
    Err("There is no keyring here.".into())
}

pub fn devices() -> Vec<(PathBuf, String)> {
    vec![("/".into(), "File System".into())]
}
