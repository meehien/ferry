//! The customisable toolbar (header bar), after ForkLift's macOS toolbar:
//! items in three zones (left, centre, right), shown as icons or icons and
//! labels, arranged by drag and drop in "Customize Toolbar…" or from the
//! toolbar's right-click menu. Buttons trigger window actions (`win.*`), so a
//! rebuilt toolbar needs no rewiring. The main menu always stays at the far
//! right, so settings can never be lost.

use std::borrow::Cow;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use shellship_model::commands::{self, List};

use crate::settings::{self, Change, ToolbarLayout, ToolbarStyle, Zone};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Action(&'static str),
    /// One of the user's commands; the item's id says which.
    Command,
    Toggle(&'static str),
    BackForward,
    Views,
    Favorites,
    Search,
    Space,
    FlexSpace,
    Separator,
}

#[derive(Clone)]
pub struct Item {
    pub id: Cow<'static, str>,
    pub label: Cow<'static, str>,
    pub icon: &'static str,
    pub tooltip: Cow<'static, str>,
    pub kind: Kind,
    /// Labelled in the default style ("Icons, Labels on Actions").
    pub action_label: bool,
}

impl Item {
    fn repeatable(&self) -> bool {
        shellship_model::toolbar::repeatable(&self.id)
    }
}

const fn item(id: &'static str, label: &'static str, icon: &'static str, tooltip: &'static str, kind: Kind, action_label: bool) -> Item {
    Item { id: Cow::Borrowed(id), label: Cow::Borrowed(label), icon, tooltip: Cow::Borrowed(tooltip), kind, action_label }
}

pub static ITEMS: &[Item] = &[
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
    item("mark-differences", "Differences", "view-dual-symbolic", "Mark what differs between the panes (Ctrl+Shift+M)", Kind::Toggle("mark-differences"), false),
    item("swap-panes", "Swap Panes", "object-flip-horizontal-symbolic", "Swap the panes (Ctrl+U)", Kind::Action("swap-panes"), false),
    item("filter", "Filter", "edit-find-symbolic", "Show only names with a text (Ctrl+Shift+F)", Kind::Action("filter"), false),
    item("reload", "Reload", "view-refresh-symbolic", "Reload (Ctrl+R)", Kind::Action("reload"), false),
    item("new-tab", "New Tab", "tab-new-symbolic", "New tab (Ctrl+T)", Kind::Action("new-tab"), false),
    item("transfers", "Transfers", "shellship-activities-symbolic", "Transfers (Ctrl+Shift+T)", Kind::Toggle("show-transfers"), false),
    item("keys", "SSH Keys", "shellship-key-symbolic", "SSH keys and known hosts (Ctrl+Shift+K)", Kind::Action("ssh-keys"), false),
    item("preferences", "Settings", "emblem-system-symbolic", "Settings (Ctrl+,)", Kind::Action("preferences"), false),
    item("space", "Space", "", "Fixed space", Kind::Space, false),
    item("flex-space", "Flexible Space", "", "Space that takes up the free width", Kind::FlexSpace, false),
    item("separator", "Separator", "", "Separator line", Kind::Separator, false),
];

pub fn find(id: &str) -> Option<Item> {
    ITEMS.iter().find(|i| i.id == id).cloned().or_else(|| commands::from_toolbar(id).map(command))
}

/// The button of one of the user's commands.
fn command(e: commands::Entry) -> Item {
    let tooltip = if e.shortcut.is_empty() { e.line } else { format!("{} ({})", e.line, e.shortcut) };
    Item { id: commands::toolbar_id(&e.id).into(), label: e.title.into(), icon: "system-run-symbolic", tooltip: tooltip.into(), kind: Kind::Command, action_label: true }
}

/// What Customize Toolbar offers: ShellShip's items, then the user's commands.
fn palette() -> Vec<Item> {
    ITEMS.iter().cloned().chain(commands::all(List::Commands).into_iter().map(command)).collect()
}

// ---- building the header bar ---------------------------------------------

/// A labelled button's content in `style`: text beside the icon, under it, or alone.
fn content(icon: &str, label: &str, style: ToolbarStyle) -> gtk::Widget {
    match style {
        ToolbarStyle::TextOnly => gtk::Label::new(Some(label)).upcast(),
        ToolbarStyle::TextUnderIcons => {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(1).build();
            b.append(&gtk::Image::from_icon_name(icon));
            b.append(&gtk::Label::builder().label(label).css_classes(["caption"]).build());
            b.upcast()
        }
        _ => adw::ButtonContent::builder().icon_name(icon).label(label).build().upcast(),
    }
}

fn build_item(item: &Item, layout: &ToolbarLayout) -> gtk::Widget {
    let w = build_widget(item, layout);
    // Found again by the right-click menu (Show Text on this item).
    w.set_widget_name(&format!("tb-{}", item.id));
    w
}

fn build_widget(item: &Item, layout: &ToolbarLayout) -> gtk::Widget {
    let labelled = layout.shows_label(&item.id, item.action_label);
    let style = layout.style;
    let content = |icon: &str, label: &str| content(icon, label, style);
    match item.kind {
        Kind::Action(action) => {
            let b = gtk::Button::builder().action_name(format!("win.{action}")).tooltip_text(&*item.tooltip).css_classes(["flat"]).build();
            if labelled {
                b.set_child(Some(&content(item.icon, &item.label)));
                b.add_css_class("shellship-action");
            } else {
                b.set_icon_name(item.icon);
            }
            b.upcast()
        }
        Kind::Command => {
            let b = gtk::Button::builder().action_name("win.run-command").tooltip_text(&*item.tooltip).css_classes(["flat"]).build();
            b.set_action_target_value(item.id.strip_prefix("command:").map(|id| id.to_variant()).as_ref());
            if labelled {
                b.set_child(Some(&content(item.icon, &item.label)));
                b.add_css_class("shellship-action");
            } else {
                b.set_icon_name(item.icon);
            }
            b.upcast()
        }
        Kind::Toggle(action) => {
            let b = gtk::ToggleButton::builder().action_name(format!("win.{action}")).tooltip_text(&*item.tooltip).css_classes(["flat"]).build();
            if labelled {
                b.set_child(Some(&content(item.icon, &item.label)));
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
        Kind::Favorites => {
            let b = crate::favorites::button(labelled);
            if labelled {
                b.set_child(Some(&content("starred-symbolic", "Favorites")));
            }
            b.upcast()
        }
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
        Kind::FlexSpace => gtk::Box::builder().css_classes(["shellship-space"]).hexpand(true).build().upcast(),
        Kind::Separator => gtk::Separator::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-separator"]).build().upcast(),
    }
}

fn zone_box(ids: &[String], layout: &ToolbarLayout) -> gtk::Box {
    let b = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).css_classes(["shellship-zone"]).build();
    for id in ids {
        if let Some(item) = find(id) {
            b.append(&build_item(&item, layout));
        }
    }
    b
}

/// The header bar for a layout. Window controls are untouched: their side and
/// order come from the desktop's gtk-decoration-layout.
pub fn header(layout: &ToolbarLayout) -> adw::HeaderBar {
    let header = adw::HeaderBar::new();
    header.pack_start(&zone_box(&layout.start, layout));
    header.pack_end(&main_menu());
    header.pack_end(&zone_box(&layout.end, layout));
    if !layout.center.is_empty() {
        header.set_title_widget(Some(&zone_box(&layout.center, layout)));
    }

    // Right-click: label style and Customize Toolbar…, as on macOS.
    // Capture phase and claimed, so the title bar's own window menu does not open instead.
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).propagation_phase(gtk::PropagationPhase::Capture).build();
    click.connect_pressed(|gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let Some(header) = gesture.widget() else { return };
        // The item under the pointer, if any (its widget is named "tb-<id>").
        let mut under = header.pick(x, y, gtk::PickFlags::DEFAULT);
        let mut item = None;
        while let Some(w) = under {
            if let Some(found) = w.widget_name().strip_prefix("tb-").and_then(find) {
                item = Some(found);
                break;
            }
            under = w.parent();
        }
        crate::menus::popup_at(&header, &context_menu(item.as_ref()), x, y);
    });
    header.add_controller(click);
    // tb.item-label(id): show or hide that item's label, whatever the style says.
    let group = gio::SimpleActionGroup::new();
    let label = gio::SimpleAction::new("item-label", Some(glib::VariantTy::STRING));
    label.connect_activate(|_, id| {
        let Some(id) = id.and_then(|v| v.get::<String>()) else { return };
        let Some(item) = find(&id) else { return };
        update_later(move |t| {
            let shown = t.shows_label(&item.id, item.action_label);
            t.labels.insert(item.id.to_string(), !shown);
        });
    });
    group.add_action(&label);
    header.insert_action_group("tb", Some(&group));
    header
}

/// Items with a label to show or hide (not spaces, separators, the search field or button groups).
fn has_label(item: &Item) -> bool {
    matches!(item.kind, Kind::Action(_) | Kind::Command | Kind::Toggle(_) | Kind::Favorites)
}

fn context_menu(item: Option<&Item>) -> gio::Menu {
    let menu = gio::Menu::new();
    if let Some(item) = item.filter(|i| has_label(i)) {
        let shown = settings::get().toolbar.shows_label(&item.id, item.action_label);
        let one = gio::Menu::new();
        let text = if shown { format!("Hide Text on “{}”", item.label) } else { format!("Show Text on “{}”", item.label) };
        one.append(Some(&text), Some(&format!("tb.item-label::{}", item.id)));
        menu.append_section(None, &one);
    }
    let styles = gio::Menu::new();
    for s in ToolbarStyle::ALL {
        styles.append(Some(s.label()), Some(&format!("win.toolbar-style::{}", s.id())));
    }
    menu.append_section(Some("Text Position"), &styles);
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
    a.append(Some("Invert Selection"), Some("win.select-invert"));
    a.append(Some("Workspaces…"), Some("win.workspaces"));
    a.append(Some("Compare and Sync…"), Some("win.sync"));
    menu.append_section(None, &a);
    crate::viewoptions::add_to(&menu);
    let panes = gio::Menu::new();
    let where_ = gio::Menu::new();
    for (id, label) in [("side", "Side by Side"), ("stacked", "One Above the Other"), ("one", "Only One")] {
        where_.append(Some(label), Some(&format!("win.panes::{id}")));
    }
    panes.append_section(None, &where_);
    let more = gio::Menu::new();
    more.append(Some("Swap"), Some("win.swap-panes"));
    more.append(Some("Mark Differences"), Some("win.mark-differences"));
    more.append(Some("Sync Browsing"), Some("win.sync-browsing"));
    panes.append_section(None, &more);
    let p = gio::Menu::new();
    p.append(Some("Filter Names"), Some("win.filter"));
    p.append_submenu(Some("Panes"), &panes);
    menu.append_section(None, &p);
    let b = gio::Menu::new();
    b.append(Some("SSH Keys"), Some("win.ssh-keys"));
    b.append(Some("Install SSH Key on This Server…"), Some("win.install-key"));
    b.append(Some("Connection Settings…"), Some("win.connection-settings"));
    b.append(Some("Server Information"), Some("win.server-information"));
    b.append(Some("Log"), Some("win.show-log"));
    b.append(Some("Settings"), Some("win.preferences"));
    b.append(Some("Customize Toolbar…"), Some("win.customize-toolbar"));
    menu.append_section(None, &b);
    let own = gio::Menu::new();
    own.append_submenu(Some("Commands"), &crate::commands::menu());
    menu.append_section(None, &own);
    let c = gio::Menu::new();
    c.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
    c.append(Some("About ShellShip"), Some("win.about"));
    menu.append_section(None, &c);
    // Submenus open beside it, as in the other menus.
    let popover = gtk::PopoverMenu::from_model_full(&menu, gtk::PopoverMenuFlags::NESTED);
    gtk::MenuButton::builder().icon_name("open-menu-symbolic").tooltip_text("Main menu").popover(&popover).css_classes(["flat"]).primary(true).build()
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
        let labelled = layout.style != ToolbarStyle::IconsOnly || layout.labels.values().any(|on| *on);
        if st.compact.get() {
            layout.style = ToolbarStyle::IconsOnly;
            layout.labels.clear();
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
        if matches!(change, Change::Toolbar | Change::Commands) {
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
        Kind::FlexSpace => {
            let b = gtk::Box::builder().css_classes(["shellship-tb-flex-chip"]).halign(gtk::Align::Center).build();
            b.append(&gtk::Label::builder().label("⟷").css_classes(["dim-label"]).hexpand(true).build());
            b.upcast()
        }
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

use shellship_model::toolbar::{apply_drop, Payload};

/// Drag payloads: "tb:<zone>:<index>" for a toolbar chip, "add:<id>" for a palette item.
fn parse_payload(s: &str) -> Option<Payload> {
    shellship_model::toolbar::parse_payload(s, |id| find(id).is_some())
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

fn chip(item: &Item, zone: Zone, index: usize) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).css_classes(["shellship-tb-chip"]).valign(gtk::Align::Center).tooltip_text(&*item.label).build();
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
    b.append(&gtk::Label::builder().label(&*item.label).build());
    drag_source(&b, format!("tb:{}:{index}", zone.id()));
    b.upcast()
}

fn palette_item(item: &Item, used: bool) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(5).css_classes(["shellship-tb-item"]).tooltip_text(&*item.tooltip).build();
    if used {
        b.add_css_class("used");
    }
    b.append(&preview(item));
    b.append(&gtk::Label::builder().label(&*item.label).justify(gtk::Justification::Center).wrap(true).max_width_chars(12).build());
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
                b.append(&chip(&item, *zone, i));
            }
        }
        if s.toolbar.zone(*zone).is_empty() {
            b.append(&gtk::Label::builder().label("Drop items here").css_classes(["dim-label"]).hexpand(true).build());
        }
    }
    palette.remove_all();
    for item in self::palette() {
        let used = !item.repeatable() && s.toolbar.contains(&item.id);
        palette.append(&palette_item(&item, used));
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
        if let Some(id) = usize::try_from(child.index()).ok().and_then(|i| self::palette().into_iter().nth(i)).map(|i| i.id) {
            update_later(move |t| {
                if !t.contains(&id) || find(&id).is_some_and(|i| i.repeatable()) {
                    let n = t.end.len();
                    apply_drop(t, Payload::New(id.to_string()), Some((Zone::End, n)));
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
        if matches!(change, Change::Toolbar | Change::Commands) {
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
        let mut ids: Vec<_> = ITEMS.iter().map(|i| i.id.clone()).collect();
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
}
