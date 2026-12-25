//! The top of the window. The bars are the title bar there, unless the user wants that of the system
//! (`ToolbarLayout::blend`): an empty place moves the window, and on Windows its buttons are ours.

use std::cell::Cell;
use std::time::Duration;

use shellship_model::settings;
use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::winit_030::WinitWindowAccessor;

use crate::app::app;
use crate::system;

/// How the system has to draw the title bar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bar {
    /// Its own.
    System,
    /// None: this one is ours, and so high.
    Ours(f32),
}

thread_local! {
    static WAS: Cell<Option<(bool, bool)>> = const { Cell::new(None) };
}

/// Another size alone changes nothing of that, and there are many while the user drags the edge of the window.
pub fn resized() {
    let a = app();
    let w = a.ui.window();
    if WAS.get() != Some((w.is_maximized(), w.is_fullscreen())) {
        dress();
    }
}

/// The system draws what the settings say, and the interface knows what became of the window.
pub fn dress() {
    let a = app();
    let w = a.ui.window();
    let (large, whole) = (w.is_maximized(), w.is_fullscreen());
    a.ui.set_filled(large || whole);
    a.ui.set_whole_screen(whole);
    let bar = if settings::peek(|s| s.toolbar.blend) { Bar::Ours(a.ui.get_title_height()) } else { Bar::System };
    // The first time comes before the system has a window, and changes nothing then.
    let there = w.with_winit_window(|w| system::dress(w, bar)).is_some();
    WAS.set(there.then_some((large, whole)));
}

/// The pointer has the window now, until its button is let go.
pub fn drag() {
    app().ui.window().with_winit_window(|w| w.drag_window().ok());
    // The system keeps the end of it for itself.
    shellship_model::exec::after(Duration::ZERO, || {
        let w = app();
        let w = w.ui.window();
        // Away from everything, because at the place of the second press it would be a double click.
        w.dispatch_event(WindowEvent::PointerReleased { position: slint::LogicalPosition::new(-9999.0, -9999.0), button: PointerEventButton::Left });
        w.dispatch_event(WindowEvent::PointerExited);
    });
}

/// A double click on an empty place.
pub fn zoom() {
    let a = app();
    let w = a.ui.window();
    if !w.with_winit_window(system::zoomed).unwrap_or(false) {
        w.set_maximized(!w.is_maximized());
    }
}

pub fn button(n: i32) {
    let a = app();
    let w = a.ui.window();
    match n {
        0 => w.set_minimized(true),
        1 => w.set_maximized(!w.is_maximized()),
        _ => crate::sheets::small::quit(),
    }
}
