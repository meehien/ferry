//! What the tests of the window look at: the elements on top, their places, and the rules of docs/layout.md.
#![allow(dead_code)]

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use shellship_desktop::screen::window;
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// Runs a test of this program once for each part, all at the same time. A process has only one window, and a test that
/// has much to do is over sooner in several. The test finds its part in $PART.
pub fn run_parts(test: &str, parts: &[String], more: &[(&str, &Path)]) -> Vec<(String, Output)> {
    let program = std::env::current_exe().unwrap();
    let start = |part: &String| {
        // One that never ends is stopped, and its last line says where it was.
        let mut c = if cfg!(unix) { Command::new("sh") } else { Command::new(&program) };
        if cfg!(unix) {
            c.args(["-c", "ulimit -t 240; exec \"$@\"", "sh"]).arg(&program);
        }
        c.args(["--exact", test, "--ignored", "--nocapture"]).env("PART", part).envs(more.iter().copied());
        (part.clone(), c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap())
    };
    let all: Vec<_> = parts.iter().map(start).collect();
    let all: Vec<_> = all.into_iter().map(|(part, c)| std::thread::spawn(move || (part, c.wait_with_output().unwrap()))).collect();
    all.into_iter().map(|t| t.join().unwrap()).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub fn of(e: &ElementHandle) -> Area {
        let (p, s) = (e.absolute_position(), e.size());
        Area { x: p.x, y: p.y, w: s.width, h: s.height }
    }

    /// What both have.
    pub fn both(self, o: Area) -> Area {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Area { x, y, w: (self.x + self.w).min(o.x + o.w) - x, h: (self.y + self.h).min(o.y + o.h) - y }
    }

    pub fn is_seen(self) -> bool {
        self.w > 1.0 && self.h > 1.0
    }
}

struct Text {
    text: String,
    at: Area,
    seen: Area,
    cut: bool,
}

pub fn below(e: &ElementHandle, kind: &str) -> Vec<ElementHandle> {
    e.query_descendants().match_inherits(kind).find_all()
}

/// The elements that lie on top: only they can be used now.
pub fn layers(ui: &impl ElementRoot) -> Vec<ElementHandle> {
    let of = |kind: &str| ElementHandle::find_by_element_type_name(ui, kind).collect::<Vec<_>>();
    let menus = of("MenuPanel");
    if !menus.is_empty() {
        return menus;
    }
    if let Some(top) = of("SheetView").pop() {
        return vec![top];
    }
    let mut all = of("MenuBar");
    all.extend(of("WindowButtons"));
    all.extend(of("Toolbar"));
    all.extend(of("Sidebar"));
    all.extend(of("Bottom"));
    let panes = of("PaneView");
    let one = shellship_model::settings::peek(|s| s.panes == "one");
    all.extend(panes.into_iter().enumerate().filter(|(i, _)| !one || *i == window().ui.get_active() as usize).map(|(_, p)| p));
    all
}

/// What is wrong in one of them.
pub fn faults(layer: &ElementHandle, window: Area) -> Vec<String> {
    let mut out = Vec::new();
    let own = Area::of(layer);
    let inside = own.both(window);
    if (inside.w - own.w).abs() > 0.5 || (inside.h - own.h).abs() > 0.5 {
        out.push(format!("outside of the window: {own:?}"));
    }
    // What a list or a scroll view shows of its content.
    let mut views: Vec<(Area, Vec<Area>)> = Vec::new();
    for kind in ["ListView", "ScrollView", "Flickable"] {
        for v in below(layer, kind) {
            views.push((Area::of(&v), v.query_descendants().find_all().iter().map(Area::of).collect()));
        }
    }
    let seen = |at: Area| views.iter().filter(|(_, all)| all.contains(&at)).fold(inside, |s, (v, _)| s.both(*v)).both(at);

    let texts: Vec<Text> = below(layer, "Label")
        .iter()
        .filter(|e| e.computed_opacity() > 0.01)
        .filter_map(|e| {
            let text = e.accessible_label().filter(|t| !t.trim().is_empty())?.to_string();
            let at = Area::of(e);
            Some(Text { text, at, seen: seen(at), cut: e.accessible_description().is_some_and(|d| d == "cut") })
        })
        .collect();
    let scrolled = |t: &Text| views.iter().any(|(_, all)| all.contains(&t.at));
    for t in &texts {
        if t.cut && (t.seen.is_seen() || t.at.w < 1.0) {
            out.push(format!("cut: “{}” {:?}", t.text, t.at));
        }
        if t.at.w > 0.5 && (t.at.x < own.x - 0.5 || t.at.x + t.at.w > own.x + own.w + 0.5) {
            out.push(format!("beside its place: “{}” {:?} in {own:?}", t.text, t.at));
        }
        if !scrolled(t) && t.at.h > 0.5 && (t.at.y < own.y - 0.5 || t.at.y + t.at.h > own.y + own.h + 0.5) {
            out.push(format!("above or below its place: “{}” {:?} in {own:?}", t.text, t.at));
        }
    }
    for (i, a) in texts.iter().enumerate() {
        for b in &texts[i + 1..] {
            if a.seen.both(b.seen).is_seen() {
                out.push(format!("over each other: “{}” {:?} and “{}” {:?}", a.text, a.at, b.text, b.at));
            }
        }
    }
    let buttons: Vec<(String, Area)> = layer
        .query_descendants()
        .match_accessible_role(AccessibleRole::Button)
        .find_all()
        .iter()
        .filter(|e| e.computed_opacity() > 0.01)
        .map(|e| (e.accessible_label().unwrap_or_default().to_string(), Area::of(e)))
        .collect();
    let touched: Vec<Area> = below(layer, "TouchArea").iter().map(Area::of).collect();
    for (i, (name, at)) in buttons.iter().enumerate() {
        if at.w < 1.0 || at.h < 1.0 {
            continue;
        }
        if !touched.iter().any(|t| t.both(*at).w > at.w - 1.0 && t.both(*at).h > at.h - 1.0 && t.w < at.w + 9.0 && t.h < at.h + 9.0) {
            out.push(format!("nothing takes the pointer: “{name}” {at:?}"));
        }
        if at.w < 23.5 || at.h < 23.5 {
            out.push(format!("small button: “{name}” {at:?}"));
        }
        if at.x < own.x - 0.5 || at.x + at.w > own.x + own.w + 0.5 {
            out.push(format!("button beside its place: “{name}” {at:?} in {own:?}"));
        }
        for (other, o) in &buttons[i + 1..] {
            if seen(*at).both(seen(*o)).is_seen() {
                out.push(format!("buttons over each other: “{name}” {at:?} and “{other}” {o:?}"));
            }
        }
    }
    out
}

/// A line that has buttons at its ends.
const LINES: [&str; 3] = ["TabHead", "EntryRow", "Field"];

/// The rule for buttons: a picture is in the middle of its button, a button in the middle of its line, and one at the end
/// is as far from there as from the top and the bottom.
pub fn uneven(layer: &ElementHandle) -> Vec<String> {
    let mut out = Vec::new();
    let is_seen = |e: &ElementHandle| e.computed_opacity() > 0.01 && Area::of(e).is_seen();
    let named = |e: &ElementHandle| e.accessible_label().unwrap_or_default().to_string();
    // What lights up under the pointer: all of the button, or a part of it.
    let lit = |e: &ElementHandle| e.query_descendants().match_id("LineButton::mark").find_first().map_or_else(|| Area::of(e), |m| Area::of(&m));
    let buttons = |e: &ElementHandle| e.query_descendants().match_accessible_role(AccessibleRole::Button).find_all().into_iter().filter(is_seen).collect::<Vec<_>>();
    for b in buttons(layer) {
        let pictures: Vec<Area> = below(&b, "Picture").iter().filter(|e| is_seen(e)).map(Area::of).collect();
        if let [p] = pictures[..]
            && below(&b, "Label").iter().all(|l| !is_seen(l))
        {
            let l = lit(&b);
            let (left, right, top, bottom) = (p.x - l.x, l.x + l.w - p.x - p.w, p.y - l.y, l.y + l.h - p.y - p.h);
            if (left - right).abs() > 1.0 || (top - bottom).abs() > 1.0 || left.min(top) < 1.0 {
                out.push(format!("a picture that is not in the middle: “{}”, {left} left, {right} right, {top} above, {bottom} below", named(&b)));
            }
        }
    }
    // As in the other versions (shellship_model::arrange): "+" is beside the last tab, and nothing of the toolbar after ☰.
    for pane in below(layer, "PaneView") {
        let tabs = below(&pane, "TabHead").iter().filter(|t| is_seen(t)).map(|t| Area::of(t).x + Area::of(t).w).fold(0.0, f32::max);
        match buttons(&pane).iter().find(|b| named(b) == "New Tab").map(Area::of) {
            None => out.push("no button for a new tab".into()),
            Some(b) if tabs > 0.0 && !(0.0..=12.0).contains(&(b.x - tabs)) => out.push(format!("+ is not beside the last tab but {} after it", b.x - tabs)),
            _ => {}
        }
    }
    for bar in below(layer, "Toolbar").iter().chain(&below(layer, "SideTools")).filter(|b| is_seen(b)) {
        let all = buttons(bar);
        let far = |b: &ElementHandle| if Area::of(bar).w > Area::of(bar).h { Area::of(b).x } else { Area::of(b).y };
        match all.iter().find(|b| named(b) == "Menu") {
            None => out.push("no menu button at the end of the toolbar".into()),
            Some(m) => out.extend(all.iter().filter(|b| far(b) > far(m)).map(|b| format!("“{}” is after the menu button", named(b)))),
        }
    }
    for line in LINES.iter().flat_map(|k| below(layer, k)).filter(is_seen) {
        let at = Area::of(&line);
        // The line itself can be a button, and so can what lies under all of it.
        let mut own: Vec<(String, Area)> = buttons(&line).iter().filter(|b| b.type_name().is_some_and(|t| t == "LineButton")).map(|b| (named(b), lit(b))).collect();
        own.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        for (name, b) in &own {
            let (above, below) = (b.y - at.y, at.y + at.h - b.y - b.h);
            if (above - below).abs() > 1.0 || above < 3.0 {
                out.push(format!("a button that is not in the middle of its line: “{name}”, {above} above, {below} below"));
            }
        }
        for w in own.windows(2) {
            if w[1].1.x - w[0].1.x - w[0].1.w < 2.0 || (w[0].1.w, w[0].1.h) != (w[1].1.w, w[1].1.h) {
                out.push(format!("buttons side by side: “{}” {:?} and “{}” {:?}", w[0].0, w[0].1, w[1].0, w[1].1));
            }
        }
        if let Some((name, b)) = own.last() {
            // macOS has the one of a tab at the beginning, where the picture is otherwise.
            let (end, above) = (at.x + at.w - b.x - b.w, b.y - at.y);
            if (end - above).abs() > 1.0 && b.x + b.w / 2.0 > at.x + at.w / 2.0 {
                out.push(format!("a button that is not at the end of its line: “{name}”, {end} to the end, {above} above"));
            }
        }
    }
    out
}
