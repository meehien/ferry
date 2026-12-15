//! The customisable toolbar (header bar), after ForkLift's macOS toolbar:
//! items in three zones (left, centre, right), shown as icons or icons and
//! labels, arranged by drag and drop in "Customize Toolbar…" or from the
//! toolbar's right-click menu. Buttons trigger window actions (`win.*`), so a
//! rebuilt toolbar needs no rewiring. The main menu always stays at the far
//! right, so settings can never be lost.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::settings::{self, Change, ToolbarLayout, ToolbarStyle, Zone};

#[derive(Clone, Copy)]
pub enum Kind {
    Action(&'static str),
    Toggle(&'static str),
    BackForward,
    Views,
    Favorites,
    Search,
    Space,
    Separator,
}

pub struct Item {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub tooltip: &'static str,
    pub kind: Kind,
    /// Labelled in the default style ("Icons, Labels on Actions").
    pub action_label: bool,
}

impl Item {
    fn repeatable(&self) -> bool {
        matches!(self.kind, Kind::Space | Kind::Separator)
    }
}

const fn item(id: &'static str, label: &'static str, icon: &'static str, tooltip: &'static str, kind: Kind, action_label: bool) -> Item {
    Item { id, label, icon, tooltip, kind, action_label }
}

pub const ITEMS: &[Item] = &[
    item("sidebar", "Sidebar", "sidebar-show-symbolic", "Show sidebar (F9)", Kind::Toggle("show-sidebar"), false),
    item("back-forward", "Back/Forward", "go-previous-symbolic", "Back and forward", Kind::BackForward, false),
    item("up", "Enclosing Folder", "go-up-symbolic", "Go to the enclosing folder (Alt+Up)", Kind::Action("go-up"), false),
    item("views", "View", "view-list-symbolic", "List, icons or columns", Kind::Views, false),
    item("search", "Search", "system-search-symbolic", "Search or jump to (Ctrl+P)", Kind::Search, false),
    item("favorites", "Favorites", "starred-symbolic", "Favorites", Kind::Favorites, true),
    item("connect", "Connect", "network-server-symbolic", "Connect to a server (Ctrl+K)", Kind::Action("connect"), true),
    item("disconnect", "Disconnect", "media-eject-symbolic", "Disconnect this tab's server", Kind::Action("disconnect"), true),
    item("terminal", "Terminal", "utilities-terminal-symbolic", "Open a terminal here, already logged in (Ctrl+Alt+T)", Kind::Action("terminal"), true),
    item("edit", "Edit", "document-edit-symbolic", "Edit in your editor; saves are uploaded automatically", Kind::Action("edit"), true),
    item("vscode", "VS Code", "shellship-code-symbolic", "Open this folder in VS Code (Remote-SSH on servers)", Kind::Action("open-vscode"), true),
    item("sync", "Sync", "shellship-sync-symbolic", "Compare and sync the two panes", Kind::Action("sync"), true),
    item("copy", "Copy", "edit-copy-symbolic", "Copy the selection to the other pane (F5)", Kind::Action("copy-to-other"), true),
    item("move", "Move", "edit-cut-symbolic", "Move the selection to the other pane (F6)", Kind::Action("move-to-other"), true),
    item("new-folder", "New Folder", "folder-new-symbolic", "New folder (F7)", Kind::Action("new-folder"), false),
    item("delete", "Delete", "user-trash-symbolic", "Delete the selection (F8)", Kind::Action("delete"), false),
    item("info", "Get Info", "document-properties-symbolic", "Size, permissions and owner (Ctrl+I)", Kind::Action("get-info"), false),
    item("hidden", "Hidden Files", "view-reveal-symbolic", "Show hidden files (Ctrl+H)", Kind::Toggle("show-hidden"), false),
    item("sync-browsing", "Sync Browsing", "insert-link-symbolic", "Sync Browsing: enter folders in both panes at once", Kind::Toggle("sync-browsing"), false),
    item("reload", "Reload", "view-refresh-symbolic", "Reload (Ctrl+R)", Kind::Action("reload"), false),
    item("new-tab", "New Tab", "tab-new-symbolic", "New tab (Ctrl+T)", Kind::Action("new-tab"), false),
    item("transfers", "Transfers", "shellship-activities-symbolic", "Transfers (Ctrl+Shift+T)", Kind::Toggle("show-transfers"), false),
    item("keys", "SSH Keys", "shellship-key-symbolic", "SSH keys and known hosts (Ctrl+Shift+K)", Kind::Action("ssh-keys"), false),
    item("preferences", "Settings", "emblem-system-symbolic", "Settings (Ctrl+,)", Kind::Action("preferences"), false),
    item("space", "Space", "", "Fixed space", Kind::Space, false),
    item("separator", "Separator", "", "Separator line", Kind::Separator, false),
];

pub fn find(id: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.id == id)
}

// ---- building the header bar ---------------------------------------------

fn shows_label(item: &Item, style: ToolbarStyle) -> bool {
    match style {
        ToolbarStyle::IconsOnly => false,
        ToolbarStyle::IconsAndLabels => true,
        ToolbarStyle::ActionLabels => item.action_label,
    }
}

fn content(icon: &str, label: &str) -> adw::ButtonContent {
    adw::ButtonContent::builder().icon_name(icon).label(label).build()
}

fn build_item(item: &Item, style: ToolbarStyle) -> gtk::Widget {
    let labelled = shows_label(item, style);
    match item.kind {
        Kind::Action(action) => {
            let b = gtk::Button::builder().action_name(format!("win.{action}")).tooltip_text(item.tooltip).css_classes(["flat"]).build();
            if labelled {
                b.set_child(Some(&content(item.icon, item.label)));
                b.add_css_class("shellship-action");
            } else {
                b.set_icon_name(item.icon);
            }
            b.upcast()
        }
        Kind::Toggle(action) => {
            let b = gtk::ToggleButton::builder().action_name(format!("win.{action}")).tooltip_text(item.tooltip).css_classes(["flat"]).build();
            if labelled {
                b.set_child(Some(&content(item.icon, item.label)));
                b.add_css_class("shellship-action");
            } else {
                b.set_icon_name(item.icon);
            }
            b.upcast()
        }
        Kind::BackForward => {
            let nav = gtk::Box::builder().css_classes(["linked"]).build();
            nav.append(&gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Back (Alt+Left)").action_name("win.back").build());
            nav.append(&gtk::Button::builder().icon_name("go-next-symbolic").tooltip_text("Forward (Alt+Right)").action_name("win.forward").build());
            nav.upcast()
        }
        Kind::Views => {
            let views = gtk::Box::builder().css_classes(["linked"]).build();
            for (icon, tip, target) in [
                ("view-list-symbolic", "List (Ctrl+1)", "list"),
                ("view-grid-symbolic", "Icons (Ctrl+2)", "icons"),
                ("shellship-view-columns-symbolic", "Columns (Ctrl+3)", "columns"),
            ] {
                let b = gtk::ToggleButton::builder().icon_name(icon).tooltip_text(tip).action_name("win.view-mode").build();
                b.set_action_target_value(Some(&target.to_variant()));
                views.append(&b);
            }
            views.upcast()
        }
        Kind::Favorites => crate::favorites::button(labelled).upcast(),
        Kind::Search => {
            let e = gtk::SearchEntry::builder().placeholder_text("Search or jump to…  (Ctrl+P)").max_width_chars(48).css_classes(["shellship-search"]).build();
            // Typing here opens Quick Open with what was typed.
            e.connect_search_changed(|e| {
                let text = e.text().to_string();
                if !text.is_empty() {
                    e.set_text("");
                    let _ = e.activate_action("win.quick-open-with", Some(&text.to_variant()));
                }
            });
            e.set_search_delay(0);
            e.upcast()
        }
        Kind::Space => gtk::Box::builder().css_classes(["shellship-space"]).build().upcast(),
        Kind::Separator => gtk::Separator::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-separator"]).build().upcast(),
    }
}

fn zone_box(ids: &[String], style: ToolbarStyle) -> gtk::Box {
    let b = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).css_classes(["shellship-zone"]).build();
    for id in ids {
        if let Some(item) = find(id) {
            b.append(&build_item(item, style));
        }
    }
    b
}

/// The header bar for a layout. Window controls are untouched: their side and
/// order come from the desktop's gtk-decoration-layout.
pub fn header(layout: &ToolbarLayout) -> adw::HeaderBar {
    let header = adw::HeaderBar::new();
    header.pack_start(&zone_box(&layout.start, layout.style));
    header.pack_end(&main_menu());
    header.pack_end(&zone_box(&layout.end, layout.style));
    if !layout.center.is_empty() {
        header.set_title_widget(Some(&zone_box(&layout.center, layout.style)));
    }

    // Right-click: label style and Customize Toolbar…, as on macOS.
    // Capture phase and claimed, so the title bar's own window menu does not open instead.
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).propagation_phase(gtk::PropagationPhase::Capture).build();
    click.connect_pressed(|gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let Some(header) = gesture.widget() else { return };
        let popover = gtk::PopoverMenu::from_model(Some(&context_menu()));
        popover.set_parent(&header);
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    });
    header.add_controller(click);
    header
}

fn context_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let styles = gio::Menu::new();
    for s in ToolbarStyle::ALL {
        styles.append(Some(s.label()), Some(&format!("win.toolbar-style::{}", s.id())));
    }
    menu.append_section(None, &styles);
    let custom = gio::Menu::new();
    custom.append(Some("Customize Toolbar…"), Some("win.customize-toolbar"));
    menu.append_section(None, &custom);
    menu
}

fn main_menu() -> gtk::MenuButton {
    let menu = gio::Menu::new();
    let a = gio::Menu::new();
    a.append(Some("New Tab"), Some("win.new-tab"));
    a.append(Some("Connect to Server…"), Some("win.connect"));
    a.append(Some("Quick Open…"), Some("win.quick-open"));
    a.append(Some("Select by Pattern…"), Some("win.quick-select"));
    a.append(Some("Workspaces…"), Some("win.workspaces"));
    a.append(Some("Compare and Sync…"), Some("win.sync"));
    a.append(Some("Show Hidden Files"), Some("win.show-hidden"));
    menu.append_section(None, &a);
    let b = gio::Menu::new();
    b.append(Some("SSH Keys"), Some("win.ssh-keys"));
    b.append(Some("Install SSH Key on This Server…"), Some("win.install-key"));
    b.append(Some("File Name Encoding…"), Some("win.server-encoding"));
    b.append(Some("Settings"), Some("win.preferences"));
    b.append(Some("Customize Toolbar…"), Some("win.customize-toolbar"));
    menu.append_section(None, &b);
    let c = gio::Menu::new();
    c.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
    c.append(Some("About ShellShip"), Some("win.about"));
    menu.append_section(None, &c);
    gtk::MenuButton::builder().icon_name("open-menu-symbolic").tooltip_text("Main menu").menu_model(&menu).css_classes(["flat"]).primary(true).build()
}

/// Put the toolbar on `view` and keep it current: rebuilt when the toolbar
/// settings change, and without labels while the window is narrower than the
/// labelled toolbar (a breakpoint at the labelled toolbar's natural width), so
/// a long toolbar never forces the window wider than the screen.
pub fn install(window: &adw::ApplicationWindow, view: &adw::ToolbarView) {
    struct State {
        view: glib::WeakRef<adw::ToolbarView>,
        current: std::cell::RefCell<Option<adw::HeaderBar>>,
        compact: std::cell::Cell<bool>,
        breakpoint: adw::Breakpoint,
    }
    fn rebuild(st: &Rc<State>) {
        let Some(view) = st.view.upgrade() else { return };
        let mut layout = settings::get().toolbar;
        let labelled = layout.style != ToolbarStyle::IconsOnly;
        if st.compact.get() {
            layout.style = ToolbarStyle::IconsOnly;
        }
        let new = header(&layout);
        if let Some(old) = st.current.borrow_mut().take() {
            view.remove(&old);
        }
        view.add_top_bar(&new);
        *st.current.borrow_mut() = Some(new.clone());
        if !st.compact.get() {
            // Measure once styled, then move the breakpoint to the labelled
            // toolbar's minimum width (the search field shrinks first).
            let st = st.clone();
            glib::idle_add_local_once(move || {
                let width = if labelled { new.measure(gtk::Orientation::Horizontal, -1).0 } else { 0 };
                st.breakpoint.set_condition(Some(&adw::BreakpointCondition::new_length(
                    adw::BreakpointConditionLengthType::MaxWidth,
                    (width - 1).max(1) as f64,
                    adw::LengthUnit::Px,
                )));
            });
        }
    }

    let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 1.0, adw::LengthUnit::Px));
    let st = Rc::new(State { view: view.downgrade(), current: Default::default(), compact: Default::default(), breakpoint: breakpoint.clone() });
    let s = st.clone();
    breakpoint.connect_apply(move |_| {
        s.compact.set(true);
        rebuild(&s);
    });
    let s = st.clone();
    breakpoint.connect_unapply(move |_| {
        s.compact.set(false);
        rebuild(&s);
    });
    window.add_breakpoint(breakpoint);
    rebuild(&st);
    settings::listen(move |change| {
        if st.view.upgrade().is_none() {
            return false;
        }
        if change == Change::Toolbar {
            rebuild(&st);
        }
        true
    });
}

// ---- customize dialog -----------------------------------------------------

/// A preview of an item as the customize dialog shows it: icon(s) above the label.
fn preview(item: &Item) -> gtk::Widget {
    let icon = |name: &str| gtk::Image::builder().icon_name(name).pixel_size(16).build();
    let w: gtk::Widget = match item.kind {
        Kind::Search => {
            let b = gtk::Box::builder().spacing(4).css_classes(["shellship-tb-search-chip"]).halign(gtk::Align::Center).build();
            b.append(&icon("system-search-symbolic").tap(|i| i.set_margin_start(6)));
            b.upcast()
        }
        Kind::Space => gtk::Box::builder().css_classes(["shellship-tb-space-chip"]).halign(gtk::Align::Center).build().upcast(),
        Kind::Separator => gtk::Box::builder().css_classes(["shellship-tb-separator-chip"]).halign(gtk::Align::Center).build().upcast(),
        Kind::BackForward => {
            let b = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
            b.append(&icon("go-previous-symbolic"));
            b.append(&icon("go-next-symbolic"));
            b.upcast()
        }
        Kind::Views => {
            let b = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
            for i in ["view-list-symbolic", "view-grid-symbolic", "shellship-view-columns-symbolic"] {
                b.append(&icon(i));
            }
            b.upcast()
        }
        _ => icon(item.icon).upcast(),
    };
    w.set_size_request(-1, 24);
    w.set_valign(gtk::Align::Center);
    w
}

trait Tap: Sized {
    fn tap(self, f: impl FnOnce(&Self)) -> Self {
        f(&self);
        self
    }
}
impl<T> Tap for T {}

/// Drag payloads: "tb:<zone>:<index>" for a toolbar chip, "add:<id>" for a palette item.
enum Payload {
    Placed(Zone, usize),
    New(&'static str),
}

fn parse_payload(s: &str) -> Option<Payload> {
    if let Some(rest) = s.strip_prefix("tb:") {
        let (z, i) = rest.split_once(':')?;
        return Some(Payload::Placed(Zone::parse(z)?, i.parse().ok()?));
    }
    s.strip_prefix("add:").and_then(find).map(|i| Payload::New(i.id))
}

/// Apply a drop of `payload` at `index` in `zone` (or removal when `zone` is None).
fn apply_drop(layout: &mut ToolbarLayout, payload: Payload, target: Option<(Zone, usize)>) {
    let (id, mut index) = match payload {
        Payload::Placed(z, i) => {
            if i >= layout.zone(z).len() {
                return;
            }
            let id = layout.zone_mut(z).remove(i);
            // Moving right within the same zone: the removal shifted the target.
            let index = match target {
                Some((tz, ti)) if tz == z && ti > i => ti - 1,
                Some((_, ti)) => ti,
                None => return,
            };
            (id, index)
        }
        Payload::New(id) => {
            let Some((_, ti)) = target else { return };
            let mut ti = ti;
            if !find(id).is_some_and(|i| i.repeatable()) {
                // A single-instance item that is already there moves instead.
                for z in Zone::ALL {
                    if let Some(pos) = layout.zone(z).iter().position(|x| x == id) {
                        layout.zone_mut(z).remove(pos);
                        if Some(z) == target.map(|t| t.0) && pos < ti {
                            ti -= 1;
                        }
                    }
                }
            }
            (id.to_string(), ti)
        }
    };
    let (zone, _) = target.expect("checked above");
    let list = layout.zone_mut(zone);
    index = index.min(list.len());
    list.insert(index, id);
}

fn update_later(f: impl FnOnce(&mut ToolbarLayout) + 'static) {
    // Deferred: the drop and click handlers belong to widgets that the update rebuilds.
    glib::idle_add_local_once(move || settings::update(Change::Toolbar, |s| f(&mut s.toolbar)));
}

/// Index in `zone` for a drop at x: before the first child whose centre is right of x.
fn drop_index(zone: &gtk::Box, x: f64) -> usize {
    let mut i = 0;
    let mut child = zone.first_child();
    while let Some(c) = child {
        if let Some(b) = c.compute_bounds(zone)
            && x < (b.x() + b.width() / 2.0) as f64
        {
            return i;
        }
        i += 1;
        child = c.next_sibling();
    }
    i
}

fn drop_target<F: Fn(&str, f64) + 'static>(widget: &impl IsA<gtk::Widget>, on_drop: F) {
    let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE | gdk::DragAction::COPY);
    let w = widget.as_ref().clone();
    target.connect_enter(move |_, _, _| {
        w.add_css_class("drop-hover");
        gdk::DragAction::MOVE
    });
    let w = widget.as_ref().clone();
    target.connect_leave(move |_| w.remove_css_class("drop-hover"));
    let w = widget.as_ref().clone();
    target.connect_drop(move |_, value, x, _| {
        w.remove_css_class("drop-hover");
        match value.get::<String>() {
            Ok(s) => {
                on_drop(&s, x);
                true
            }
            Err(_) => false,
        }
    });
    widget.as_ref().add_controller(target);
}

fn drag_source(widget: &impl IsA<gtk::Widget>, payload: String) {
    let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE | gdk::DragAction::COPY).build();
    source.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&payload.to_value())));
    let w = widget.as_ref().clone();
    source.connect_drag_begin(move |src, _| {
        src.set_icon(Some(&gtk::WidgetPaintable::new(Some(&w))), 20, 16);
    });
    widget.as_ref().add_controller(source);
}

fn chip(item: &'static Item, zone: Zone, index: usize) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).css_classes(["shellship-tb-chip"]).valign(gtk::Align::Center).tooltip_text(item.label).build();
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&preview(item)));
    let remove = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove from the toolbar").halign(gtk::Align::End).valign(gtk::Align::Start).css_classes(["shellship-tb-remove", "flat"]).build();
    if let Some(img) = remove.child().and_downcast::<gtk::Image>() {
        img.set_pixel_size(10);
    }
    remove.connect_clicked(move |_| {
        update_later(move |t| {
            if index < t.zone(zone).len() {
                t.zone_mut(zone).remove(index);
            }
        })
    });
    overlay.add_overlay(&remove);
    b.append(&overlay);
    b.append(&gtk::Label::builder().label(item.label).build());
    drag_source(&b, format!("tb:{}:{index}", zone.id()));
    b.upcast()
}

fn palette_item(item: &'static Item, used: bool) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(5).css_classes(["shellship-tb-item"]).tooltip_text(item.tooltip).build();
    if used {
        b.add_css_class("used");
    }
    b.append(&preview(item));
    b.append(&gtk::Label::builder().label(item.label).justify(gtk::Justification::Center).wrap(true).max_width_chars(12).build());
    drag_source(&b, format!("add:{}", item.id));
    b.upcast()
}

fn clear(b: &impl IsA<gtk::Widget>) {
    while let Some(c) = b.as_ref().first_child() {
        c.unparent();
    }
}

fn fill(zones: &[(Zone, gtk::Box)], palette: &gtk::FlowBox, style: &gtk::DropDown) {
    let s = settings::get();
    for (zone, b) in zones {
        clear(b);
        for (i, id) in s.toolbar.zone(*zone).iter().enumerate() {
            if let Some(item) = find(id) {
                b.append(&chip(item, *zone, i));
            }
        }
        if s.toolbar.zone(*zone).is_empty() {
            b.append(&gtk::Label::builder().label("Drop items here").css_classes(["dim-label"]).hexpand(true).build());
        }
    }
    palette.remove_all();
    for item in ITEMS {
        let used = !item.repeatable() && s.toolbar.contains(item.id);
        palette.append(&palette_item(item, used));
    }
    let want = ToolbarStyle::ALL.iter().position(|x| *x == s.toolbar.style).unwrap_or(0) as u32;
    if style.selected() != want {
        style.set_selected(want);
    }
}

/// "Customize Toolbar…": drag items from the palette into the toolbar, around
/// in it, or back out; the real toolbar updates as you go.
pub fn customize_dialog() -> adw::Dialog {
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(14).margin_top(6).margin_bottom(18).margin_start(18).margin_end(18).build();
    content.append(
        &gtk::Label::builder()
            .label("Drag items into the toolbar, drag them to rearrange them, or drag them back down to remove them. Click an item below to add it on the right.")
            .wrap(true)
            .xalign(0.0)
            .css_classes(["dim-label"])
            .build(),
    );

    // Toolbar preview: three zones as in the real header bar.
    let preview_row = gtk::Box::builder().spacing(10).css_classes(["shellship-tb-preview"]).build();
    let mut zones = Vec::new();
    for (zone, title, expand) in [(Zone::Start, "LEFT", true), (Zone::Center, "CENTRE", false), (Zone::End, "RIGHT", true)] {
        let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).hexpand(expand).build();
        col.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["shellship-tb-zone-title"]).build());
        let b = gtk::Box::builder().spacing(4).css_classes(["shellship-tb-zone"]).build();
        if zone == Zone::End {
            b.set_halign(gtk::Align::Fill);
        }
        let target = b.clone();
        drop_target(&b, move |payload, x| {
            let Some(p) = parse_payload(payload) else { return };
            let index = drop_index(&target, x);
            update_later(move |t| apply_drop(t, p, Some((zone, index))));
        });
        col.append(&b);
        preview_row.append(&col);
        zones.push((zone, b));
    }
    let menu_hint = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    menu_hint.append(&gtk::Label::builder().label(" ").css_classes(["shellship-tb-zone-title"]).build());
    menu_hint.append(&gtk::Image::builder().icon_name("open-menu-symbolic").tooltip_text("The main menu always stays here").valign(gtk::Align::Center).vexpand(true).css_classes(["dim-label"]).build());
    preview_row.append(&menu_hint);
    content.append(&preview_row);

    content.append(&gtk::Label::builder().label("AVAILABLE ITEMS").xalign(0.0).css_classes(["shellship-tb-zone-title"]).margin_top(4).build());
    let palette = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).max_children_per_line(8).min_children_per_line(4).row_spacing(2).column_spacing(2).activate_on_single_click(true).css_classes(["shellship-tb-palette"]).build();
    palette.connect_child_activated(|_, child| {
        // The palette lists ITEMS in order.
        if let Some(id) = usize::try_from(child.index()).ok().and_then(|i| ITEMS.get(i)).map(|i| i.id) {
            update_later(move |t| {
                if !t.contains(id) || find(id).is_some_and(|i| i.repeatable()) {
                    let n = t.end.len();
                    apply_drop(t, Payload::New(id), Some((Zone::End, n)));
                }
            });
        }
    });
    drop_target(&palette, |payload, _| {
        if let Some(Payload::Placed(z, i)) = parse_payload(payload) {
            update_later(move |t| {
                if i < t.zone(z).len() {
                    t.zone_mut(z).remove(i);
                }
            });
        }
    });
    content.append(&palette);

    let bottom = gtk::Box::builder().spacing(10).margin_top(4).build();
    bottom.append(&gtk::Label::builder().label("Show").build());
    let names: Vec<&str> = ToolbarStyle::ALL.iter().map(|s| s.label()).collect();
    let style = gtk::DropDown::from_strings(&names);
    style.connect_selected_notify(|d| {
        let want = ToolbarStyle::ALL[d.selected() as usize];
        if settings::get().toolbar.style != want {
            settings::update(Change::Toolbar, |s| s.toolbar.style = want);
        }
    });
    bottom.append(&style);
    bottom.append(&gtk::Box::builder().hexpand(true).build());
    let reset = gtk::Button::builder().label("Restore Defaults").build();
    reset.connect_clicked(|_| update_later(|t| *t = ToolbarLayout::default()));
    bottom.append(&reset);
    content.append(&bottom);

    let zones: Rc<Vec<(Zone, gtk::Box)>> = Rc::new(zones);
    fill(&zones, &palette, &style);
    let (pw, sw) = (palette.downgrade(), style.downgrade());
    let zw = Rc::downgrade(&zones);
    settings::listen(move |change| {
        let (Some(p), Some(s), Some(z)) = (pw.upgrade(), sw.upgrade(), zw.upgrade()) else { return false };
        if change == Change::Toolbar {
            fill(&z, &p, &s);
        }
        true
    });

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder().title("Customize Toolbar").content_width(980).child(&view).build();
    // Keep the zone list alive exactly as long as the dialog.
    dialog.connect_closed(move |_| drop(zones.clone()));
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> ToolbarLayout {
        ToolbarLayout::default()
    }

    #[test]
    fn items_are_unique_and_defaults_known() {
        let mut ids: Vec<_> = ITEMS.iter().map(|i| i.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ITEMS.len());
        let l = layout();
        for z in Zone::ALL {
            for id in l.zone(z) {
                assert!(find(id).is_some(), "{id}");
            }
        }
    }

    #[test]
    fn move_within_zone() {
        let mut l = layout(); // end: favorites connect terminal edit vscode sync
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), Some((Zone::End, 3)));
        assert_eq!(l.end, ["connect", "terminal", "favorites", "edit", "vscode", "sync"]);
        apply_drop(&mut l, Payload::Placed(Zone::End, 4), Some((Zone::End, 0)));
        assert_eq!(l.end, ["vscode", "connect", "terminal", "favorites", "edit", "sync"]);
    }

    #[test]
    fn move_between_zones_and_add() {
        let mut l = layout();
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), Some((Zone::Start, 0)));
        assert_eq!(l.start[0], "favorites");
        assert!(!l.end.contains(&"favorites".to_string()));
        // Adding an item that is already present moves it.
        apply_drop(&mut l, Payload::New("favorites"), Some((Zone::End, 99)));
        assert_eq!(l.end.last().unwrap(), "favorites");
        assert!(!l.start.contains(&"favorites".to_string()));
        // Spaces repeat.
        apply_drop(&mut l, Payload::New("space"), Some((Zone::End, 0)));
        apply_drop(&mut l, Payload::New("space"), Some((Zone::End, 0)));
        assert_eq!(l.end.iter().filter(|i| *i == "space").count(), 2);
        // Removal.
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), None);
        assert_eq!(l.end.iter().filter(|i| *i == "space").count(), 1);
    }

    #[test]
    fn payloads() {
        assert!(matches!(parse_payload("tb:end:2"), Some(Payload::Placed(Zone::End, 2))));
        assert!(matches!(parse_payload("add:sync"), Some(Payload::New("sync"))));
        assert!(parse_payload("add:nope").is_none());
        assert!(parse_payload("tb:middle:1").is_none());
    }
}
