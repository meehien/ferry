//! The customisable toolbar (header bar), after ForkLift's macOS toolbar:
//! items in three zones (left, centre, right), shown as icons or icons and
//! labels, arranged by drag and drop in "Customize Toolbar…" or from the
//! toolbar's right-click menu. Buttons trigger window actions (`win.*`), so a
//! rebuilt toolbar needs no rewiring. The menus are always in one of the bars,
//! so settings can never be lost.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use shellship_model::actions::tip;
use shellship_model::arrange::{self, MenuButton};
use shellship_model::toolbar::{self, Item, Kind, MenuLine, Payload, apply_drop};

use crate::icons;
use crate::layout;
use crate::settings::{self, Change, ToolbarLayout, ToolbarStyle, Zone};

/// The item with this id, with its keys as they are now.
fn find(id: &str) -> Option<Item> {
    toolbar::items().into_iter().find(|i| i.id == id)
}

// ---- building the header bar ---------------------------------------------

/// A labelled button's content in `style`: text beside the icon, under it, or alone.
fn content(icon: &str, label: &str, style: ToolbarStyle) -> gtk::Widget {
    let text = gtk::Label::new(Some(label));
    let (way, space) = match style {
        ToolbarStyle::TextOnly => return text.upcast(),
        ToolbarStyle::TextUnderIcons => {
            text.add_css_class("caption");
            (gtk::Orientation::Vertical, layout::half())
        }
        _ => (gtk::Orientation::Horizontal, layout::units(1)),
    };
    let b = gtk::Box::builder().orientation(way).spacing(space).build();
    b.append(&icons::icon(icon));
    b.append(&text);
    b.upcast()
}

fn iconic(b: &impl IsA<gtk::Button>, icon: &str) {
    let b = b.upcast_ref::<gtk::Button>();
    b.set_child(Some(&icons::icon(icon)));
    b.add_css_class("image-button");
}

fn build_item(item: &Item, layout: &ToolbarLayout, way: gtk::Orientation) -> gtk::Widget {
    let side = way == gtk::Orientation::Vertical;
    // At the side there is only room for the icons.
    let labelled = !side && layout.shows_label(&item.id, item.main);
    let content = || content(item.icon, &item.label, layout.style);
    let linked = || gtk::Box::builder().orientation(way).halign(gtk::Align::Center).css_classes(["linked"]).build();
    match item.kind {
        Kind::Action | Kind::Toggle => {
            let b: gtk::Button = if item.kind == Kind::Toggle { gtk::ToggleButton::new().upcast() } else { gtk::Button::new() };
            b.set_tooltip_text(Some(&item.tip));
            b.add_css_class("flat");
            if let Some(command) = item.id.strip_prefix("command:") {
                b.set_action_name(Some("win.run-command"));
                b.set_action_target_value(Some(&command.to_variant()));
            } else {
                b.set_action_name(Some(&format!("win.{}", item.action)));
            }
            if labelled {
                b.set_child(Some(&content()));
                b.add_css_class("shellship-action");
            } else {
                iconic(&b, item.icon);
            }
            b.upcast()
        }
        Kind::BackForward => {
            let nav = linked();
            for (name, label) in [("back", "Back"), ("forward", "Forward")] {
                let b = gtk::Button::builder().tooltip_text(tip(label, name)).action_name(format!("win.{name}")).build();
                iconic(&b, name);
                nav.append(&b);
            }
            nav.upcast()
        }
        Kind::Views => {
            let views = linked();
            for (icon, label, target) in [("view-list", "List", "list"), ("view-icons", "Icons", "icons"), ("view-columns", "Columns", "columns")] {
                let b = gtk::ToggleButton::builder().tooltip_text(tip(label, &format!("view-mode::{target}"))).action_name("win.view-mode").build();
                b.set_action_target_value(Some(&target.to_variant()));
                iconic(&b, icon);
                views.append(&b);
            }
            views.upcast()
        }
        Kind::Favorites => {
            let b = crate::favorites::button();
            if labelled {
                b.set_child(Some(&content()));
                b.add_css_class("shellship-action");
            } else {
                b.set_child(Some(&icons::icon(item.icon)));
            }
            b.upcast()
        }
        Kind::Connections => {
            let b = menu_button(shellship_model::actions::connections_button());
            b.set_tooltip_text(Some(&item.tip));
            b.set_child(Some(&if labelled { content() } else { icons::icon(item.icon) }));
            if labelled {
                b.add_css_class("shellship-action");
            }
            b.upcast()
        }
        Kind::Search if side => {
            let b = gtk::Button::builder().tooltip_text(&item.tip).action_name("win.find").css_classes(["flat"]).build();
            iconic(&b, item.icon);
            b.upcast()
        }
        Kind::Search => {
            let e = gtk::SearchEntry::builder().placeholder_text(&item.label).tooltip_text(&item.tip).max_width_chars(28).css_classes(["shellship-search"]).build();
            // It is about the active tab, whose text it shows.
            e.set_search_delay(0);
            // What is typed goes to the tab. Its answer would move the cursor.
            let typed = Rc::new(Cell::new(false));
            // The text of the tab is not sent back to it: a new text comes as two changes, and the first is empty.
            let shown = Rc::new(Cell::new(false));
            let (t, from_tab) = (typed.clone(), shown.clone());
            e.connect_changed(move |e| {
                if from_tab.get() {
                    return;
                }
                let before = t.replace(true);
                let _ = e.activate_action("win.narrow", Some(&e.text().to_variant()));
                t.set(before);
            });
            e.connect_realize(move |e| {
                let Some(w) = e.root().and_downcast::<gtk::ApplicationWindow>() else { return };
                let shown = shown.clone();
                let show = move |e: &gtk::SearchEntry, state: &glib::Variant| {
                    if let Some(text) = state.str().filter(|t| *t != e.text()) {
                        shown.set(true);
                        e.set_text(text);
                        shown.set(false);
                    }
                };
                if let Some(now) = w.action_state("narrow") {
                    show(e, &now);
                }
                let typed = typed.clone();
                let changed = glib::closure_local!(#[watch] e, move |_: gtk::ApplicationWindow, _: &str, state: glib::Variant| {
                    if !typed.get() {
                        show(e, &state);
                    }
                });
                w.connect_closure("action-state-changed::narrow", false, changed);
            });
            // Return looks in everything below the folder.
            e.connect_activate(|e| {
                let text = e.text().trim().to_string();
                if !text.is_empty() {
                    e.set_text("");
                    let _ = e.activate_action("win.find-named", Some(&text.to_variant()));
                }
            });
            e.connect_stop_search(|e| {
                e.set_text("");
                let _ = e.activate_action("win.focus-pane", None);
            });
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            keys.connect_key_pressed(|keys, key, _, _| {
                if key != gdk::Key::Down {
                    return glib::Propagation::Proceed;
                }
                _ = keys.widget().map(|w| w.activate_action("win.focus-pane", None));
                glib::Propagation::Stop
            });
            e.add_controller(keys);
            // It has a width of its own, and does not push the others aside.
            e.set_hexpand(false);
            e.upcast()
        }
        Kind::Space => gtk::Box::builder().css_classes(["shellship-space"]).build().upcast(),
        Kind::Flexible => gtk::Box::builder().css_classes(["shellship-space"]).hexpand(!side).vexpand(side).build().upcast(),
        Kind::Separator => {
            let across = if side { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical };
            gtk::Separator::builder().orientation(across).css_classes(["shellship-separator"]).build().upcast()
        }
    }
}

fn zone_box(zone: Zone, layout: &ToolbarLayout, way: gtk::Orientation) -> gtk::Box {
    let b = gtk::Box::builder().orientation(way).spacing(layout::units(1)).css_classes(["shellship-zone"]).build();
    if way == gtk::Orientation::Horizontal {
        b.set_valign(gtk::Align::Center);
    }
    for (n, id) in layout.zone(zone).iter().enumerate() {
        if let Some(item) = find(id) {
            let w = build_item(&item, layout, way);
            // Its place, for the right-click menu.
            w.set_widget_name(&format!("tb-{}:{n}", zone.id()));
            b.append(&w);
        }
    }
    b
}

/// The bars of the window. The first is always the title bar, whose buttons are on the side and in the order that the
/// desktop has them.
struct Bars {
    top: Vec<gtk::Widget>,
    /// The toolbar when it is on another edge.
    elsewhere: Option<gtk::Widget>,
    /// The one with the items, as wide as they need.
    items: Option<gtk::Widget>,
}

fn bars(layout: &ToolbarLayout) -> Bars {
    let title = adw::HeaderBar::new();
    let menus = layout.gtk_menu_bar.then(menu_bar);
    let on_top = layout.visible && layout.position == "top";
    let mut b = Bars { top: vec![title.clone().upcast()], elsewhere: None, items: None };
    if layout.blend && on_top && menus.is_none() {
        // One bar for all.
        title.pack_start(&program_icon(&title, true));
        title.pack_start(&zone_box(Zone::Start, layout, gtk::Orientation::Horizontal));
        title.pack_end(&main_menu());
        title.pack_end(&zone_box(Zone::End, layout, gtk::Orientation::Horizontal));
        title.set_show_title(!layout.center.is_empty());
        if !layout.center.is_empty() {
            title.set_title_widget(Some(&zone_box(Zone::Center, layout, gtk::Orientation::Horizontal)));
        }
        b.items = Some(title.upcast());
        return b;
    }
    title.add_css_class("shellship-slim");
    let more = arrange::menu_button(layout.visible, menus.is_some());
    if let Some(m) = &menus {
        let icon = program_icon(&title, false);
        if layout.blend {
            title.pack_start(&icon);
            title.pack_start(m);
        } else {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            line.append(&icon);
            line.append(m);
            b.top.push(gtk::WindowHandle::builder().child(&line).css_classes(["shellship-tools"]).build().upcast());
        }
    }
    if more == MenuButton::Title {
        title.pack_end(&main_menu());
    }
    if !layout.visible {
        return b;
    }
    let bar = tools(layout, (more == MenuButton::Toolbar).then(main_menu));
    if on_top {
        b.top.push(gtk::WindowHandle::builder().child(&bar).build().upcast());
        b.items = Some(bar);
    } else {
        b.items = (layout.position == "bottom").then(|| bar.clone());
        b.elsewhere = Some(bar);
    }
    b
}

/// The toolbar as a bar of its own.
fn tools(layout: &ToolbarLayout, more: Option<gtk::MenuButton>) -> gtk::Widget {
    let side = matches!(layout.position.as_str(), "left" | "right");
    let way = if side { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
    let last = zone_box(Zone::End, layout, way);
    if let Some(m) = more {
        last.append(&m);
    }
    let all = gtk::CenterBox::builder().orientation(way).start_widget(&zone_box(Zone::Start, layout, way)).end_widget(&last).css_classes(["shellship-tools", &layout.position]).build();
    if !layout.center.is_empty() {
        all.set_center_widget(Some(&zone_box(Zone::Center, layout, way)));
    }
    if !side {
        return all.upcast();
    }
    // Its items never make the window higher.
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vscrollbar_policy(gtk::PolicyType::External).child(&all).build().upcast()
}

/// Right-click: to edit the toolbar, and where the bars are.
fn with_menu(bar: &gtk::Widget) {
    // Capture phase and claimed, so the title bar's own window menu does not open instead.
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).propagation_phase(gtk::PropagationPhase::Capture).build();
    click.connect_pressed(|gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let Some(bar) = gesture.widget() else { return };
        // The item under the pointer, if any.
        let under = std::iter::successors(bar.pick(x, y, gtk::PickFlags::DEFAULT), |w| w.parent());
        let place = under.map(|w| w.widget_name()).find_map(|n| n.strip_prefix("tb-").map(String::from)).unwrap_or_default();
        crate::menus::popup_at(&bar, &context_menu(&place, toolbar::menu(toolbar::parse_place(&place))), x, y);
    });
    bar.add_controller(click);
    let act = gio::SimpleAction::new("act", Some(glib::VariantTy::STRING));
    act.connect_activate(|_, what| {
        if let Some((place, id)) = what.and_then(|v| v.str()).and_then(|v| v.split_once('|')) {
            let (place, id) = (toolbar::parse_place(place), id.to_string());
            // Later: the bar with this menu is built anew.
            glib::idle_add_local_once(move || toolbar::act(place, &id));
        }
    });
    let group = gio::SimpleActionGroup::new();
    group.add_action(&act);
    bar.insert_action_group("tb", Some(&group));
}

fn context_menu(place: &str, lines: Vec<MenuLine>) -> gio::Menu {
    let menu = gio::Menu::new();
    for part in lines.split(|l| *l == MenuLine::Line) {
        let section = gio::Menu::new();
        for l in part {
            match l {
                // The actions with the present choice.
                MenuLine::Do { id, label, on: Some(_) } => {
                    if let Some((what, id)) = id.split_once(':') {
                        section.append(Some(label), Some(&format!("win.toolbar-{what}::{id}")));
                    }
                }
                MenuLine::Do { id, label, on: None } => {
                    let item = gio::MenuItem::new(Some(&crate::actions::plain(label)), None);
                    item.set_action_and_target_value(Some("tb.act"), Some(&format!("{place}|{id}").to_variant()));
                    section.append_item(&item);
                }
                MenuLine::Action(id) => section.append(Some(shellship_model::actions::label(id)), Some(&format!("win.{id}"))),
                MenuLine::Sub(label, inside) => section.append_submenu(Some(label), &context_menu(place, inside.clone())),
                MenuLine::Line => {}
            }
        }
        menu.append_section(None, &section);
    }
    menu
}

fn menu_button(entries: Vec<shellship_model::actions::Entry>) -> gtk::MenuButton {
    // Submenus open beside it, as in the other menus.
    let popover = gtk::PopoverMenu::from_model_full(&crate::actions::menu(entries), gtk::PopoverMenuFlags::NESTED);
    crate::sites::fill(&popover);
    let b = gtk::MenuButton::builder().popover(&popover).css_classes(["flat"]).build();
    layout::quiet(&b);
    b
}

fn main_menu() -> gtk::MenuButton {
    let b = menu_button(shellship_model::actions::main_menu());
    b.set_child(Some(&icons::icon("menu")));
    b.set_tooltip_text(Some("Menu"));
    b.set_widget_name("menu-button");
    b.set_primary(true);
    b
}

/// For the left end of the bar with the menus. The title bar then goes without the one that some desktops put there.
fn program_icon(title: &adw::HeaderBar, beside_tools: bool) -> gtk::Image {
    if let Some(l) = gtk::Settings::default().and_then(|s| s.gtk_decoration_layout()) {
        let sides: Vec<String> = l.split(':').map(|side| side.split(',').filter(|b| *b != "icon").collect::<Vec<_>>().join(",")).collect();
        title.set_decoration_layout(Some(&sides.join(":")));
    }
    gtk::Image::builder().icon_name("io.github.meehien.ShellShip").pixel_size(arrange::program_icon(beside_tools, icons::SIZE * 4 / 3, 16)).name("program-icon").margin_start(layout::units(1)).margin_end(layout::units(1)).build()
}

fn menu_bar() -> gtk::PopoverMenuBar {
    let bar = gtk::PopoverMenuBar::from_model(Some(&crate::actions::menu(shellship_model::actions::menu_bar())));
    crate::sites::fill(&bar);
    bar.set_valign(gtk::Align::Center);
    bar
}

/// The edges below the title bar where the toolbar can be.
#[derive(Clone)]
pub struct Edges {
    left: adw::Bin,
    right: adw::Bin,
    bottom: adw::Bin,
}

/// `content` with room for the toolbar around it.
pub fn around(content: &impl IsA<gtk::Widget>) -> (gtk::Box, Edges) {
    let e = Edges { left: adw::Bin::new(), right: adw::Bin::new(), bottom: adw::Bin::new() };
    content.set_hexpand(true);
    let row = gtk::Box::builder().vexpand(true).build();
    row.append(&e.left);
    row.append(content);
    row.append(&e.right);
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    all.append(&row);
    all.append(&e.bottom);
    (all, e)
}

/// Put the bars on `view` and its edges and keep them current: rebuilt when the toolbar
/// settings change, and without labels while the window is narrower than the
/// labelled toolbar (a breakpoint at the labelled toolbar's natural width), so
/// a long toolbar never forces the window wider than the screen.
pub fn install(window: &adw::ApplicationWindow, view: &adw::ToolbarView, edges: Edges) {
    struct State {
        view: glib::WeakRef<adw::ToolbarView>,
        edges: Edges,
        current: std::cell::RefCell<Vec<gtk::Widget>>,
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
        let new = bars(&layout);
        for old in st.current.take() {
            view.remove(&old);
        }
        for bar in &new.top {
            view.add_top_bar(bar);
            with_menu(bar);
        }
        st.current.replace(new.top);
        for (edge, name) in [(&st.edges.left, "left"), (&st.edges.right, "right"), (&st.edges.bottom, "bottom")] {
            edge.set_child(new.elsewhere.as_ref().filter(|_| layout.position == name));
        }
        if let Some(bar) = &new.elsewhere {
            with_menu(bar);
        }
        if !st.compact.get() {
            // Measure once styled, then move the breakpoint to the labelled
            // toolbar's minimum width (the search field shrinks first).
            let st = st.clone();
            glib::idle_add_local_once(move || {
                let width = new.items.filter(|_| labelled).map_or(0, |i| i.measure(gtk::Orientation::Horizontal, -1).0);
                st.breakpoint.set_condition(Some(&adw::BreakpointCondition::new_length(
                    adw::BreakpointConditionLengthType::MaxWidth,
                    (width - 1).max(1) as f64,
                    adw::LengthUnit::Px,
                )));
            });
        }
    }

    let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 1.0, adw::LengthUnit::Px));
    let st = Rc::new(State { view: view.downgrade(), edges, current: Default::default(), compact: Default::default(), breakpoint: breakpoint.clone() });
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
        if matches!(change, Change::Toolbar | Change::Commands | Change::Keys) {
            rebuild(&st);
        }
        true
    });
}

// ---- customize dialog -----------------------------------------------------

/// A preview of an item as the customize dialog shows it: icon(s) above the label.
fn preview(item: &Item) -> gtk::Widget {
    let icon = icons::icon;
    let w: gtk::Widget = match item.kind {
        Kind::Search => {
            let b = gtk::Box::builder().spacing(layout::half()).css_classes(["shellship-tb-search-chip"]).halign(gtk::Align::Center).build();
            let i = icon(item.icon);
            i.set_margin_start(layout::units(1));
            b.append(&i);
            b.upcast()
        }
        Kind::Space => gtk::Box::builder().css_classes(["shellship-tb-space-chip"]).halign(gtk::Align::Center).build().upcast(),
        Kind::Flexible => {
            let b = gtk::Box::builder().css_classes(["shellship-tb-flex-chip"]).halign(gtk::Align::Center).build();
            b.append(&gtk::Label::builder().label("⟷").css_classes(["dim-label"]).hexpand(true).build());
            b.upcast()
        }
        Kind::Separator => gtk::Box::builder().css_classes(["shellship-tb-separator-chip"]).halign(gtk::Align::Center).build().upcast(),
        Kind::BackForward => {
            let b = gtk::Box::builder().spacing(layout::units(1)).halign(gtk::Align::Center).build();
            b.append(&icon("back"));
            b.append(&icon("forward"));
            b.upcast()
        }
        Kind::Views => {
            let b = gtk::Box::builder().spacing(layout::units(1)).halign(gtk::Align::Center).build();
            for i in ["view-list", "view-icons", "view-columns"] {
                b.append(&icon(i));
            }
            b.upcast()
        }
        _ => icon(item.icon),
    };
    w.set_size_request(-1, layout::lines(1));
    w.set_valign(gtk::Align::Center);
    w
}

/// Drag payloads: "tb:<zone>:<index>" for a toolbar chip, "add:<id>" for a palette item.
fn parse_payload(s: &str) -> Option<Payload> {
    shellship_model::toolbar::parse_payload(s, |id| find(id).is_some())
}

fn update_later(f: impl FnOnce(&mut ToolbarLayout) + 'static) {
    // Deferred: the drop and click handlers belong to widgets that the update rebuilds.
    glib::idle_add_local_once(move || settings::update(Change::Toolbar, |s| f(&mut s.toolbar)));
}

fn children(b: &impl IsA<gtk::Widget>) -> impl Iterator<Item = gtk::Widget> {
    std::iter::successors(b.as_ref().first_child(), |c| c.next_sibling())
}

/// Index in `zone` for a drop at x, y: before the first item of that line whose centre is right of x.
fn drop_index(zone: &gtk::Widget, x: f64, y: f64) -> usize {
    children(zone)
        .position(|c| {
            c.compute_bounds(zone).is_some_and(|b| {
                let (top, bottom, centre) = (f64::from(b.y()), f64::from(b.y() + b.height()), f64::from(b.x() + b.width() / 2.0));
                y < top || (y < bottom && x < centre)
            })
        })
        .unwrap_or_else(|| children(zone).count())
}

/// Show where a drop would put the item: a line before the item at `index`, or behind the last one.
fn mark(zone: &gtk::Widget, index: Option<usize>) {
    let n = children(zone).count();
    for (i, c) in children(zone).enumerate() {
        for (class, on) in [("before", index == Some(i)), ("behind", i + 1 == n && index == Some(n))] {
            if on { c.add_css_class(class) } else { c.remove_css_class(class) }
        }
    }
}

/// `on_drop` gets the payload and the place, which shows while something is dragged over it.
fn drop_target(widget: &impl IsA<gtk::Widget>, places: bool, on_drop: impl Fn(&str, usize) + 'static) {
    let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE | gdk::DragAction::COPY);
    let show = move |t: &gtk::DropTarget, at: Option<(f64, f64)>| {
        let Some(w) = t.widget() else { return };
        if at.is_some() { w.add_css_class("drop-hover") } else { w.remove_css_class("drop-hover") }
        if places {
            mark(&w, at.map(|(x, y)| drop_index(&w, x, y)));
        }
    };
    target.connect_enter(move |t, x, y| {
        show(t, Some((x, y)));
        gdk::DragAction::MOVE
    });
    target.connect_motion(move |t, x, y| {
        show(t, Some((x, y)));
        gdk::DragAction::MOVE
    });
    target.connect_leave(move |t| show(t, None));
    target.connect_drop(move |t, value, x, y| {
        show(t, None);
        let (Some(w), Ok(s)) = (t.widget(), value.get::<String>()) else { return false };
        on_drop(&s, drop_index(&w, x, y));
        true
    });
    widget.as_ref().add_controller(target);
}

fn drag_source(widget: &impl IsA<gtk::Widget>, payload: String) {
    let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE | gdk::DragAction::COPY).build();
    source.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&payload.to_value())));
    let w = widget.as_ref().clone();
    source.connect_drag_begin(move |src, _| {
        // Beside the pointer, so that the insertion line stays in sight.
        src.set_icon(Some(&gtk::WidgetPaintable::new(Some(&w))), -12, -12);
    });
    widget.as_ref().add_controller(source);
}

fn chip(item: &Item, zone: Zone, index: usize) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).css_classes(["shellship-tb-chip"]).valign(gtk::Align::Center).tooltip_text(&item.label).build();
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
    b.append(&gtk::Label::builder().label(&item.label).build());
    drag_source(&b, format!("tb:{}:{index}", zone.id()));
    b.upcast()
}

fn palette_item(item: &Item, used: bool) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).css_classes(["shellship-tb-item"]).tooltip_text(&item.tip).build();
    if used {
        b.add_css_class("used");
    }
    b.append(&preview(item));
    b.append(&gtk::Label::builder().label(&item.label).justify(gtk::Justification::Center).wrap(true).max_width_chars(12).build());
    drag_source(&b, format!("add:{}", item.id));
    b.upcast()
}

fn fill(zones: &[(Zone, adw::WrapBox)], palette: &gtk::FlowBox, style: &gtk::DropDown) {
    let s = settings::get();
    for (zone, b) in zones {
        children(b).collect::<Vec<_>>().iter().for_each(|c| b.remove(c));
        for (i, id) in s.toolbar.zone(*zone).iter().enumerate() {
            if let Some(item) = find(id) {
                b.append(&chip(&item, *zone, i));
            }
        }
        if s.toolbar.zone(*zone).is_empty() {
            b.append(&gtk::Label::builder().label("Drop items here").css_classes(["dim-label", "shellship-tb-empty"]).hexpand(true).build());
        }
    }
    palette.remove_all();
    for item in toolbar::items() {
        let used = !toolbar::repeatable(&item.id) && s.toolbar.contains(&item.id);
        palette.append(&palette_item(&item, used));
    }
    let want = ToolbarStyle::ALL.iter().position(|x| *x == s.toolbar.style).unwrap_or(0) as u32;
    if style.selected() != want {
        style.set_selected(want);
    }
}

/// Drag items from the palette into the toolbar, around in it, or back out; the
/// real toolbar updates as you go. `narrow`: the zones are one below the other,
/// for the settings, which have the style themselves.
pub fn customizer(narrow: bool) -> gtk::Box {
    let content = layout::column(2);
    if narrow {
        content.add_css_class("shellship-tb-narrow");
    }
    // Toolbar preview: three zones as in the real header bar.
    let way = if narrow { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
    let preview_row = gtk::Box::builder().orientation(way).spacing(layout::units(2)).css_classes(["shellship-tb-preview"]).build();
    let mut zones = Vec::new();
    let titles = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
    for (zone, title, expand) in [(Zone::Start, "Left", true), (Zone::Center, "Center", false), (Zone::End, "Right", true)] {
        // The title is above its zone, or at its left when these are one below the other.
        let across = if narrow { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical };
        let col = gtk::Box::builder().orientation(across).spacing(layout::half()).hexpand(expand).build();
        let title = gtk::Label::builder().label(title).xalign(0.0).css_classes(["shellship-tb-zone-title"]).build();
        if narrow {
            titles.add_widget(&title);
        }
        col.append(&title);
        let b = adw::WrapBox::builder().hexpand(true).child_spacing(layout::half()).line_spacing(layout::half()).css_classes(["shellship-tb-zone"]).build();
        drop_target(&b, true, move |payload, index| {
            let Some(p) = parse_payload(payload) else { return };
            update_later(move |t| apply_drop(t, p, Some((zone, index))));
        });
        col.append(&b);
        preview_row.append(&col);
        zones.push((zone, b));
    }
    content.append(&preview_row);

    let available = layout::line(1);
    available.set_margin_top(layout::half());
    available.append(&gtk::Label::builder().label("Available Items").css_classes(["shellship-tb-zone-title"]).build());
    available.append(&layout::hint("Drag items to the toolbar and back"));
    content.append(&available);
    let palette = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).max_children_per_line(8).min_children_per_line(4).row_spacing(layout::half() as u32).column_spacing(layout::half() as u32).activate_on_single_click(true).css_classes(["shellship-tb-palette"]).build();
    palette.connect_child_activated(|_, child| {
        if let Some(id) = usize::try_from(child.index()).ok().and_then(|i| toolbar::items().into_iter().nth(i)).map(|i| i.id) {
            update_later(move |t| {
                if !t.contains(&id) || toolbar::repeatable(&id) {
                    let n = t.end.len();
                    apply_drop(t, Payload::New(id), Some((Zone::End, n)));
                }
            });
        }
    });
    drop_target(&palette, false, |payload, _| {
        if let Some(Payload::Placed(z, i)) = parse_payload(payload) {
            update_later(move |t| {
                if i < t.zone(z).len() {
                    t.zone_mut(z).remove(i);
                }
            });
        }
    });
    content.append(&palette);

    let bottom = gtk::Box::builder().spacing(layout::units(2)).margin_top(layout::half()).build();
    let names: Vec<&str> = ToolbarStyle::ALL.iter().map(|s| s.label()).collect();
    let style = gtk::DropDown::from_strings(&names);
    style.connect_selected_notify(|d| {
        let want = ToolbarStyle::ALL[d.selected() as usize];
        if settings::get().toolbar.style != want {
            settings::update(Change::Toolbar, |s| s.toolbar.set_style(want));
        }
    });
    if !narrow {
        bottom.append(&gtk::Label::new(Some("Show")));
        bottom.append(&style);
    }
    bottom.append(&gtk::Box::builder().hexpand(true).build());
    let reset = gtk::Button::builder().label("Restore Defaults").build();
    reset.connect_clicked(|_| update_later(|t| *t = t.with_usual_items()));
    bottom.append(&reset);
    content.append(&bottom);

    fill(&zones, &palette, &style);
    let weak = content.downgrade();
    settings::listen(move |change| {
        if weak.upgrade().is_none() {
            return false;
        }
        if matches!(change, Change::Toolbar | Change::Commands | Change::Keys) {
            fill(&zones, &palette, &style);
        }
        true
    });
    content
}

pub fn customize_dialog() -> adw::Dialog {
    let content = customizer(false);
    content.set_margin_top(layout::units(1));
    content.set_margin_bottom(layout::units(3));
    content.set_margin_start(layout::units(3));
    content.set_margin_end(layout::units(3));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder().title("Customize Toolbar").child(&view).build();
    layout::size(&dialog, "toolbar");
    dialog
}
