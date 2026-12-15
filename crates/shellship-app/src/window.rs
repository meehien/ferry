//! Main window: toolbar, sidebar, two tabbed panes, transfers, activity bar.
//! Every toolbar button and shortcut is a window action (`win.*`).

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::pane::{Ctx, Pane};
use crate::settings::{self, Change, ToolbarStyle};
use crate::vfs::Location;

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

    let toasts = adw::ToastOverlay::new();
    let ctx = Ctx::new(&toasts);
    let s = settings::get();
    ctx.show_hidden.set(s.show_hidden);
    let left = Pane::new(&ctx, 0);
    let right = Pane::new(&ctx, 1);
    restore_session(&ctx, &s);

    let split = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&left.root)
        .end_child(&right.root)
        .resize_start_child(true)
        .resize_end_child(true)
        .css_classes(["shellship-panes"])
        .build();
    equal_split(&split);

    // The sidebar (favorites, servers, devices) is hidden by default: the
    // window is the two panes. win.show-sidebar (F9) shows it.
    let sidebar = crate::sidebar::build();
    sidebar.set_visible(false);
    let main = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&sidebar)
        .end_child(&split)
        .resize_start_child(false)
        .shrink_start_child(false)
        .position(230)
        .css_classes(["shellship-main"])
        .build();

    // Panes on top, the transfers panel (hidden until toggled) above the activity bar.
    let transfers = crate::transfers::dock();
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    main.set_vexpand(true);
    body.append(&main);
    body.append(&transfers);
    toasts.set_child(Some(&body));
    toolbar.set_content(Some(&toasts));
    toolbar.add_bottom_bar(&activity_bar());
    window.set_content(Some(&toolbar));

    install_actions(app, &window, &ctx, sidebar.upcast_ref(), &transfers);

    // Backspace goes up a folder. Bubble phase: text fields get the key first,
    // and it still works when the list is hidden (empty folder, error page).
    let keys = gtk::EventControllerKey::new();
    let c = ctx.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        if key == gtk::gdk::Key::BackSpace && mods.is_empty()
            && let Some(t) = c.active_tab() {
                t.go_up();
                return glib::Propagation::Stop;
            }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);

    let c = ctx.clone();
    window.connect_close_request(move |_| {
        let session = c.session();
        let active = c.active_index() as u32;
        settings::update(Change::Session, |s| {
            s.session = session;
            s.active_pane = active;
        });
        crate::conn::close_all();
        crate::askpass::remove_socket();
        glib::Propagation::Proceed
    });
    let c = ctx.clone();
    glib::idle_add_local_once(move || c.active_pane().focus());
    window
}

/// Tabs from the last run, or the home folder in both panes.
fn restore_session(ctx: &Rc<Ctx>, s: &settings::Settings) {
    for i in 0..2 {
        let pane = ctx.pane(i);
        let (tabs, selected) = s.session.get(i).cloned().unwrap_or_default();
        let locations: Vec<Location> = tabs.iter().filter_map(|t| Location::decode(t)).collect();
        if locations.is_empty() {
            pane.open_tab(Location::home());
            continue;
        }
        for loc in locations {
            pane.open_tab(loc);
        }
        if selected < pane.view.n_pages() as u32 {
            pane.view.set_selected_page(&pane.view.nth_page(selected as i32));
        }
    }
    ctx.activate(s.active_pane as usize);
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

/// A plain action that runs `f` with the window state.
fn add(window: &adw::ApplicationWindow, ctx: &Rc<Ctx>, name: &str, f: impl Fn(&Rc<Ctx>) + 'static) {
    let a = gio::SimpleAction::new(name, None);
    let c = ctx.clone();
    a.connect_activate(move |_, _| f(&c));
    window.add_action(&a);
}

fn with_tab(f: impl Fn(&Rc<crate::pane::Tab>) + 'static) -> impl Fn(&Rc<Ctx>) + 'static {
    move |c: &Rc<Ctx>| {
        if let Some(t) = c.active_tab() {
            f(&t);
        }
    }
}

fn install_actions(app: &adw::Application, window: &adw::ApplicationWindow, ctx: &Rc<Ctx>, sidebar: &gtk::Widget, transfers: &gtk::Revealer) {
    let s = sidebar.clone();
    window.add_action(&toggle_action("show-sidebar", false, move |v| s.set_visible(v)));
    let t = transfers.clone();
    window.add_action(&toggle_action("show-transfers", false, move |v| t.set_reveal_child(v)));
    let c = ctx.clone();
    window.add_action(&toggle_action("show-hidden", ctx.show_hidden.get(), move |v| {
        c.set_show_hidden(v);
        settings::update(Change::Session, |s| s.show_hidden = v);
    }));

    let view_mode = gio::SimpleAction::new_stateful("view-mode", Some(glib::VariantTy::STRING), &"list".to_variant());
    let c = ctx.clone();
    view_mode.connect_change_state(move |a, v| {
        if let Some(v) = v {
            if v.str() != Some("list") {
                c.toast("Icon and column views arrive in M5");
                return;
            }
            a.set_state(v);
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

    // Navigation.
    add(window, ctx, "back", with_tab(|t| t.go_back()));
    add(window, ctx, "forward", with_tab(|t| t.go_forward()));
    add(window, ctx, "go-up", with_tab(|t| t.go_up()));
    add(window, ctx, "reload", with_tab(|t| t.reload()));
    add(window, ctx, "go-home", with_tab(|t| t.navigate(Location::home())));
    add(window, ctx, "new-tab", |c| {
        let loc = c.active_tab().map(|t| t.loc.borrow().clone()).unwrap_or_else(Location::home);
        c.active_pane().open_tab(loc);
    });
    add(window, ctx, "close-tab", |c| c.active_pane().close_current());
    let open = gio::SimpleAction::new("open-location", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    open.connect_activate(move |_, v| {
        let Some(loc) = v.and_then(|v| v.str().map(String::from)).and_then(|s| Location::decode(&s)) else { return };
        match c.active_tab() {
            Some(t) => t.navigate(loc),
            None => {
                c.active_pane().open_tab(loc);
            }
        }
    });
    window.add_action(&open);

    // Servers.
    let w = window.clone();
    add(window, ctx, "connect", move |c| crate::connect::dialog(c).present(Some(&w)));
    add(window, ctx, "disconnect", |c| {
        let server = c.active_tab().and_then(|t| t.loc.borrow().server().cloned());
        match server {
            Some(s) => c.disconnect(&s),
            None => c.toast("This tab is not on a server"),
        }
    });

    // Favorites.
    add(window, ctx, "add-favorite", |c| {
        if let Some(t) = c.active_tab() {
            let loc = t.loc.borrow().clone();
            crate::favorites::set_favorite(&loc, true);
            c.toast(&format!("Added “{}” to Favorites", loc.name()));
        }
    });
    let remove = gio::SimpleAction::new("remove-favorite", Some(glib::VariantTy::STRING));
    remove.connect_activate(|_, v| {
        if let Some(loc) = v.and_then(|v| v.str().map(String::from)).and_then(|s| Location::decode(&s)) {
            crate::favorites::set_favorite(&loc, false);
        }
    });
    window.add_action(&remove);

    // Dialogs.
    let w = window.clone();
    add(window, ctx, "preferences", move |_| crate::prefs::dialog().present(Some(&w)));
    let w = window.clone();
    add(window, ctx, "customize-toolbar", move |_| crate::toolbar::customize_dialog().present(Some(&w)));
    let w = window.clone();
    add(window, ctx, "about", move |_| {
        adw::AboutDialog::builder()
            .application_name("ShellShip")
            .application_icon("network-server-symbolic")
            .version(env!("CARGO_PKG_VERSION"))
            .comments("Dual-pane SFTP and SCP file manager over OpenSSH")
            .license_type(gtk::License::Gpl30)
            .build()
            .present(Some(&w));
    });

    // Not built yet: say which milestone brings them.
    for (name, label, milestone) in [
        ("new-folder", "New folder", "M2"),
        ("delete", "Delete", "M2"),
        ("get-info", "Get info", "M2"),
        ("copy-to-other", "Copy", "M2"),
        ("move-to-other", "Move", "M2"),
        ("terminal", "Terminal", "M3"),
        ("edit", "Edit in editor", "M3"),
        ("sync", "Sync", "M5"),
    ] {
        let text = format!("{label} arrives in {milestone}");
        add(window, ctx, name, move |c| c.toast(&text));
    }

    for (action, accels) in [
        ("win.show-sidebar", &["F9"][..]),
        ("win.show-transfers", &["<Control><Shift>t"]),
        ("win.preferences", &["<Control>comma"]),
        ("win.show-hidden", &["<Control>h"]),
        ("win.reload", &["<Control>r"]),
        ("win.new-tab", &["<Control>t"]),
        ("win.close-tab", &["<Control>w"]),
        ("win.connect", &["<Control>k"]),
        ("win.back", &["<Alt>Left"]),
        ("win.forward", &["<Alt>Right"]),
        ("win.go-up", &["<Alt>Up"]),
        ("win.go-home", &["<Alt>Home"]),
        ("win.add-favorite", &["<Control>d"]),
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

// ---- activity bar ----------------------------------------------------------

fn activity_bar() -> gtk::Box {
    let b = gtk::Box::builder().spacing(10).css_classes(["activitybar"]).build();
    if crate::transfers::demo() {
        b.append(&adw::Spinner::builder().width_request(16).height_request(16).build());
        b.append(&gtk::Label::builder().label("Uploading release-2026-12-14.tar.gz to prod-web").css_classes(["what"]).build());
        b.append(&gtk::ProgressBar::builder().fraction(0.62).valign(gtk::Align::Center).width_request(260).build());
        b.append(&gtk::Label::builder().label("30.2 of 48.8 MB  ·  112 MB/s  ·  4 connections  ·  0:00 left").css_classes(["meta"]).build());
        b.append(&gtk::Box::builder().hexpand(true).build());
        b.append(&gtk::Label::builder().label("2 queued").css_classes(["meta"]).build());
        b.append(&gtk::Button::builder().icon_name("media-playback-pause-symbolic").tooltip_text("Pause all transfers").css_classes(["flat"]).build());
    } else {
        b.append(&gtk::Image::builder().icon_name("shellship-done-symbolic").css_classes(["dim-label"]).build());
        b.append(&gtk::Label::builder().label("No transfers").css_classes(["meta"]).build());
        b.append(&gtk::Box::builder().hexpand(true).build());
    }
    b.append(&gtk::ToggleButton::builder().icon_name("shellship-activities-symbolic").tooltip_text("Transfers (Ctrl+Shift+T)").action_name("win.show-transfers").css_classes(["flat"]).build());
    b
}
