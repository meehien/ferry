//! Main window: toolbar, sidebar, two tabbed panes, transfers, activity bar.
//! M1 prototype: real widgets with sample listings, for the look approval.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::sample::{self, Entry};
use crate::settings::{self, Change, ToolbarStyle};

pub fn build(app: &adw::Application) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("ShellShip")
        .default_width(1440)
        .default_height(860)
        // Minimum size, required with breakpoints (see toolbar::install).
        .width_request(760)
        .height_request(480)
        .build();

    let toolbar = adw::ToolbarView::new();
    crate::toolbar::install(&window, &toolbar);

    let panes = PaneSet::default();
    let left = pane(
        &panes,
        &[
            Tab { title: "webapp", host: None, path: &["home", "mihai", "Projects", "webapp"], icon: "folder-symbolic", entries: sample::local_project(), pinned: false, selected: &[] },
            Tab { title: "Downloads", host: None, path: &["home", "mihai", "Downloads"], icon: "folder-download-symbolic", entries: sample::downloads(), pinned: false, selected: &[] },
        ],
        "18 items, 182 GB available",
    );
    let right = pane(
        &panes,
        &[
            Tab { title: "prod-web", host: Some("prod-web"), path: &["var", "www", "app"], icon: "network-server-symbolic", entries: sample::remote_webroot(), pinned: true, selected: &["config", "composer.json", "index.php"] },
            Tab { title: "staging", host: Some("staging"), path: &["srv"], icon: "network-server-symbolic", entries: sample::remote_staging(), pinned: false, selected: &[] },
        ],
        "18 items, 3 selected (4.0 KB) — 41 GB free on prod-web",
    );
    panes.activate(&right);

    let split = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&left)
        .end_child(&right)
        .resize_start_child(true)
        .resize_end_child(true)
        .css_classes(["shellship-panes"])
        .build();
    equal_split(&split);

    // The sidebar (favorites, servers, devices, tags) is hidden by default: the
    // window is the two panes. win.show-sidebar (F9) shows it.
    let sidebar_widget = sidebar();
    sidebar_widget.set_visible(false);
    let main = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&sidebar_widget)
        .end_child(&split)
        .resize_start_child(false)
        .shrink_start_child(false)
        .position(230)
        .css_classes(["shellship-main"])
        .build();

    // Panes on top, the transfers panel (hidden until toggled) above the activity bar.
    let transfers_dock = crate::transfers::dock();
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    main.set_vexpand(true);
    body.append(&main);
    body.append(&transfers_dock);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&body));
    toolbar.set_content(Some(&toasts));
    toolbar.add_bottom_bar(&activity_bar());
    window.set_content(Some(&toolbar));

    install_actions(app, &window, &toasts, &sidebar_widget, &transfers_dock);
    window
}

fn toggle_action(name: &str, initial: bool, on_change: impl Fn(bool) + 'static) -> gio::SimpleAction {
    let a = gio::SimpleAction::new_stateful(name, None, &initial.to_variant());
    a.connect_change_state(move |a, v| {
        if let Some(v) = v.and_then(|v| v.get::<bool>()) {
            a.set_state(&v.to_variant());
            on_change(v);
        }
    });
    a
}

fn install_actions(app: &adw::Application, window: &adw::ApplicationWindow, toasts: &adw::ToastOverlay, sidebar: &gtk::Widget, transfers: &gtk::Revealer) {
    let s = sidebar.clone();
    window.add_action(&toggle_action("show-sidebar", false, move |v| s.set_visible(v)));
    let t = transfers.clone();
    window.add_action(&toggle_action("show-transfers", false, move |v| t.set_reveal_child(v)));

    let view_mode = gio::SimpleAction::new_stateful("view-mode", Some(glib::VariantTy::STRING), &"list".to_variant());
    let t = toasts.clone();
    view_mode.connect_change_state(move |a, v| {
        if let Some(v) = v {
            a.set_state(v);
            if v.str() != Some("list") {
                t.add_toast(adw::Toast::new("Icon and column views arrive in M5"));
            }
        }
    });
    window.add_action(&view_mode);

    // Toolbar label style, shared by the right-click menu and the settings.
    let style = gio::SimpleAction::new_stateful("toolbar-style", Some(glib::VariantTy::STRING), &settings::get().toolbar.style.id().to_variant());
    style.connect_change_state(|a, v| {
        if let Some(id) = v.and_then(|v| v.str().map(String::from)) {
            a.set_state(&id.to_variant());
            let want = ToolbarStyle::parse(&id);
            if settings::get().toolbar.style != want {
                settings::update(Change::Toolbar, |s| s.toolbar.style = want);
            }
        }
    });
    let weak = style.downgrade();
    settings::listen(move |change| {
        let Some(a) = weak.upgrade() else { return false };
        if change == Change::Toolbar {
            a.set_state(&settings::get().toolbar.style.id().to_variant());
        }
        true
    });
    window.add_action(&style);

    let w = window.clone();
    let prefs = gio::SimpleAction::new("preferences", None);
    prefs.connect_activate(move |_, _| crate::prefs::dialog().present(Some(&w)));
    window.add_action(&prefs);
    let w = window.clone();
    let customize = gio::SimpleAction::new("customize-toolbar", None);
    customize.connect_activate(move |_, _| crate::toolbar::customize_dialog().present(Some(&w)));
    window.add_action(&customize);
    let w = window.clone();
    let about = gio::SimpleAction::new("about", None);
    about.connect_activate(move |_, _| {
        adw::AboutDialog::builder()
            .application_name("ShellShip")
            .application_icon("network-server-symbolic")
            .version(env!("CARGO_PKG_VERSION"))
            .comments("Dual-pane SFTP and SCP file manager over OpenSSH")
            .license_type(gtk::License::Gpl30)
            .build()
            .present(Some(&w));
    });
    window.add_action(&about);

    // Not built yet: say which milestone brings them.
    let pending: &[(&str, &str, &str)] = &[
        ("back", "Back", "M1"),
        ("forward", "Forward", "M1"),
        ("go-up", "Enclosing folder", "M1"),
        ("reload", "Reload", "M1"),
        ("new-tab", "New tab", "M1"),
        ("connect", "Connect", "M1"),
        ("disconnect", "Disconnect", "M1"),
        ("new-folder", "New folder", "M2"),
        ("delete", "Delete", "M2"),
        ("get-info", "Get info", "M2"),
        ("copy-to-other", "Copy", "M2"),
        ("move-to-other", "Move", "M2"),
        ("terminal", "Terminal", "M3"),
        ("edit", "Edit in editor", "M3"),
        ("sync", "Sync", "M5"),
    ];
    for (name, label, milestone) in pending {
        let a = gio::SimpleAction::new(name, None);
        let t = toasts.clone();
        let text = format!("{label} arrives in {milestone}");
        a.connect_activate(move |_, _| t.add_toast(adw::Toast::new(&text)));
        window.add_action(&a);
    }
    let t = toasts.clone();
    window.add_action(&toggle_action("show-hidden", true, move |v| {
        t.add_toast(adw::Toast::new(if v { "Showing hidden files" } else { "Hiding hidden files (real listings in M1)" }))
    }));

    for (action, accels) in [
        ("win.show-sidebar", &["F9"][..]),
        ("win.show-transfers", &["<Control><Shift>t"]),
        ("win.preferences", &["<Control>comma"]),
        ("win.show-hidden", &["<Control>h"]),
        ("win.reload", &["<Control>r"]),
        ("win.new-tab", &["<Control>t"]),
        ("win.connect", &["<Control>k"]),
        ("win.back", &["<Alt>Left"]),
        ("win.forward", &["<Alt>Right"]),
        ("win.go-up", &["<Alt>Up"]),
        ("win.copy-to-other", &["F5"]),
        ("win.move-to-other", &["F6"]),
        ("win.new-folder", &["F7"]),
        ("win.delete", &["F8"]),
        ("win.get-info", &["<Control>i"]),
        ("win.terminal", &["<Control><Alt>t"]),
        ("win.view-mode::list", &["<Control>1"]),
        ("win.view-mode::icons", &["<Control>2"]),
        ("win.view-mode::columns", &["<Control>3"]),
    ] {
        app.set_accels_for_action(action, accels);
    }
}

/// Two equal panes are the default view: split 50/50 once the window has its
/// size, and re-centre on a double-click on the divider.
fn equal_split(split: &gtk::Paned) {
    let done = Rc::new(std::cell::Cell::new(false));
    split.connect_notify_local(Some("max-position"), move |p, _| {
        if !done.get() && p.max_position() > 0 {
            done.set(true);
            p.set_position(p.max_position() / 2);
        }
    });
    let click = gtk::GestureClick::new();
    click.connect_pressed(|gesture, n, x, _| {
        let Some(p) = gesture.widget().and_downcast::<gtk::Paned>() else { return };
        // Only the handle area: within a few pixels of the current position.
        if n == 2 && (x - p.position() as f64).abs() <= 6.0 {
            p.set_position(p.max_position() / 2);
        }
    });
    split.add_controller(click);
}

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["flat"]).build()
}

// ---- sidebar -----------------------------------------------------------------

enum Badge {
    None,
    Status(&'static str),
    Detail(&'static str),
    Tag(&'static str),
}

fn sidebar() -> gtk::Widget {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).build();
    let section = |title: &str| {
        let label = gtk::Label::builder().label(title).xalign(0.0).css_classes(["section-title"]).build();
        let row = gtk::ListBoxRow::builder().child(&label).activatable(false).selectable(false).css_classes(["section"]).build();
        list.append(&row);
    };
    let item = |icon: &str, name: &str, badge: Badge| -> gtk::ListBoxRow {
        let b = gtk::Box::builder().spacing(8).build();
        match badge {
            Badge::Tag(colour) => {
                b.append(&gtk::Box::builder().css_classes(["tag-dot", colour]).valign(gtk::Align::Center).build());
            }
            _ => b.append(&gtk::Image::builder().icon_name(icon).css_classes(["item-icon"]).build()),
        }
        b.append(&gtk::Label::builder().label(name).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build());
        match badge {
            Badge::Status(s) => b.append(&gtk::Box::builder().css_classes(["status-dot", s]).valign(gtk::Align::Center).tooltip_text(s).build()),
            Badge::Detail(t) => b.append(&gtk::Label::builder().label(t).css_classes(["detail"]).build()),
            _ => {}
        }
        let row = gtk::ListBoxRow::builder().child(&b).build();
        list.append(&row);
        row
    };

    section("FAVORITES");
    item("user-home-symbolic", "mihai", Badge::None);
    item("user-desktop-symbolic", "Desktop", Badge::None);
    item("folder-documents-symbolic", "Documents", Badge::None);
    item("folder-download-symbolic", "Downloads", Badge::None);
    item("folder-symbolic", "Projects", Badge::None);
    section("SERVERS");
    let prod = item("network-server-symbolic", "prod-web", Badge::Status("online"));
    item("network-server-symbolic", "staging", Badge::Status("online"));
    item("network-server-symbolic", "build-01", Badge::Status("connecting"));
    item("network-server-symbolic", "nas.local", Badge::Status("offline"));
    item("network-server-symbolic", "raspberrypi", Badge::Status("offline"));
    section("DEVICES");
    item("drive-harddisk-symbolic", "theseus", Badge::Detail("182 GB"));
    item("drive-removable-media-symbolic", "Backup", Badge::Detail("1.2 TB"));
    section("TAGS");
    item("", "Deploy", Badge::Tag("red"));
    item("", "Personal", Badge::Tag("blue"));
    item("", "Review", Badge::Tag("green"));
    list.select_row(Some(&prod));

    let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(200).css_classes(["shellship-sidebar"]).build();
    b.append(&scroll);
    b.upcast()
}

// ---- panes -------------------------------------------------------------------

struct Tab {
    title: &'static str,
    host: Option<&'static str>,
    path: &'static [&'static str],
    icon: &'static str,
    entries: Vec<Entry>,
    pinned: bool,
    selected: &'static [&'static str],
}

/// Tracks which pane is active (keyboard target, accent marker).
#[derive(Clone, Default)]
struct PaneSet(Rc<RefCell<Vec<gtk::Box>>>);

impl PaneSet {
    fn add(&self, p: &gtk::Box) {
        self.0.borrow_mut().push(p.clone());
    }
    fn activate(&self, p: &gtk::Box) {
        for other in self.0.borrow().iter() {
            other.remove_css_class("active");
        }
        p.add_css_class("active");
    }
}

fn pane(set: &PaneSet, tabs: &[Tab], status: &str) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["shellship-pane"]).width_request(320).build();
    let view = adw::TabView::new();
    let bar = adw::TabBar::builder().view(&view).autohide(false).expand_tabs(false).build();
    for t in tabs {
        let page = view.append(&tab_content(t));
        page.set_title(t.title);
        page.set_tooltip(&format!("{}{}", t.host.map(|h| format!("{h}: ")).unwrap_or_default(), "/".to_owned() + &t.path.join("/")));
        page.set_icon(Some(&gio::ThemedIcon::new(t.icon)));
        if t.pinned {
            view.set_page_pinned(&page, true);
        }
    }
    if let Some(first) = view.nth_page(0).into() {
        view.set_selected_page(&first);
    }
    b.append(&bar);
    b.append(&view);
    b.append(&gtk::Label::builder().label(status).xalign(0.0).css_classes(["panestatus"]).build());

    // Clicking anywhere in a pane makes it the active one.
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (s, me) = (set.clone(), b.clone());
    click.connect_pressed(move |_, _, _, _| s.activate(&me));
    b.add_controller(click);
    set.add(&b);
    b
}

fn tab_content(t: &Tab) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).build();
    b.append(&path_bar(t.host, t.path));

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    for e in &t.entries {
        store.append(&glib::BoxedAnyObject::new(e.clone()));
    }
    let selection = gtk::MultiSelection::new(Some(store.clone()));
    for (i, e) in t.entries.iter().enumerate() {
        if t.selected.contains(&e.name) {
            selection.select_item(i as u32, false);
        }
    }
    let cv = gtk::ColumnView::builder().model(&selection).show_column_separators(false).show_row_separators(false).reorderable(false).build();
    cv.append_column(&name_column());
    let remote = t.host.is_some();
    cv.append_column(&text_column("Size", 90, 1.0, |e| if e.is_dir { "—".into() } else { sample::human_size(e.size) }, &["meta"]));
    cv.append_column(&text_column("Modified", 150, 0.0, |e| e.modified.to_owned(), &["meta"]));
    if remote {
        cv.append_column(&text_column("Permissions", 110, 0.0, |e| e.perms.to_owned(), &["meta", "mono"]));
    } else {
        cv.append_column(&text_column("Kind", 120, 0.0, kind_of, &["meta"]));
    }
    // A new folder colour needs the rows bound again; the selection is kept.
    let (weak, model) = (cv.downgrade(), selection.clone());
    let shown = RefCell::new(crate::theme::folder_icon());
    settings::listen(move |change| {
        let Some(cv) = weak.upgrade() else { return false };
        if change == Change::Theme && *shown.borrow() != crate::theme::folder_icon() {
            *shown.borrow_mut() = crate::theme::folder_icon();
            cv.set_model(None::<&gtk::SelectionModel>);
            cv.set_model(Some(&model));
        }
        true
    });
    let scroll = gtk::ScrolledWindow::builder().child(&cv).vexpand(true).build();
    b.append(&scroll);
    b
}

fn path_bar(host: Option<&str>, path: &[&str]) -> gtk::Box {
    let b = gtk::Box::builder().spacing(2).css_classes(["pathbar"]).build();
    let host_label = gtk::Label::builder().label(host.unwrap_or("Local")).valign(gtk::Align::Center).build();
    host_label.add_css_class("host");
    if host.is_none() {
        host_label.add_css_class("local");
    }
    b.append(&host_label);
    b.append(&gtk::Button::builder().icon_name("drive-harddisk-symbolic").css_classes(["flat"]).tooltip_text("/").build());
    for (i, part) in path.iter().enumerate() {
        if i > 0 {
            b.append(&gtk::Label::builder().label("›").css_classes(["crumb-sep"]).build());
        }
        b.append(&gtk::Button::builder().label(*part).css_classes(["flat"]).build());
    }
    b
}

fn entry_of(item: &glib::Object) -> std::cell::Ref<'_, Entry> {
    item.downcast_ref::<glib::BoxedAnyObject>().expect("BoxedAnyObject").borrow::<Entry>()
}

fn name_column() -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let b = gtk::Box::builder().spacing(8).build();
        b.append(&gtk::Image::builder().pixel_size(22).build());
        b.append(&gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
        item.set_child(Some(&b));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let obj = item.item().unwrap();
        let e = entry_of(&obj);
        let b = item.child().and_downcast::<gtk::Box>().unwrap();
        let image = b.first_child().and_downcast::<gtk::Image>().unwrap();
        let label = image.next_sibling().and_downcast::<gtk::Label>().unwrap();
        let icon = if e.is_dir { crate::theme::folder_icon() } else { crate::filetype::icon_for(e.name, false, e.perms.contains('x')).to_string() };
        image.set_icon_name(Some(&icon));
        label.set_label(e.name);
        if e.name.starts_with('.') {
            b.add_css_class("hidden-file");
        } else {
            b.remove_css_class("hidden-file");
        }
    });
    gtk::ColumnViewColumn::builder().title("Name").factory(&factory).expand(true).resizable(true).build()
}

fn text_column(title: &str, width: i32, xalign: f32, text: fn(&Entry) -> String, classes: &'static [&'static str]) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let l = gtk::Label::builder().xalign(xalign).ellipsize(gtk::pango::EllipsizeMode::End).build();
        for c in classes {
            l.add_css_class(c);
        }
        item.set_child(Some(&l));
    });
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let obj = item.item().unwrap();
        let l = item.child().and_downcast::<gtk::Label>().unwrap();
        l.set_label(&text(&entry_of(&obj)));
    });
    gtk::ColumnViewColumn::builder().title(title).factory(&factory).fixed_width(width).resizable(true).build()
}

fn kind_of(e: &Entry) -> String {
    if e.is_dir {
        return "Folder".into();
    }
    let (ct, _) = gio::content_type_guess(Some(e.name), None);
    if gio::content_type_is_unknown(&ct) {
        return match crate::filetype::icon_for(e.name, false, e.perms.contains('x')) {
            "shellship-config" => "Configuration file",
            "shellship-code" => "Source code",
            "shellship-text" => "Text document",
            "shellship-log" => "Log file",
            "shellship-executable" => "Program",
            _ => "Document",
        }
        .into();
    }
    let desc = gio::content_type_get_description(&ct);
    let mut s = desc.to_string();
    if let Some(first) = s.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    s
}

// ---- activity bar ----------------------------------------------------------

fn activity_bar() -> gtk::Box {
    let b = gtk::Box::builder().spacing(10).css_classes(["activitybar"]).build();
    let spinner = adw::Spinner::builder().width_request(16).height_request(16).build();
    b.append(&spinner);
    b.append(&gtk::Label::builder().label("Uploading release-2026-12-14.tar.gz to prod-web").css_classes(["what"]).build());
    let progress = gtk::ProgressBar::builder().fraction(0.62).valign(gtk::Align::Center).width_request(260).build();
    b.append(&progress);
    b.append(&gtk::Label::builder().label("30.2 of 48.8 MB  ·  112 MB/s  ·  4 connections  ·  0:00 left").css_classes(["meta"]).build());
    b.append(&gtk::Box::builder().hexpand(true).build());
    b.append(&gtk::Label::builder().label("2 queued").css_classes(["meta"]).build());
    b.append(&icon_button("media-playback-pause-symbolic", "Pause all transfers"));
    b.append(&gtk::ToggleButton::builder().icon_name("shellship-activities-symbolic").tooltip_text("Transfers (Ctrl+Shift+T)").action_name("win.show-transfers").css_classes(["flat"]).build());
    b
}
