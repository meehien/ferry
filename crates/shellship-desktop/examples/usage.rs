//! What the window costs on a Mac: `usage FOLDER [WIDTH HEIGHT]` does the same things for the same time in the real window, and says how much of a
//! processor ShellShip and the window server used for each, and the memory. SHELLSHIP_RENDERER chooses what draws (macos.rs).
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::process::Command;
    use std::time::{Duration, Instant};

    use shellship_desktop::app::app;
    use slint::platform::{Key, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition};

    fn said(program: &str, args: &[&str]) -> String {
        String::from_utf8_lossy(&Command::new(program).args(args).output().unwrap().stdout).into_owned()
    }

    /// Seconds of a processor so far: "1:02.34" of ps.
    fn used(who: &str) -> f64 {
        let me = std::process::id().to_string();
        let all = said("ps", &["-axo", "pid=,time=,comm="]);
        let line = all.lines().find(|l| if who.is_empty() { l.split_whitespace().next() == Some(&me) } else { l.ends_with(who) }).expect("a process");
        line.split_whitespace().nth(1).unwrap().split(':').fold(0.0, |sum, part| sum * 60.0 + part.parse::<f64>().unwrap())
    }

    fn memory() -> String {
        said("top", &["-l", "1", "-stats", "mem", "-pid", &std::process::id().to_string()]).lines().last().unwrap_or_default().trim().to_string()
    }

    fn event(e: WindowEvent) {
        slint::invoke_from_event_loop(move || app().ui.window().dispatch_event(e)).unwrap();
    }

    fn key(k: Key) {
        event(WindowEvent::KeyPressed { text: k.into() });
        event(WindowEvent::KeyReleased { text: k.into() });
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let folder = std::path::absolute(&args[0]).unwrap();
        let size: Vec<f32> = args[1..].iter().map(|a| a.parse().expect("a number")).collect();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            if let [w, h] = size[..] {
                slint::invoke_from_event_loop(move || app().ui.window().set_size(slint::LogicalSize::new(w, h))).unwrap();
            }
            std::thread::sleep(Duration::from_secs(2));
            let at = |x: f32, y: f32| LogicalPosition::new(x, y);
            let nothing: Box<dyn Fn(usize)> = Box::new(|_| {});
            let phases: Vec<(&str, u64, Box<dyn Fn(usize)>)> = vec![
                ("nothing", 100, nothing),
                ("the pointer over the files", 16, Box::new(move |n| event(WindowEvent::PointerMoved { position: at(200.0, 180.0 + (n * 3 % 480) as f32) }))),
                ("scrolling", 16, Box::new(move |n| event(WindowEvent::PointerScrolled { position: at(200.0, 400.0), delta_x: 0.0, delta_y: if n % 200 < 100 { -30.0 } else { 30.0 } }))),
                ("the arrow key", 50, Box::new(|n| key(if n % 60 < 30 { Key::DownArrow } else { Key::UpArrow }))),
                ("a menu opens and closes", 250, Box::new(|n| {
                    slint::invoke_from_event_loop(move || if n % 2 == 0 { shellship_desktop::act::context_menu(false, (300.0, 200.0)) } else { app().menus.close() }).unwrap();
                })),
            ];
            println!("start: memory {}", memory());
            for (name, every, f) in phases {
                let (t, own, server) = (Instant::now(), used(""), used("/WindowServer"));
                let mut n = 0;
                while t.elapsed() < Duration::from_secs(6) {
                    f(n);
                    n += 1;
                    std::thread::sleep((Duration::from_millis(every) * n as u32).saturating_sub(t.elapsed()));
                }
                let s = t.elapsed().as_secs_f64();
                println!("{name:28} ShellShip {:5.1} %, window server {:5.1} %, memory {}", (used("") - own) / s * 100.0, (used("/WindowServer") - server) / s * 100.0, memory());
            }
            std::process::exit(0);
        });
        shellship_desktop::start::program(vec![shellship_model::vfs::Location::Local(folder)]).unwrap();
    }
}
