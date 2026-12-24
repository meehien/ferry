//! From the start of the program to its loop.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use shellship_model::exec::Executor;
use shellship_model::log::{self, Kind};
use shellship_model::settings::{self, Change};
use shellship_model::vfs::Location;
use shellship_model::{askpass, conn, jobs, keeping, theme};
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::window::Theme;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{CloseRequestResponse, ComponentHandle};

use crate::app::{App, JOBS, THEME, app};
use crate::{files, host, system, top, ui, wire};

/// The window with its model, and nothing that runs beside it: also for pictures and tests.
pub fn window(executor: impl Executor + 'static, open: Vec<Location>) -> Result<Rc<App>, slint::PlatformError> {
    host::install(executor);
    settings::peek(shellship_model::fmt::apply);
    let ui = ui::AppWindow::new()?;
    let a = App::start(ui);
    wire::connect(&a.ui);
    settings::listen(|c| {
        app().settings_changed(c);
        true
    });
    a.open(open);
    a.render();
    Ok(a)
}

/// Everything, until the window is closed.
pub fn program(open: Vec<Location>) -> Result<(), slint::PlatformError> {
    system::start();
    theme::set_system_dark(system::dark());
    system::backend()?;
    let a = window(host::Loop, open)?;
    a.ui.window().on_close_requested(|| {
        crate::sheets::small::quit();
        CloseRequestResponse::KeepWindowShown
    });
    a.ui.window().on_winit_window_event(|_, e| {
        heard(e);
        EventResult::Propagate
    });
    // The model's own parts start with the loop, which their tasks need.
    shellship_model::exec::after(Duration::ZERO, services);

    let ((w, h), big) = settings::peek(|s| (s.window_size, s.window_maximized));
    a.ui.window().set_size(slint::LogicalSize::new(w as f32, h as f32));
    a.ui.window().set_maximized(big);
    a.ui.show()?;
    slint::run_event_loop()?;
    a.ui.hide()
}

fn services() {
    top::dress();
    system::menus();
    settings::listen(|c| {
        match c {
            // The interface says first how high its bar is.
            Change::Toolbar => shellship_model::exec::after(Duration::ZERO, top::dress),
            Change::Keys => system::menus(),
            _ => {}
        }
        true
    });
    askpass::start(host::Questions, host::Store);
    conn::watch(|server, status| {
        app().connection_changed(server, status);
        true
    });
    jobs::listen(|| {
        app().change(JOBS);
        true
    });
    jobs::on_refresh(|folder| app().refresh(folder));
    jobs::watch_settings();
    log::start();
    for (kind, _) in Kind::ALL {
        log::follow(kind, move || {
            app().bottom.more_log(kind);
            true
        });
    }
    shellship_model::afterwards::listen(crate::sheets::ended::done);
    if jobs::restore() > 0 {
        app().bottom.open(0);
    }
    keeping::start_all();
}

thread_local! {
    /// Files that are being dropped: each comes with an event of its own.
    static DROPPED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    static POINTER: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
}

/// What Slint does not pass on: files from other programs, and light or dark.
/// What the program does with the news about its window.
pub fn heard(e: &WindowEvent) {
    tip(e);
    match e {
        WindowEvent::ThemeChanged(t) => {
            theme::set_system_dark(*t == Theme::Dark);
            app().change(THEME);
            app().settings_changed(Change::Theme);
        }
        WindowEvent::RedrawRequested => app().ready(),
        WindowEvent::Resized(_) => shellship_model::exec::after(Duration::ZERO, top::resized),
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

/// The end of the hover text, whatever has become of the thing that it is about.
fn tip(e: &WindowEvent) {
    let a = app();
    let t = a.ui.global::<ui::Tip>();
    match e {
        WindowEvent::CursorMoved { position, .. } if t.get_shown() => {
            let at = position.to_logical::<f32>(f64::from(a.ui.window().scale_factor()));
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
    let w = app();
    let w = w.ui.window();
    // While files are dragged Windows tells the window nothing about the pointer.
    let inner = w.with_winit_window(|w| w.inner_position().ok()).flatten();
    let (x, y) = match (system::pointer(), inner) {
        (Some((x, y)), Some(at)) => (f64::from(x - at.x), f64::from(y - at.y)),
        _ => POINTER.get(),
    };
    let scale = w.scale_factor();
    files::dropped_files(&files, x as f32 / scale, y as f32 / scale);
}
