//! The rules of docs/layout.md, checked on everything the window can show and at several sizes: no text is cut unless
//! its place has a fixed width, no two texts lie over each other, nothing leaves its place and no button is too small.
//! Every text is a `Label`, which says whether it fits while `Dbg.on` is set.
#![cfg(feature = "shots")]

use shellship_desktop::app::app;
use shellship_desktop::stage;
use shellship_desktop::ui::Dbg;
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use slint::ComponentHandle;

const SIZES: [(f32, f32); 4] = [(720.0, 440.0), (900.0, 600.0), (1280.0, 800.0), (1920.0, 1100.0)];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Area {
    fn of(e: &ElementHandle) -> Area {
        let (p, s) = (e.absolute_position(), e.size());
        Area { x: p.x, y: p.y, w: s.width, h: s.height }
    }

    /// What both have.
    fn both(self, o: Area) -> Area {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Area { x, y, w: (self.x + self.w).min(o.x + o.w) - x, h: (self.y + self.h).min(o.y + o.h) - y }
    }

    fn is_seen(self) -> bool {
        self.w > 1.0 && self.h > 1.0
    }
}

struct Text {
    text: String,
    at: Area,
    seen: Area,
    cut: bool,
}

fn below(e: &ElementHandle, kind: &str) -> Vec<ElementHandle> {
    e.query_descendants().match_inherits(kind).find_all()
}

/// The elements that lie on top: only they can be used now.
fn layers(ui: &impl ElementRoot) -> Vec<ElementHandle> {
    let of = |kind: &str| ElementHandle::find_by_element_type_name(ui, kind).collect::<Vec<_>>();
    let menus = of("MenuPanel");
    if !menus.is_empty() {
        return menus;
    }
    if let Some(top) = of("SheetView").pop() {
        return vec![top];
    }
    let mut all = of("MenuBar");
    all.extend(of("Toolbar"));
    all.extend(of("Sidebar"));
    all.extend(of("Bottom"));
    let panes = of("PaneView");
    let one = shellship_model::settings::peek(|s| s.panes == "one");
    all.extend(panes.into_iter().enumerate().filter(|(i, _)| !one || *i == app().ui.get_active() as usize).map(|(_, p)| p));
    all
}

/// What is wrong in one of them.
fn faults(layer: &ElementHandle, window: Area) -> Vec<String> {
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
fn uneven(layer: &ElementHandle) -> Vec<String> {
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

#[test]
fn everything_has_its_place() {
    let stage = stage::open(1280.0, 800.0, 1.0);
    app().ui.global::<Dbg>().set_on(true);
    let mut found = Vec::new();
    let mut texts = 0;
    stage::walk(&stage, |stage, name| {
        for (w, h) in SIZES {
            stage.size(w, h, 1.0);
            let _ = stage.draw();
            let all = layers(&app().ui);
            assert!(!all.is_empty(), "{name}: nothing to look at");
            for l in all {
                texts += below(&l, "Label").len();
                let wrong = faults(&l, Area { x: 0.0, y: 0.0, w, h }).into_iter().chain(uneven(&l));
                found.extend(wrong.map(|f| format!("{name} {w}x{h} {}: {f}", l.type_name().unwrap_or_default())));
            }
        }
        stage.size(1280.0, 800.0, 1.0);
    });
    assert!(texts > 5_000, "only {texts} texts: they are not found");
    if let Some(f) = std::env::var_os("LAYOUT_FAULTS") {
        std::fs::write(f, found.join("\n")).unwrap();
    }
    assert!(found.is_empty(), "{} faults:\n{}", found.len(), found.iter().take(400).cloned().collect::<Vec<_>>().join("\n"));
}
