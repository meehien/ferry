//! Main window: toolbar, sidebar, two tabbed panes, transfers, activity bar.
//! Every toolbar button and shortcut is a window action (`win.*`).

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::layout;
use crate::pane::{Ctx, Pane};
use crate::settings::{self, Change, ToolbarStyle};
use crate::vfs::Location;
use shellship_model::afterwards::{self, Ended, Then};
use shellship_model::sites;
use shellship_model::tablook::{Look, TabOptions};
use shellship_model::views::Group;

pub fn build(app: &adw::Application) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("ShellShip")
        .default_width(settings::get().window_size.0)
        .default_height(settings::get().window_size.1)
        .maximized(settings::get().window_maximized)
        // Minimum size, required with breakpoints (see toolbar::install).
        .width_request(layout::chars(90))
        .height_request(layout::lines(24))
        .build();

    let toolbar = adw::ToolbarView::new();

    let toasts = adw::ToastOverlay::new();
    let ctx = Ctx::new(&toasts);
    let s = settings::get();
    crate::fmt::apply(&s);
    Pane::new(&ctx);
    Pane::new(&ctx);
    restore_session(&ctx, &s);
    ctx.arrange();

    // The sidebar (favorites, servers, devices) is hidden by default: the
    // window is the two panes. win.show-sidebar (F9) shows it.
    let sidebar = crate::sidebar::build();
    sidebar.set_visible(false);
    let main = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&sidebar)
        .end_child(ctx.split())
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
    let (content, edges) = crate::toolbar::around(&toasts);
    toolbar.set_content(Some(&content));
    crate::toolbar::install(&window, &toolbar, edges);
    toolbar.add_bottom_bar(&crate::transfers::activity_bar());
    window.set_content(Some(&toolbar));

    install_actions(app, &window, &ctx, sidebar.upcast_ref(), &transfers);
    // SAFETY: read back with the same type in open_location.
    unsafe { window.set_data("shellship-ctx", ctx.clone()) };
    window.set_icon_name(Some("io.github.meehien.ShellShip"));

    // Backspace goes up a folder; Delete deletes (Shift: permanently). Bubble
    // phase: text fields get these keys first, and they still work when the
    // list is hidden (empty folder, error page).
    let keys = gtk::EventControllerKey::new();
    let c = ctx.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        use gtk::gdk::{Key, ModifierType};
        let plain = mods.difference(ModifierType::SHIFT_MASK).is_empty();
        match key {
            Key::BackSpace if mods.is_empty() => {
                if let Some(t) = c.active_tab() {
                    t.go_up();
                }
            }
            Key::Delete | Key::KP_Delete if plain => crate::fileops::delete(&c, mods.contains(ModifierType::SHIFT_MASK)),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    window.add_controller(keys);

    // Reload folders a finished job changed.
    let c = Rc::downgrade(&ctx);
    crate::jobs::on_refresh(move |loc| {
        if let Some(c) = c.upgrade() {
            c.refresh(loc);
        }
    });

    let (w, c) = (window.downgrade(), Rc::downgrade(&ctx));
    shellship_model::afterwards::listen(move |ended| {
        if let (Some(w), Some(c)) = (w.upgrade(), c.upgrade()) {
            all_done(&w, &c, ended);
        }
    });

    let c = ctx.clone();
    // Quitting: ask while transfers run (if wanted), then save the tabs and
    // close the server connections.
    let confirmed = Rc::new(std::cell::Cell::new(false));
    window.connect_close_request(move |w| {
        let question = crate::jobs::quit_question().filter(|_| settings::get().confirm_quit && !confirmed.get());
        if let Some((heading, body)) = question {
            let (w, confirmed) = (w.clone(), confirmed.clone());
            glib::spawn_future_local(async move {
                let d = adw::AlertDialog::builder().heading(heading).body(body).build();
                d.add_responses(&[("cancel", "Keep Running"), ("quit", "Quit")]);
                d.set_close_response("cancel");
                if d.choose_future(Some(&w)).await == "quit" {
                    confirmed.set(true);
                    w.close();
                }
            });
            return glib::Propagation::Stop;
        }
        // The window's size and maximized state, for the next start (either front end).
        let (width, height) = w.default_size();
        let maximized = w.is_maximized();
        settings::update(Change::Session, |s| {
            s.window_size = (width.clamp(400, 10000), height.clamp(300, 10000));
            s.window_maximized = maximized;
        });
        let session = c.session();
        let active = c.active_index() as u32;
        settings::update(Change::Session, |s| {
            s.session = session;
            s.active_pane = active;
        });
        crate::jobs::quit();
        crate::conn::close_all();
        crate::askpass::remove_socket();
        glib::Propagation::Proceed
    });
    let c = ctx.clone();
    glib::idle_add_local_once(move || c.active_pane().focus());
    window
}

/// The last transfer has ended.
fn all_done(window: &adw::ApplicationWindow, ctx: &Rc<Ctx>, ended: &Ended) {
    if !ended.text.is_empty() && !window.is_active() {
        let n = gio::Notification::new("ShellShip");
        n.set_body(Some(&ended.text));
        if ended.failed {
            n.set_priority(gio::NotificationPriority::High);
        }
        if let Some(app) = window.application() {
            app.send_notification(Some("transfers"), &n);
        }
    }
    if ended.then == Then::Disconnect {
        for s in crate::conn::online() {
            ctx.disconnect(&s);
        }
    }
    if !ended.then.waits() {
        return;
    }
    let (then, w, c) = (ended.then, window.clone(), ctx.clone());
    glib::spawn_future_local(async move {
        let (heading, body, now) = then.question(afterwards::SECONDS);
        let d = adw::AlertDialog::new(Some(&heading), Some(&body));
        d.add_responses(&[("cancel", "Cancel"), ("now", now)]);
        d.set_close_response("cancel");
        let left = std::cell::Cell::new(afterwards::SECONDS);
        let weak = d.downgrade();
        let timer = glib::timeout_add_seconds_local(1, move || {
            let Some(d) = weak.upgrade() else { return glib::ControlFlow::Continue };
            left.set(left.get().saturating_sub(1));
            d.set_body(&then.question(left.get()).1);
            if left.get() == 0 {
                // As if "now" was pressed.
                d.emit_by_name::<()>("response", &[&"now"]);
                d.force_close();
                return glib::ControlFlow::Continue;
            }
            glib::ControlFlow::Continue
        });
        let answer = d.choose_future(Some(&w)).await;
        timer.remove();
        if answer == "now"
            && let Err(e) = afterwards::power(then).await
        {
            c.toast(&e);
        }
    });
}

/// Tabs from the last run, or the home folder in both panes.
fn restore_session(ctx: &Rc<Ctx>, s: &settings::Settings) {
    for i in 0..2 {
        let pane = ctx.pane(i);
        let (tabs, selected) = if s.restore_session { s.session.get(i).cloned().unwrap_or_default() } else { Default::default() };
        if !pane.open_stored(&tabs) {
            pane.open_tab(Location::home());
            continue;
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
    // Shown at once when the last run left some.
    let left = !crate::jobs::jobs().is_empty();
    transfers.set_reveal_child(left);
    window.add_action(&toggle_action("show-transfers", left, move |v| t.set_reveal_child(v)));
    let c = ctx.clone();
    let hidden = toggle_action("show-hidden", true, move |on| c.change_view(|v| v.show_hidden = on));
    window.add_action(&hidden);
    // How the active tab's folder is shown (shellship_model::views).
    let choice = |name: &str, change: fn(&Rc<Ctx>, &str)| {
        let a = gio::SimpleAction::new_stateful(name, Some(glib::VariantTy::STRING), &"".to_variant());
        let c = ctx.clone();
        a.connect_change_state(move |_, v| {
            if let Some(v) = v.and_then(|v| v.str()) {
                change(&c, v);
            }
        });
        window.add_action(&a);
        a
    };
    let mode = choice("view-mode", |c, id| c.change_view(|v| v.mode = id.into()));
    let group = choice("group-by", |c, id| c.change_view(|v| v.group = Group::parse(id)));
    let sort = choice("sort-by", |c, id| {
        if let Some(t) = c.active_tab() {
            t.sort_by(id, t.view().descending);
        }
    });
    let order = choice("sort-order", |c, id| {
        if let Some(t) = c.active_tab() {
            t.sort_by(&t.view().sort, id == "descending");
        }
    });
    let pinned = toggle_action("pin-tab", false, {
        let c = ctx.clone();
        move |on| {
            if let Some(t) = c.active_tab() {
                t.set_tab_look(Look { pinned: on, ..t.tab_look() });
            }
        }
    });
    window.add_action(&pinned);
    let favorite = ["favorite-connection", "unfavorite-connection"].map(|name| gio::SimpleAction::new(name, None));
    for (a, on) in favorite.iter().zip([true, false]) {
        let c = ctx.clone();
        a.connect_activate(move |_, _| {
            if let Some(s) = c.active_tab().and_then(|t| t.loc.borrow().server().cloned()) {
                sites::set_favorite(&s, on);
            }
        });
        window.add_action(a);
    }
    let weak = Rc::downgrade(ctx);
    let show_favorite = move || {
        let Some(c) = weak.upgrade() else { return false };
        let is = c.active_tab().and_then(|t| t.loc.borrow().server().map(sites::is_favorite));
        favorite[0].set_enabled(is == Some(false));
        favorite[1].set_enabled(is == Some(true));
        true
    };
    let show = show_favorite.clone();
    settings::listen(move |change| change != Change::Favorites || show());
    // What the search field has.
    let narrow = gio::SimpleAction::new_stateful("narrow", Some(glib::VariantTy::STRING), &"".to_variant());
    let c = ctx.clone();
    narrow.connect_change_state(move |_, v| {
        if let (Some(t), Some(text)) = (c.active_tab(), v.and_then(|v| v.str())) {
            t.set_filter(text);
        }
    });
    window.add_action(&narrow);
    let weak = Rc::downgrade(ctx);
    ctx.follow(move |v, tab| {
        show_favorite();
        if let Some(t) = weak.upgrade().and_then(|c| c.active_tab()) {
            narrow.set_state(&t.filter().to_variant());
        }
        pinned.set_state(&tab.pinned.to_variant());
        hidden.set_state(&v.show_hidden.to_variant());
        for (a, now) in [(&mode, v.mode.as_str()), (&group, v.group.id()), (&sort, &v.sort), (&order, if v.descending { "descending" } else { "ascending" })] {
            a.set_state(&now.to_variant());
        }
    });
    let w = window.clone();
    add(window, ctx, "view-options", with_tab(move |t| crate::viewoptions::dialog(t).present(Some(&w))));

    let status = toggle_action("show-status-bar", settings::get().status_bar, |on| {
        if settings::get().status_bar != on {
            settings::update(Change::Layout, |s| s.status_bar = on);
        }
    });
    window.add_action(&status);

    // Where the panes are.
    let layout = choice("panes", |_, id| {
        if settings::get().panes != id {
            settings::update(Change::Layout, |s| s.panes = id.into());
        }
    });
    layout.set_state(&settings::get().panes.to_variant());
    settings::listen(move |change| {
        if change == Change::Layout {
            layout.set_state(&settings::get().panes.to_variant());
            status.set_state(&settings::get().status_bar.to_variant());
        }
        true
    });
    add(window, ctx, "swap-panes", |c| c.swap());
    let c = ctx.clone();
    window.add_action(&toggle_action("mark-differences", false, move |on| c.mark_differences(on)));
    add(window, ctx, "filter", with_tab(|t| t.toggle_filter()));

    // Toolbar label style, shared by the right-click menu and the settings.
    let style = gio::SimpleAction::new_stateful("toolbar-style", Some(glib::VariantTy::STRING), &settings::get().toolbar.style.id().to_variant());
    style.connect_change_state(|a, v| {
        if let Some(id) = v.and_then(|v| v.str().map(String::from)) {
            a.set_state(&id.to_variant());
            let want = ToolbarStyle::parse(&id);
            if settings::get().toolbar.style != want {
                settings::update(Change::Toolbar, |s| s.toolbar.set_style(want));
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

    // Which bars there are, and where the toolbar is.
    let on = |id: &'static str, option: &'static str| {
        let now = move || shellship_model::options::get(option).unwrap_or_default();
        let a = toggle_action(id, now() == "true", move |on| drop(shellship_model::options::set(option, if on { "true" } else { "false" })));
        window.add_action(&a);
        let weak = a.downgrade();
        settings::listen(move |change| {
            let Some(a) = weak.upgrade() else { return false };
            if change == Change::Toolbar {
                a.set_state(&(now() == "true").to_variant());
            }
            true
        });
    };
    on("show-toolbar", "toolbar-shown");
    on("show-menu-bar", "gtk-menu-bar");
    let place = gio::SimpleAction::new_stateful("toolbar-position", Some(glib::VariantTy::STRING), &settings::get().toolbar.position.to_variant());
    place.connect_change_state(|_, v| {
        if let Some(id) = v.and_then(|v| v.str()) {
            settings::update(Change::Toolbar, |s| {
                s.toolbar.position = id.into();
                s.toolbar.visible = true;
            });
        }
    });
    let weak = place.downgrade();
    settings::listen(move |change| {
        let Some(a) = weak.upgrade() else { return false };
        if change == Change::Toolbar {
            a.set_state(&settings::get().toolbar.position.to_variant());
        }
        true
    });
    window.add_action(&place);

    // Navigation.
    add(window, ctx, "back", with_tab(|t| t.go_back()));
    add(window, ctx, "forward", with_tab(|t| t.go_forward()));
    add(window, ctx, "go-up", with_tab(|t| t.go_up()));
    add(window, ctx, "reload", with_tab(|t| t.reload_now()));
    add(window, ctx, "go-home", with_tab(|t| t.navigate(Location::home())));
    add(window, ctx, "new-tab", |c| {
        let loc = c.active_tab().map(|t| t.loc.borrow().clone()).unwrap_or_else(Location::home);
        c.active_pane().open_tab(loc);
    });
    add(window, ctx, "close-tab", |c| c.active_pane().close_current());
    add(window, ctx, "close-other-tabs", |c| c.active_pane().close_others());
    add(window, ctx, "duplicate-tab", |c| {
        if let Some(t) = c.active_tab() {
            let loc = t.loc.borrow().clone();
            c.active_pane().open_tab_as(Look { pinned: false, ..t.tab_look() }, loc);
        }
    });
    add(window, ctx, "tab-options", |c| {
        if let Some(t) = c.active_tab() {
            let loc = t.loc.borrow().clone();
            crate::toolwin::present(c, TabOptions::open(&loc, t.tab_look(), move |look| t.set_tab_look(look)));
        }
    });
    add(window, ctx, "tab-to-other", |c| {
        if let Some(t) = c.active_tab() {
            let loc = t.loc.borrow().clone();
            c.other().open_tab(loc);
        }
    });
    // The selected folders, or this one.
    add(window, ctx, "open-in-new-tab", |c| {
        for to in folders(c) {
            c.active_pane().open_tab(to);
        }
    });
    add(window, ctx, "open-in-other", |c| {
        let mut all = folders(c).into_iter();
        if let (Some(to), Some(t)) = (all.next(), c.other().current()) {
            t.navigate(to);
        }
        for to in all {
            c.other().open_tab(to);
        }
    });
    let open = gio::SimpleAction::new("open-location", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    open.connect_activate(move |_, v| {
        let Some(loc) = v.and_then(|v| v.str().map(String::from)).and_then(|s| Location::decode(&s)) else { return };
        // Same device: go there in the current tab. Another server (or this
        // computer from a server tab) opens a tab, so the open connections stay.
        match c.active_tab() {
            Some(t) if t.loc.borrow().server() == loc.server() => t.navigate(loc),
            _ => {
                c.active_pane().open_tab(loc);
            }
        }
    });
    window.add_action(&open);
    // From the tab bar's "+": always a new tab.
    let open_tab = gio::SimpleAction::new("open-location-tab", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    open_tab.connect_activate(move |_, v| {
        if let Some(loc) = v.and_then(|v| v.str().map(String::from)).and_then(|s| Location::decode(&s)) {
            c.active_pane().open_tab(loc);
        }
    });
    window.add_action(&open_tab);

    // Servers.
    let w = window.clone();
    add(window, ctx, "connect", move |c| crate::connect::quick(c).present(Some(&w)));
    let w = window.clone();
    add(window, ctx, "manage-connections", move |c| crate::connect::dialog(c, None).present(Some(&w)));
    let w = window.clone();
    add(window, ctx, "connection-settings", move |c| match c.active_tab().and_then(|t| t.loc.borrow().server().cloned()) {
        Some(s) => crate::connect::dialog(c, Some(&s.label())).present(Some(&w)),
        None => c.toast("This tab is not on a server"),
    });
    let w = window.clone();
    add(window, ctx, "server-information", move |c| match c.active_tab().and_then(|t| t.loc.borrow().server().cloned()) {
        Some(s) => crate::serverinfo::dialog(s).present(Some(&w)),
        None => c.toast("This tab is not on a server"),
    });
    let edit = gio::SimpleAction::new("edit-connection", Some(glib::VariantTy::STRING));
    let (w, c) = (window.clone(), ctx.clone());
    edit.connect_activate(move |_, v| {
        if let Some(label) = v.and_then(|v| v.str()) {
            crate::connect::dialog(&c, Some(label)).present(Some(&w));
        }
    });
    window.add_action(&edit);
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
            let on = !crate::favorites::is_favorite(&loc);
            crate::favorites::set_favorite(&loc, on);
            c.toast(&format!("{} “{}” {} Favorites", if on { "Added" } else { "Removed" }, loc.name(), if on { "to" } else { "from" }));
        }
    });
    let remove = gio::SimpleAction::new("remove-favorite", Some(glib::VariantTy::STRING));
    remove.connect_activate(|_, v| {
        if let Some(loc) = v.and_then(|v| v.str().map(String::from)).and_then(|s| Location::decode(&s)) {
            crate::favorites::set_favorite(&loc, false);
        }
    });
    window.add_action(&remove);
    let edit = gio::SimpleAction::new("edit-favorite", Some(glib::VariantTy::STRING));
    let w = window.clone();
    edit.connect_activate(move |_, v| {
        if let Some(loc) = v.and_then(|v| v.str().map(String::from)).and_then(|s| Location::decode(&s)) {
            crate::favorites::edit_dialog(&w, loc);
        }
    });
    window.add_action(&edit);

    // Dialogs.
    let w = window.clone();
    add(window, ctx, "preferences", move |ctx| crate::prefs::dialog(ctx, None).present(Some(&w)));
    let w = window.clone();
    add(window, ctx, "edit-commands", move |ctx| crate::prefs::dialog(ctx, Some("commands")).present(Some(&w)));
    let command = gio::SimpleAction::new("run-command", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    command.connect_activate(move |_, v| {
        if let Some(id) = v.and_then(|v| v.str()) {
            crate::edit::run_command(&c, id);
        }
    });
    window.add_action(&command);
    let w = window.clone();
    add(window, ctx, "customize-toolbar", move |_| crate::toolbar::customize_dialog().present(Some(&w)));
    let w = window.clone();
    add(window, ctx, "about", move |_| {
        use shellship_model::about;
        adw::AboutDialog::builder()
            .application_name("ShellShip")
            .application_icon("io.github.meehien.ShellShip")
            .version(about::VERSION)
            .comments(about::WHAT)
            .developer_name(about::AUTHOR)
            .copyright(about::COPYRIGHT)
            .website(about::HOME)
            .license_type(gtk::License::Gpl30)
            .build()
            .present(Some(&w));
    });

    // File operations.
    add(window, ctx, "copy-to-other", |c| crate::fileops::copy_to_other(c, false));
    add(window, ctx, "copy-with-options", crate::fileops::copy_with_options);
    add(window, ctx, "move-to-other", |c| crate::fileops::copy_to_other(c, true));
    add(window, ctx, "copy-to", |c| crate::fileops::copy_to(c, false));
    add(window, ctx, "move-to", |c| crate::fileops::copy_to(c, true));
    add(window, ctx, "open-with", crate::fileops::open_with);
    add(window, ctx, "delete", |c| crate::fileops::delete(c, false));
    add(window, ctx, "new-folder", crate::fileops::new_folder);
    add(window, ctx, "rename", crate::fileops::rename);
    add(window, ctx, "duplicate", crate::fileops::duplicate);
    add(window, ctx, "new-file", crate::fileops::new_file);
    add(window, ctx, "new-folder-with", crate::fileops::new_folder_with);
    add(window, ctx, "new-link", crate::fileops::new_link);
    add(window, ctx, "change-link", crate::fileops::change_link);
    add(window, ctx, "show-original", crate::fileops::show_original);
    add(window, ctx, "find", |c| {
        if let Some(t) = c.active_tab() {
            crate::toolwin::present(c, shellship_model::finder::Finder::open(&t.loc.borrow()));
        }
    });
    add(window, ctx, "compare", crate::fileops::compare);
    add(window, ctx, "compress", crate::fileops::compress);
    add(window, ctx, "extract", crate::fileops::extract);
    add(window, ctx, "clipboard-copy", |c| crate::fileops::to_clipboard(c, false));
    add(window, ctx, "clipboard-cut", |c| crate::fileops::to_clipboard(c, true));
    add(window, ctx, "clipboard-paste", crate::fileops::paste);

    // Terminal and editor.
    add(window, ctx, "terminal", |c| {
        let Some(t) = c.active_tab() else { return };
        let loc = t.loc.borrow().clone();
        if let Err(e) = crate::terminal::open(&loc) {
            c.toast(&e);
        }
    });
    for (name, with) in [("edit", crate::edit::With::Editor), ("open-default", crate::edit::With::DefaultApp)] {
        add(window, ctx, name, move |c| {
            let Some(t) = c.active_tab() else { return };
            let files: Vec<_> = t.selected_entries().into_iter().filter(|e| !e.is_dir).collect();
            if files.is_empty() {
                c.toast("Select a file to open");
                return;
            }
            let dir = t.loc.borrow().clone();
            crate::edit::open(c, files.iter().map(|f| dir.join(&f.name)).collect(), with.clone());
        });
    }
    add(window, ctx, "open-vscode", |c| {
        if let Some(t) = c.active_tab() {
            let loc = t.loc.borrow().clone();
            crate::edit::open_folder_in_vscode(c, &loc);
        }
    });

    // SSH keys.
    let w = window.clone();
    add(window, ctx, "ssh-keys", move |c| {
        let server = c.active_tab().and_then(|t| t.loc.borrow().server().cloned());
        crate::keysui::dialog(server).present(Some(&w));
    });

    // M5: compare and sync, info, and helpers for the context menu.
    add(window, ctx, "sync", |c| {
        let (Some(l), Some(r), Some(t)) = (c.pane(0).current(), c.pane(1).current(), c.active_tab()) else { return };
        let selected = t.selected_entries().into_iter().map(|e| e.name).collect();
        let (l, r) = (l.loc.borrow().clone(), r.loc.borrow().clone());
        crate::toolwin::present(c, shellship_model::sync::Sync::open(&l, &r, selected));
    });
    add(window, ctx, "saved", |c| crate::toolwin::present(c, shellship_model::saved::Saved::open()));
    add(window, ctx, "get-info", crate::info::dialog);
    add(window, ctx, "checksums", crate::checksums::dialog);
    add(window, ctx, "open-selected", with_tab(|t| t.open_selected()));
    add(window, ctx, "copy-path", |c| {
        let Some(t) = c.active_tab() else { return };
        let dir = t.loc.borrow().clone();
        let sel = t.selected_entries();
        let text = if sel.is_empty() { dir.display() } else { sel.iter().map(|e| dir.join(&e.name).display()).collect::<Vec<_>>().join("\n") };
        gtk::gdk::Display::default().expect("display").clipboard().set_text(&text);
        c.toast(if sel.len() > 1 { "Paths copied" } else { "Path copied" });
    });
    add(window, ctx, "copy-name", |c| {
        let Some(t) = c.active_tab() else { return };
        let mut names: Vec<_> = t.selected_entries().into_iter().map(|e| e.name).collect();
        if names.is_empty() {
            names.push(t.loc.borrow().name());
        }
        gtk::gdk::Display::default().expect("display").clipboard().set_text(&names.join("\n"));
        c.toast(if names.len() > 1 { "Names copied" } else { "Name copied" });
    });
    add(window, ctx, "copy-url", |c| {
        let Some(t) = c.active_tab() else { return };
        let dir = t.loc.borrow().clone();
        let mut urls: Vec<_> = t.selected_entries().iter().map(|e| dir.join(&e.name).uri()).collect();
        if urls.is_empty() {
            urls.push(dir.uri());
        }
        gtk::gdk::Display::default().expect("display").clipboard().set_text(&urls.join("\n"));
        c.toast(if urls.len() > 1 { "URLs copied" } else { "URL copied" });
    });
    let c = ctx.clone();
    window.add_action(&toggle_action("sync-browsing", false, move |v| {
        c.sync_browsing.set(v);
        c.toast(if v { "Sync Browsing on: entering a folder in one pane enters it in the other" } else { "Sync Browsing off" });
    }));
    // Tags.
    let toggle_tag = gio::SimpleAction::new("toggle-tag", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    toggle_tag.connect_activate(move |_, v| {
        let (Some(tag), Some(t)) = (v.and_then(|v| v.str().map(String::from)), c.active_tab()) else { return };
        let dir = t.loc.borrow().clone();
        let Location::Local(base) = dir else {
            c.toast("Tags are for local files (servers keep no tags over SFTP)");
            return;
        };
        let paths: Vec<std::path::PathBuf> = t.selected_entries().iter().map(|e| base.join(&e.name)).collect();
        match crate::tags::toggle(&paths, &tag) {
            Ok(_) => t.reload(),
            Err(e) => c.toast(&format!("Can't tag: {e}")),
        }
    });
    window.add_action(&toggle_tag);
    let filter_tag = gio::SimpleAction::new("filter-tag", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    filter_tag.connect_activate(move |_, v| {
        let tag = v.and_then(|v| v.str().map(String::from));
        let same = c.active_tab().is_some_and(|t| t.narrow.borrow().tag == tag);
        let label = tag.as_deref().and_then(|t| crate::tags::COLOURS.iter().find(|(id, _)| *id == t)).map(|(_, l)| *l).unwrap_or("");
        if same || tag.is_none() {
            c.set_tag_filter(None);
            c.toast("Showing all items");
        } else {
            c.set_tag_filter(tag.clone());
            c.toast(&format!("Showing only items tagged {label}. Click the tag again to show all."));
        }
    });
    window.add_action(&filter_tag);

    // Preview, Quick Open, Select by Pattern, workspaces.
    add(window, ctx, "preview", crate::preview::preview);
    add(window, ctx, "quick-open", |c| crate::quickopen::open(c, ""));
    add(window, ctx, "focus-pane", with_tab(|t| t.focus()));
    let named = gio::SimpleAction::new("find-named", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    named.connect_activate(move |_, v| {
        if let (Some(t), Some(name)) = (c.active_tab(), v.and_then(|v| v.str())) {
            crate::toolwin::present(&c, shellship_model::finder::Finder::named(&t.loc.borrow(), name));
        }
    });
    window.add_action(&named);
    add(window, ctx, "quick-select", crate::quickopen::quick_select);
    add(window, ctx, "select-all", with_tab(|t| t.select_all()));
    add(window, ctx, "delete-permanently", |c| crate::fileops::delete(c, true));
    add(window, ctx, "select-invert", with_tab(|t| t.invert_selection()));
    add(window, ctx, "workspaces", crate::workspaces::dialog);
    let w = window.clone();
    add(window, ctx, "show-log", move |_| crate::logwin::show(&w));
    let w = window.clone();
    add(window, ctx, "quit", move |_| w.close());
    let w = window.clone();
    add(window, ctx, "shortcuts", move |c| crate::shortcuts::dialog(c).present(Some(&w)));


    crate::actions::follow_keys(app);
    crate::commands::install_shortcuts(app);
}

/// The selected folders of the active tab, or its own.
fn folders(ctx: &Rc<Ctx>) -> Vec<Location> {
    let Some(t) = ctx.active_tab() else { return Vec::new() };
    let here = t.loc.borrow().clone();
    let all: Vec<Location> = t.selected_entries().iter().filter(|e| e.is_dir).map(|e| here.join(&e.name)).collect();
    if all.is_empty() { vec![here] } else { all }
}

/// What divides the two panes.
pub fn panes() -> gtk::Paned {
    let split = gtk::Paned::builder().resize_start_child(true).resize_end_child(true).css_classes(["shellship-panes"]).build();
    equal_split(&split);
    split
}

/// Two equal panes are the default view: split 50/50 once the window has its
/// size, re-centre on a double-click on the divider, and snap to the middle
/// when dragged near it. The same when they come to be one above the other.
fn equal_split(split: &gtk::Paned) {
    let done = Rc::new(std::cell::Cell::new(None));
    split.connect_notify_local(Some("max-position"), move |p, _| {
        if done.get() != Some(p.orientation()) && p.max_position() > 0 {
            done.set(Some(p.orientation()));
            p.set_position(p.max_position() / 2);
        }
    });
    let click = gtk::GestureClick::new();
    click.connect_pressed(|gesture, n, x, y| {
        let Some(p) = gesture.widget().and_downcast::<gtk::Paned>() else { return };
        // Only the handle area: within a few pixels of the current position.
        let at = if p.orientation() == gtk::Orientation::Vertical { y } else { x };
        if n == 2 && (at - p.position() as f64).abs() <= 6.0 {
            p.set_position(p.max_position() / 2);
        }
    });
    split.add_controller(click);
    // Dragged near the middle: snap to it.
    split.connect_position_notify(|p| {
        let mid = p.max_position() / 2;
        if p.max_position() > 0 && p.position() != mid && (p.position() - mid).abs() < 28 {
            p.set_position(mid);
        }
    });
}


/// Open `loc` in a new tab of the active pane (command line, D-Bus, Open With).
pub fn open_location(window: &adw::ApplicationWindow, loc: Location) {
    // SAFETY: set in build() with this type.
    if let Some(ctx) = unsafe { window.data::<Rc<Ctx>>("shellship-ctx") } {
        let ctx = unsafe { ctx.as_ref() }.clone();
        ctx.active_pane().open_tab(loc);
    }
}
