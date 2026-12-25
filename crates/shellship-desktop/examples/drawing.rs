//! How long the computer works from something that the user does until the picture of it is drawn, without a window:
//! `drawing [WIDTH HEIGHT SCALE]`. Of each: the work before the drawing, the drawing, and how many pictures it took.
use std::time::Instant;

use shellship_desktop::screen::window;
use shellship_ui::inside::app::app;
use shellship_desktop::stage;
use shellship_ui::inside::{act, bars};
use slint::ComponentHandle;
use slint::platform::{Key, WindowAdapter, WindowEvent};
use slint::platform::software_renderer::RepaintBufferType;

struct Bench {
    s: stage::Stage,
    pixels: Vec<slint::Rgb8Pixel>,
}

impl Bench {
    fn draw(&mut self) -> bool {
        window().ready();
        let size = WindowAdapter::size(&*self.s.window);
        self.pixels.resize((size.width * size.height) as usize, slint::Rgb8Pixel::default());
        self.s.window.draw_if_needed(|r| {
            r.render(&mut self.pixels, size.width as usize);
        })
    }

    /// Until nothing is left to draw.
    fn one(&mut self, f: &dyn Fn(&Bench)) -> (f64, f64, usize) {
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
        let (mut before, mut drawing, mut pictures) = (0.0, 0.0, 0);
        let t = Instant::now();
        f(self);
        before += ms(t);
        for _ in 0..8 {
            let t = Instant::now();
            slint::platform::update_timers_and_animations();
            before += ms(t);
            let t = Instant::now();
            if !self.draw() {
                break;
            }
            drawing += ms(t);
            pictures += 1;
        }
        (before, drawing, pictures)
    }

    fn many(&mut self, name: &str, steps: usize, f: &dyn Fn(&Bench, usize)) {
        let mut all: Vec<(f64, f64, usize)> = (0..steps).map(|n| self.one(&|b| f(b, n))).collect();
        all.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
        let (m, l) = (all[steps / 2], all[steps - 1]);
        println!("{name:34} median {:6.1} ms = {:5.1} + drawing {:5.1}, {} pictures; longest {:6.1} ms", m.0 + m.1, m.0, m.1, m.2, l.0 + l.1);
    }
}

fn main() {
    let mut args = std::env::args().skip(1).map(|a| a.parse::<f32>().expect("a number"));
    let mut next = |or: f32| args.next().unwrap_or(or);
    let (w, h, scale) = (next(1280.0), next(800.0), next(2.0));
    let s = stage::open_with(w, h, scale, RepaintBufferType::ReusedBuffer);
    println!("{w} x {h}, scale {scale}");
    let mut b = Bench { s, pixels: Vec::new() };
    let a = app();
    b.one(&|_| window().ui.window().request_redraw());
    // A long list in both panes.
    let many = b.s.home.join("many");
    std::fs::create_dir_all(&many).unwrap();
    (0..2000).for_each(|n| std::fs::write(many.join(format!("file-{n}.txt")), "x").unwrap());
    for t in a.tabs() {
        t.browser.navigate(shellship_model::vfs::Location::Local(many.clone()));
    }
    stage::settle();
    b.one(&|_| {});
    let key = |b: &Bench, k: Key| {
        b.s.window.dispatch_event(WindowEvent::KeyPressed { text: k.into() });
        b.s.window.dispatch_event(WindowEvent::KeyReleased { text: k.into() });
    };
    b.many("the arrow key", 200, &|b, n| key(b, if n % 60 < 30 { Key::DownArrow } else { Key::UpArrow }));
    b.many("another order by name", 20, &|_, n| app().tab().sort_by("name", n % 2 == 0));
    b.many("another order by kind", 20, &|_, n| app().tab().sort_by("kind", n % 2 == 0));
    app().tab().sort_by("name", false);
    let position = slint::LogicalPosition::new(w * 0.3, h * 0.5);
    b.many("scrolling", 200, &|b, n| b.s.window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: if n % 200 < 100 { -30.0 } else { 30.0 } }));
    b.many("the pointer over the files", 200, &|b, n| b.s.window.dispatch_event(WindowEvent::PointerMoved { position: slint::LogicalPosition::new(w * 0.3, h * 0.3 + (n * 3 % 300) as f32) }));
    b.many("everything anew", 20, &|b, _| b.s.window.request_redraw());
    b.many("a menu opens or closes", 40, &|_, n| if n % 2 == 0 { window().menus.title(2, 90.0, 30.0, true) } else { window().menus.close() });
    b.many("the menu of connections", 40, &|_, n| if n % 2 == 0 { bars::tool_pressed("connections", 700.0, 60.0) } else { window().menus.close() });
    window().menus.title(0, 40.0, 30.0, true);
    b.one(&|_| {});
    b.many("from menu to menu", 40, &|_, n| window().menus.title((n % 7) as i32, 40.0 + 40.0 * (n % 7) as f32, 30.0, false));
    b.many("over a menu", 40, &|_, n| window().menus.hover(0, n % 5, (60.0, 40.0 + 24.0 * (n % 5) as f32)));
    window().menus.close();
    b.one(&|_| {});
    b.many("a window inside opens or closes", 20, &|_, n| if n % 2 == 0 { act::run("preferences") } else if let Some(o) = app().sheets.top() { app().sheets.close(&o) });
    b.many("another size of the window", 60, &|b, n| {
        let by = if n < 30 { n } else { 60 - n } as f32 * 6.0;
        b.s.window.set_size(slint::PhysicalSize::new(((w - by) * scale) as u32, ((h - by) * scale) as u32));
    });
}
