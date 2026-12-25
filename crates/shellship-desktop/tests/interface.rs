//! What can be said about the interface from its source alone. Slint's own parser reads `ui/`, so nothing is guessed from
//! the text. The rules are in docs/testing.md; an exception is in the lists here, with the reason.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use i_slint_compiler::diagnostics::BuildDiagnostics;
use i_slint_compiler::parser::{SyntaxKind, SyntaxNode, parse_file};

/// What the pointer can do on a place that has no role, and the other way to do it.
const OTHER_WAY: &[(&str, &str)] = &[
    ("tab-add", "the button beside the tabs"),
    ("path-edit", "the button at the end of the path"),
    ("toast", "the message goes by itself, and is read aloud"),
    ("touch", "the Tab key goes to the other pane"),
    ("window-zoom", "the button and the keys of the system"),
];

/// Parts that react to the pointer for others: those that use one have the role.
const PARTS: [&str; 4] = ["Press", "RowTouch", "Grip", "Divider"];

/// Where time itself is what counts. Everything else waits for an event.
const TIMERS: &[(&str, &str)] = &[("TipOn", "the pointer has rested for a while"), ("AppWindow", "a hover text has been there long enough"), ("SheetView", "the list goes on while a row is held at its edge")];

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().into()
}

fn files(folder: &Path, end: &str) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for e in std::fs::read_dir(folder).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            all.extend(files(&p, end));
        } else if p.extension().is_some_and(|x| x == end) {
            all.push((p.file_name().unwrap().to_string_lossy().into(), std::fs::read_to_string(&p).unwrap()));
        }
    }
    all.sort();
    all
}

struct Ui {
    files: Vec<(String, SyntaxNode)>,
    /// The code of the program, without comments.
    code: String,
}

fn ui() -> Ui {
    let folder = crates().join("shellship-desktop/ui");
    let files = files(&folder, "slint")
        .into_iter()
        .map(|(name, _)| {
            let mut d = BuildDiagnostics::default();
            let tree = parse_file(folder.join(&name), &mut d).unwrap();
            assert!(!d.has_errors(), "{name}");
            (name, tree)
        })
        .collect::<Vec<_>>();
    assert!(files.len() > 8);
    let code = self::files(&crates().join("shellship-desktop/src"), "rs").into_iter().map(|(_, t)| t).collect::<String>();
    let code = code.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    Ui { files, code }
}

fn kebab(s: &str) -> String {
    s.trim().replace('_', "-")
}

/// The first name directly in this node. After that of a callback come those of its arguments.
fn name(n: &SyntaxNode) -> String {
    if n.kind() == SyntaxKind::CallbackConnection {
        return n.child_text(SyntaxKind::Identifier).map(|t| kebab(&t)).unwrap_or_default();
    }
    let own = n.child_node(SyntaxKind::DeclaredIdentifier).and_then(|d| d.child_text(SyntaxKind::Identifier)).or_else(|| n.child_text(SyntaxKind::Identifier));
    own.map(|t| kebab(&t)).unwrap_or_default()
}

fn of(n: &SyntaxNode, kind: SyntaxKind) -> Vec<SyntaxNode> {
    n.descendants().filter(|d| d.kind() == kind).collect()
}

fn base(element: &SyntaxNode) -> String {
    element.child_node(SyntaxKind::QualifiedName).map(|q| q.text().to_string().trim().into()).unwrap_or_default()
}

/// `name: value;` and `name => { }` of an element itself.
fn has(element: &SyntaxNode, what: &str) -> bool {
    element.children().filter(|c| matches!(c.kind(), SyntaxKind::Binding | SyntaxKind::CallbackConnection | SyntaxKind::TwoWayBinding)).any(|c| name(&c) == what)
}

fn line(n: &SyntaxNode) -> usize {
    let start = usize::from(n.text_range().start());
    let all = n.source_file.source().unwrap();
    all[..start.min(all.len())].matches('\n').count() + 1
}

/// This one and all that it is in.
fn around(n: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> + use<> {
    std::iter::successors(Some(n.clone()), SyntaxNode::parent)
}

fn component(n: &SyntaxNode) -> Option<SyntaxNode> {
    around(n).find(|p| p.kind() == SyntaxKind::Component)
}

fn report(rule: &str, faults: Vec<String>) {
    assert!(faults.is_empty(), "{rule}:\n  {}", faults.join("\n  "));
}

/// The path of each component's callbacks: declared, used inside, and answered by somebody outside.
#[test]
fn every_callback_is_used_and_answered() {
    let ui = ui();
    let mut faults = Vec::new();
    let mut count = 0;
    // Everything that is called, anywhere: `x.name(…)`, `name(…)`, and what is answered.
    let (mut calls, mut answered, mut linked) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for (_, f) in &ui.files {
        calls.extend(called(f));
        answered.extend(of(f, SyntaxKind::CallbackConnection).iter().map(name));
        linked.extend(of(f, SyntaxKind::TwoWayBinding).iter().map(name));
    }
    for (file, f) in &ui.files {
        for d in of(f, SyntaxKind::CallbackDeclaration) {
            count += 1;
            let (id, at) = (name(&d), format!("{file}:{}", line(&d)));
            let global = file == "act.slint";
            if !calls.contains(&id) && !linked.contains(&id) {
                faults.push(format!("{at}: nothing calls “{id}”"));
            }
            let in_code = ui.code.contains(&format!("on_{}", id.replace('-', "_")));
            if if global { !in_code } else { !answered.contains(&id) && !linked.contains(&id) && !in_code } {
                faults.push(format!("{at}: nothing answers “{id}”"));
            }
        }
    }
    assert!(count >= 100, "only {count} callbacks");
    report("Callbacks", faults);
}

#[test]
fn every_property_is_used() {
    let ui = ui();
    let mut words: BTreeMap<String, usize> = BTreeMap::new();
    for (_, f) in &ui.files {
        for t in f.descendants().flat_map(|n| n.children_with_tokens().collect::<Vec<_>>()).filter_map(|t| t.into_token()) {
            if t.kind() == SyntaxKind::Identifier {
                *words.entry(kebab(t.text())).or_default() += 1;
            }
        }
    }
    let mut faults = Vec::new();
    for (file, f) in &ui.files {
        for d in of(f, SyntaxKind::PropertyDeclaration) {
            let id = name(&d);
            let snake = id.replace('-', "_");
            if words.get(&id).copied().unwrap_or(0) < 2 && !ui.code.contains(&format!("get_{snake}")) {
                faults.push(format!("{file}:{}: “{id}” is never read", line(&d)));
            }
        }
    }
    report("Properties", faults);
}

/// The last names of all that is called in this node.
fn called(n: &SyntaxNode) -> BTreeSet<String> {
    let last = |c: &SyntaxNode| c.descendants().find(|d| d.kind() == SyntaxKind::QualifiedName).map(|q| kebab(q.text().to_string().rsplit('.').next().unwrap()));
    of(n, SyntaxKind::FunctionCallExpression).iter().filter_map(last).collect()
}

/// The element that a screen reader has for this place: one around it, or one beside it that is as large.
fn spoken(e: &SyntaxNode) -> Option<SyntaxNode> {
    let has_role = |p: &SyntaxNode| has(p, "accessible-role") && !["groupbox", "none"].iter().any(|r| p.children().any(|b| b.kind() == SyntaxKind::Binding && name(&b) == "accessible-role" && b.text().to_string().contains(r)));
    around(e).take_while(|p| p.kind() != SyntaxKind::Component).filter(|p| p.kind() == SyntaxKind::Element).find_map(|p| {
        if has_role(&p) {
            return Some(p);
        }
        let inner = |c: SyntaxNode| match c.kind() {
            SyntaxKind::SubElement => c.child_node(SyntaxKind::Element),
            SyntaxKind::ConditionalElement => c.child_node(SyntaxKind::SubElement).and_then(|s| s.child_node(SyntaxKind::Element)),
            _ => None,
        };
        p.children().filter_map(inner).find(|c| base(c) == "Rectangle" && has_role(c))
    })
}

/// What can be clicked has a role, a name and an action, for the keyboard and for screen readers.
#[test]
fn what_can_be_clicked_is_accessible() {
    let ui = ui();
    let mut faults = Vec::new();
    let mut count = 0;
    for (file, f) in &ui.files {
        for e in of(f, SyntaxKind::Element) {
            let part = component(&e).map(|c| name(&c)).unwrap_or_default();
            let kind = base(&e);
            let clicks: Vec<_> = e.children().filter(|c| c.kind() == SyntaxKind::CallbackConnection && ["clicked", "double-clicked"].contains(&name(c).as_str())).collect();
            if PARTS.contains(&part.as_str()) || !(kind == "RowTouch" || ["TouchArea", "Press"].contains(&kind.as_str()) && !clicks.is_empty()) {
                continue;
            }
            count += 1;
            // Without a call it only moves its own window.
            let calls = clicks.iter().flat_map(called).collect::<Vec<_>>();
            if kind == "TouchArea" && calls.iter().all(|c| OTHER_WAY.iter().any(|(o, _)| o == c)) {
                continue;
            }
            let at = format!("{file}:{} in {part}", line(&e));
            let Some(owner) = spoken(&e) else {
                faults.push(format!("{at}: no accessible-role"));
                continue;
            };
            if !has(&owner, "accessible-label") {
                faults.push(format!("{at}: no accessible-label"));
            }
            let can_be_off = component(&e).is_some_and(|c| of(&c, SyntaxKind::PropertyDeclaration).iter().any(|p| name(p) == "enabled"));
            if can_be_off && !has(&owner, "accessible-enabled") {
                faults.push(format!("{at}: no accessible-enabled"));
            }
            if !["accessible-action-default", "accessible-action-set-value", "accessible-action-expand"].iter().any(|a| has(&owner, a)) {
                faults.push(format!("{at}: no accessible-action"));
            }
        }
    }
    assert!(count > 15, "only {count} areas");
    report("What can be clicked", faults);
}

/// A `Label` knows whether it is cut, and a `Field` has the menu and the keys of a text.
#[test]
fn texts_and_fields_are_ours() {
    let mut faults = Vec::new();
    for (file, f) in &ui().files {
        for e in of(f, SyntaxKind::Element) {
            let part = component(&e).map(|c| name(&c)).unwrap_or_default();
            match base(&e).as_str() {
                // One that is not shown measures a text.
                "Text" | "StyledText" if part != "Label" && !has(&e, "visible") => faults.push(format!("{file}:{}: a Text in {part} instead of a Label", line(&e))),
                // One that can only be read is there to be copied from. The text of several lines has the name "area".
                "TextInput" if part != "Field" && !has(&e, "read-only") && e.parent().is_none_or(|p| name(&p) != "area") => faults.push(format!("{file}:{}: a TextInput in {part} instead of a Field", line(&e))),
                "Timer" if !TIMERS.iter().any(|(c, _)| *c == part) => faults.push(format!("{file}:{}: a Timer in {part}, the program works with events", line(&e))),
                _ => {}
            }
        }
    }
    report("Texts", faults);
}

#[test]
fn colours_come_from_the_theme() {
    let mut faults = Vec::new();
    for (file, f) in ui().files.iter().filter(|(n, _)| n != "theme.slint") {
        for n in f.descendants() {
            for t in n.children_with_tokens().filter_map(|t| t.into_token()).filter(|t| t.kind() == SyntaxKind::ColorLiteral) {
                faults.push(format!("{file}:{}: {}", line(&n), t.text()));
            }
        }
    }
    report("Colours outside of theme.slint", faults);
}

/// A button without a text says in its tip what it does.
#[test]
fn icons_say_what_they_do() {
    let mut faults = Vec::new();
    let mut count = 0;
    for (file, f) in &ui().files {
        for e in of(f, SyntaxKind::Element) {
            let icon = match base(&e).as_str() {
                "Button" => "icon",
                "LineButton" => "sign",
                _ => continue,
            };
            count += 1;
            if has(&e, icon) && !has(&e, "text") && !has(&e, "tip") && !has(&e, "label") {
                faults.push(format!("{file}:{}: {} without a tip", line(&e), base(&e)));
            }
        }
    }
    assert!(count > 5, "only {count} buttons");
    report("Icons", faults);
}
