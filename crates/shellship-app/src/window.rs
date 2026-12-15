//! Main window: header bar, sidebar, two tabbed panes, activity bar.
//! M1 prototype: real widgets with sample listings, for the look approval.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::sample::{self, Entry};

pub fn build(app: &adw::Application) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("ShellShip")
        .default_width(1440)
        .default_height(860)
        .build();

    let toolbar = adw::ToolbarView::new();
    let (header, sidebar_toggle) = header_bar();
    toolbar.add_top_bar(&header);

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
    // window is the two panes. The header's sidebar button shows it.
    let sidebar_widget = sidebar();
    sidebar_toggle.bind_property("active", &sidebar_widget, "visible").sync_create().build();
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
    let (transfers_dock, transfers_toggle) = crate::transfers::dock();
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    main.set_vexpand(true);
    body.append(&main);
    body.append(&transfers_dock);
    toolbar.set_content(Some(&body));
    toolbar.add_bottom_bar(&activity_bar(&transfers_toggle));
    window.set_content(Some(&toolbar));

    // F9 toggles the sidebar, as in Dolphin.
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_scope(gtk::ShortcutScope::Global);
    let toggle = sidebar_toggle.clone();
    shortcuts.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("F9"),
        Some(gtk::CallbackAction::new(move |_, _| {
            toggle.set_active(!toggle.is_active());
            glib::Propagation::Stop
        })),
    ));
    let toggle = transfers_toggle.clone();
    shortcuts.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control><Shift>t"),
        Some(gtk::CallbackAction::new(move |_, _| {
            toggle.set_active(!toggle.is_active());
            glib::Propagation::Stop
        })),
    ));
    window.add_controller(shortcuts);
    window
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

// ---- header bar --------------------------------------------------------------

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["flat"]).build()
}

fn action_button(icon: &str, label: &str, tooltip: &str) -> gtk::Button {
    let content = adw::ButtonContent::builder().icon_name(icon).label(label).build();
    gtk::Button::builder().child(&content).tooltip_text(tooltip).css_classes(["flat", "shellship-action"]).build()
}

fn header_bar() -> (adw::HeaderBar, gtk::ToggleButton) {
    // Window controls are not touched: their side and order come from the
    // desktop's gtk-decoration-layout (KDE / GNOME button layout).
    let header = adw::HeaderBar::new();

    let sidebar_toggle = gtk::ToggleButton::builder().icon_name("sidebar-show-symbolic").tooltip_text("Show sidebar (F9)").active(false).css_classes(["flat"]).build();
    header.pack_start(&sidebar_toggle);
    header.pack_start(&favorites_button());

    let nav = gtk::Box::builder().css_classes(["linked"]).build();
    nav.append(&icon_button("go-previous-symbolic", "Back"));
    nav.append(&icon_button("go-next-symbolic", "Forward"));
    header.pack_start(&nav);

    let views = gtk::Box::builder().css_classes(["linked"]).margin_start(6).build();
    let list = gtk::ToggleButton::builder().icon_name("view-list-symbolic").tooltip_text("List").active(true).build();
    let icons = gtk::ToggleButton::builder().icon_name("view-grid-symbolic").tooltip_text("Icons").group(&list).build();
    let columns = gtk::ToggleButton::builder().icon_name("shellship-view-columns-symbolic").tooltip_text("Columns").group(&list).build();
    for b in [&list, &icons, &columns] {
        views.append(b);
    }
    header.pack_start(&views);

    let search = gtk::SearchEntry::builder().placeholder_text("Search or jump to…  (Ctrl+P)").css_classes(["shellship-search"]).build();
    header.set_title_widget(Some(&search));

    let menu = gtk::MenuButton::builder().icon_name("open-menu-symbolic").tooltip_text("Main menu").css_classes(["flat"]).build();
    header.pack_end(&menu);
    header.pack_end(&action_button("shellship-sync-symbolic", "Sync", "Compare and sync the two panes"));
    header.pack_end(&action_button("document-edit-symbolic", "Edit", "Edit in VS Code; saves are uploaded automatically"));
    header.pack_end(&action_button("utilities-terminal-symbolic", "Terminal", "Open a terminal here (already logged in)"));
    header.pack_end(&action_button("network-server-symbolic", "Connect", "Connect to a server"));
    (header, sidebar_toggle)
}

/// Star button: favorite folders and servers in a popover, plus adding the
/// current folder. Keeps favorites one click away while the sidebar is hidden.
fn favorites_button() -> gtk::MenuButton {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["shellship-favlist"]).build();
    let heading = |title: &str| {
        let l = gtk::Label::builder().label(title).xalign(0.0).css_classes(["section-title"]).build();
        list.append(&gtk::ListBoxRow::builder().child(&l).activatable(false).selectable(false).css_classes(["section"]).build());
    };
    let row = |icon: &str, name: &str, detail: &str, status: Option<&str>| {
        let b = gtk::Box::builder().spacing(10).build();
        b.append(&gtk::Image::builder().icon_name(icon).css_classes(["item-icon"]).build());
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
        text.append(&gtk::Label::builder().label(name).xalign(0.0).build());
        text.append(&gtk::Label::builder().label(detail).xalign(0.0).css_classes(["detail"]).ellipsize(gtk::pango::EllipsizeMode::Middle).build());
        b.append(&text);
        if let Some(s) = status {
            b.append(&gtk::Box::builder().css_classes(["status-dot", s]).valign(gtk::Align::Center).build());
        }
        list.append(&gtk::ListBoxRow::builder().child(&b).build());
    };
    heading("FOLDERS");
    row("folder-symbolic", "webapp", "~/Projects/webapp", None);
    row("folder-download-symbolic", "Downloads", "~/Downloads", None);
    row("folder-symbolic", "prod-web · app", "prod-web:/var/www/app", None);
    heading("SERVERS");
    row("network-server-symbolic", "prod-web", "deploy@203.0.113.10", Some("online"));
    row("network-server-symbolic", "staging", "deploy@staging.internal", Some("online"));
    row("network-server-symbolic", "build-01", "ci@build-01 via bastion", Some("connecting"));
    row("network-server-symbolic", "nas.local", "admin@nas.local", Some("offline"));

    let add = gtk::Button::builder().css_classes(["flat", "shellship-favadd"]).build();
    add.set_child(Some(&adw::ButtonContent::builder().icon_name("starred-symbolic").label("Add “app” to Favorites").build()));
    let manage = gtk::Button::builder().label("Edit Favorites…").css_classes(["flat"]).build();

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(300).css_classes(["shellship-favorites"]).build();
    content.append(&gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(460).build());
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&add);
    content.append(&manage);

    gtk::MenuButton::builder()
        .icon_name("starred-symbolic")
        .tooltip_text("Favorites")
        .popover(&gtk::Popover::builder().child(&content).build())
        .css_classes(["flat"])
        .build()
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
        image.set_icon_name(Some(crate::filetype::icon_for(e.name, e.is_dir, e.perms.contains('x'))));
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

fn activity_bar(transfers_toggle: &gtk::ToggleButton) -> gtk::Box {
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
    b.append(transfers_toggle);
    b
}
