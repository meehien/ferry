//! From the start of the program to its loop.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use shellship_ui::look::{self, Change};
use shellship_ui::system::LocalFuture;
use shellship_ui::{Executor, Front, user};
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::window::Theme;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{CloseRequestResponse, ComponentHandle, Global};

use crate::screen::{Window, window as open_window};
use crate::{system, top, ui, wire};

/// Slint's loop.
pub struct Loop;

impl Executor for Loop {
    fn spawn_local(&self, f: LocalFuture<()>) {
        // It fails only when the loop has ended.
        let _ = slint::spawn_local(f);
    }
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
        slint::Timer::single_shot(d, f);
    }
    fn every(&self, d: Duration, f: Box<dyn FnMut() -> bool>) {
        every(d, f);
    }
}

fn every(d: Duration, mut f: Box<dyn FnMut() -> bool>) {
    slint::Timer::single_shot(d, move || {
        if f() {
            every(d, f);
        }
    });
}

/// The window with the application in it, and nothing that runs beside it: also for pictures and tests.
pub fn window(executor: impl Executor + 'static, open: impl IntoIterator<Item = OsString>) -> Result<Rc<Window>, slint::PlatformError> {
    let w = Window::start(ui::AppWindow::new()?);
    wire::connect(&w.ui);
    shellship_ui::start(w.clone(), &system::Desktop, Front::Desktop, executor, open);
    Ok(w)
}

/// Everything, until the window is closed.
pub fn program(open: impl IntoIterator<Item = OsString>) -> Result<(), slint::PlatformError> {
    system::start();
    shellship_ui::set_dark(system::dark());
    system::backend()?;
    let w = window(Loop, open)?;
    w.many.set(true);
    w.ui.window().on_close_requested(|| {
        user::quit();
        CloseRequestResponse::KeepWindowShown
    });
    w.ui.window().on_winit_window_event(|_, e| {
        heard(e);
        EventResult::Propagate
    });
    // What runs beside the window starts with the loop, which its tasks need.
    slint::Timer::single_shot(Duration::ZERO, || {
        top::dress();
        system::menus();
        look::listen(|c| match c {
            // The interface says first how high its bar is.
            Change::Toolbar => slint::Timer::single_shot(Duration::ZERO, top::dress),
            Change::Keys => system::menus(),
        });
        shellship_ui::begin();
    });

    let ((width, height), big) = look::window();
    w.ui.window().set_size(slint::LogicalSize::new(width as f32, height as f32));
    w.ui.window().set_maximized(big);
    w.ui.show()?;
    slint::run_event_loop()?;
    w.ui.hide()
}

thread_local! {
    /// Files that are being dropped: each comes with an event of its own.
    static DROPPED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    static POINTER: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
}

/// What Slint does not pass on: files from other programs, and light or dark.
pub fn heard(e: &WindowEvent) {
    tip(&open_window().ui, e);
    match e {
        WindowEvent::Focused(true) => open_window().fronted(""),
        WindowEvent::ThemeChanged(t) => shellship_ui::set_dark(*t == Theme::Dark),
        WindowEvent::RedrawRequested => open_window().ready(),
        WindowEvent::Resized(_) => slint::Timer::single_shot(Duration::ZERO, top::resized),
        WindowEvent::CursorMoved { position, .. } => POINTER.set((position.x, position.y)),
        WindowEvent::DroppedFile(path) => {
            let first = DROPPED.with_borrow_mut(|d| {
                d.push(path.clone());
                d.len() == 1
            });
            if first {
                slint::Timer::single_shot(Duration::ZERO, take_dropped);
            }
        }
        _ => {}
    }
}

/// What a window beside the main one tells.
pub fn beside(ui: &ui::SheetWindow, id: &str) {
    let (weak, close, id) = (ui.as_weak(), id.to_string(), id.to_string());
    ui.window().on_close_requested(move || {
        open_window().fronted(&close);
        user::close();
        // It goes when shellship-ui says so: there can be a question.
        CloseRequestResponse::KeepWindowShown
    });
    ui.window().on_winit_window_event(move |_, e| {
        if let Some(ui) = weak.upgrade() {
            tip(&ui, e);
        }
        match e {
            WindowEvent::Focused(true) => open_window().fronted(&id),
            WindowEvent::RedrawRequested => open_window().ready(),
            _ => {}
        }
        EventResult::Propagate
    });
}

/// The end of the hover text, whatever has become of the thing that it is about.
fn tip<'a, U: ComponentHandle>(ui: &'a U, e: &WindowEvent)
where
    ui::Tip<'a>: Global<'a, U>,
{
    let t = ui.global::<ui::Tip>();
    match e {
        WindowEvent::CursorMoved { position, .. } if t.get_shown() => {
            let at = position.to_logical::<f32>(f64::from(ui.window().scale_factor()));
            let on = (t.get_x()..t.get_x() + t.get_width()).contains(&at.x) && (t.get_y()..t.get_y() + t.get_height()).contains(&at.y);
            t.set_shown(on);
        }
        WindowEvent::MouseInput { state: ElementState::Pressed, .. } | WindowEvent::KeyboardInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
            t.set_shown(false);
            t.set_quiet(true);
        }
        _ => {}
    }
}

fn take_dropped() {
    let files = DROPPED.take();
    let w = open_window();
    let w = w.ui.window();
    // While files are dragged Windows tells the window nothing about the pointer.
    let inner = w.with_winit_window(|w| w.inner_position().ok()).flatten();
    let (x, y) = match (system::pointer(), inner) {
        (Some((x, y)), Some(at)) => (f64::from(x - at.x), f64::from(y - at.y)),
        _ => POINTER.get(),
    };
    let scale = w.scale_factor();
    user::drop_files(&files, (x as f32 / scale, y as f32 / scale), false);
}
