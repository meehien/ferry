//! The SSH Keys window (Ctrl+Shift+K): your keys, the agent, and
//! known_hosts; New Key, Install on Server, passphrases.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use shellship_model::keystore::{self, State};
use shellship_model::sites;

use crate::layout;
use crate::keys::{self, Key, KeyType};
use crate::vfs::Server;

struct Ui {
    dialog: adw::Dialog,
    toasts: adw::ToastOverlay,
    list: gtk::ListBox,
    /// The keys in the list, a row for each.
    keys: RefCell<Vec<Row>>,
    /// Keys whose passphrase is in the keyring, by their id.
    saved: RefCell<HashSet<String>>,
    use_for: gtk::Button,
    more: gtk::MenuButton,
    /// The list is being filled: its selection is not the user's.
    filling: Cell<bool>,
    store_group: adw::PreferencesGroup,
    agent_group: adw::PreferencesGroup,
    hosts_group: adw::PreferencesGroup,
    search: gtk::SearchEntry,
    /// Rows added to the groups, so a refresh can remove them.
    rows: RefCell<Vec<(adw::PreferencesGroup, gtk::Widget)>>,
    /// The server to preselect in Install on Server.
    server: Option<Server>,
}

#[derive(Clone)]
struct Row {
    key: Key,
    in_agent: bool,
    saved: gtk::Label,
}

impl Ui {
    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(4).build());
    }

    fn add(&self, group: &adw::PreferencesGroup, w: &impl IsA<gtk::Widget>) {
        group.add(w);
        self.rows.borrow_mut().push((group.clone(), w.clone().upcast()));
    }

    fn selected(&self) -> Option<Row> {
        let i = self.list.selected_row()?.index();
        self.keys.borrow().get(i as usize).cloned()
    }

    fn is_saved(&self, key: &Key) -> bool {
        self.saved.borrow().contains(&key.id())
    }

    fn state(&self) {
        let row = self.selected();
        self.use_for.set_sensitive(row.as_ref().is_some_and(|r| r.key.is_usable()));
        self.more.set_sensitive(row.is_some());
    }

    fn window(&self) -> Option<gtk::Window> {
        self.dialog.root().and_downcast()
    }
}

pub fn dialog(server: Option<Server>) -> adw::Dialog {
    let keys_page = adw::PreferencesPage::new();
    let keys_group = adw::PreferencesGroup::builder().title("Your Keys").build();
    let list = gtk::ListBox::builder().css_classes(["boxed-list", "shellship-keys"]).build();
    list.set_placeholder(Some(&gtk::Label::builder().label("No keys yet").css_classes(["dim-label"]).margin_top(layout::units(2)).margin_bottom(layout::units(2)).build()));
    keys_group.add(&list);
    let agent_group = adw::PreferencesGroup::builder().title("SSH Agent").build();
    let store_group = adw::PreferencesGroup::builder().title("Key Store").build();
    keys_page.add(&keys_group);
    keys_page.add(&store_group);
    keys_page.add(&agent_group);

    let button = |text: &str| gtk::Button::builder().label(text).build();
    let (import, new_key, use_for) = (button("Import…"), button("New Key…"), button("Use For…"));
    let more = gtk::MenuButton::builder().label("More").build();
    let keys_view = adw::ToolbarView::builder().content(&keys_page).bottom_bar_style(adw::ToolbarStyle::RaisedBorder).build();
    keys_view.add_bottom_bar(&layout::bottom(&[import.upcast_ref(), new_key.upcast_ref(), use_for.upcast_ref(), more.upcast_ref()], &[]));

    let hosts_page = adw::PreferencesPage::new();
    let hosts_group = adw::PreferencesGroup::builder().title("Known Hosts").build();
    let search = gtk::SearchEntry::builder().placeholder_text("Filter by host or fingerprint").margin_bottom(layout::units(2)).build();
    let filter_box = adw::PreferencesGroup::new();
    filter_box.add(&search);
    hosts_page.add(&filter_box);
    hosts_page.add(&hosts_group);

    let stack = adw::ViewStack::new();
    stack.add_titled_with_icon(&keys_view, Some("keys"), "Keys", "shellship-key-symbolic");
    stack.add_titled_with_icon(&hosts_page, Some("hosts"), "Known Hosts", "network-server-symbolic");
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build()));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&stack));
    toasts.add_css_class("shellship-above-buttons");
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&toasts));
    let dialog = adw::Dialog::builder().title("SSH Keys").child(&view).build();
    layout::escape(&search, &dialog);
    layout::size(&dialog, "keys");

    let ui = Rc::new(Ui {
        dialog: dialog.clone(),
        toasts,
        list: list.clone(),
        keys: Default::default(),
        saved: Default::default(),
        use_for: use_for.clone(),
        more: more.clone(),
        filling: Default::default(),
        store_group,
        agent_group,
        hosts_group,
        search: search.clone(),
        rows: Default::default(),
        server,
    });
    list.insert_action_group("key", Some(&key_actions(&ui)));
    more.insert_action_group("key", Some(&key_actions(&ui)));
    refresh(&ui);
    let u = ui.clone();
    import.connect_clicked(move |_| choose_import(&u));
    let u = ui.clone();
    new_key.connect_clicked(move |_| new_key_dialog(&u));
    let u = ui.clone();
    use_for.connect_clicked(move |_| {
        if let Some(r) = u.selected() {
            use_for_dialog(&u, &r.key);
        }
    });
    let u = ui.clone();
    more.set_create_popup_func(move |b| {
        let menu = u.selected().map(|r| key_menu(&u, &r));
        b.set_popover(menu.map(|m| gtk::PopoverMenu::from_model_full(&m, gtk::PopoverMenuFlags::NESTED)).as_ref());
    });
    let u = ui.clone();
    list.connect_row_selected(move |_, _| {
        if !u.filling.get() {
            u.state();
        }
    });
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    let u = ui.clone();
    click.connect_pressed(move |g, _, x, y| {
        let Some(row) = u.list.row_at_y(y as i32) else { return };
        g.set_state(gtk::EventSequenceState::Claimed);
        u.list.select_row(Some(&row));
        if let Some(r) = u.selected() {
            crate::menus::popup_at(&u.list, &key_menu(&u, &r), x, y);
        }
    });
    list.add_controller(click);
    let u = ui.clone();
    search.connect_search_changed(move |_| refresh(&u));
    dialog
}

fn refresh(ui: &Rc<Ui>) {
    for (g, w) in ui.rows.borrow_mut().drain(..) {
        g.remove(&w);
    }
    let agent = keys::agent_fingerprints();
    let before = ui.selected().map(|r| r.key.id());
    ui.filling.set(true);
    crate::menus::remove_rows(&ui.list);
    ui.keys.borrow_mut().clear();
    for key in keys::all_keys() {
        let in_agent = agent.as_ref().is_some_and(|a| a.contains(&key.fingerprint));
        let (row, saved) = key_row(ui, &key, in_agent);
        ui.list.append(&row);
        if before.as_ref().is_none_or(|id| *id == key.id()) && ui.list.selected_row().is_none() {
            ui.list.select_row(Some(&row));
        }
        ui.keys.borrow_mut().push(Row { key, in_agent, saved });
    }
    if ui.list.selected_row().is_none() {
        ui.list.select_row(ui.list.row_at_index(0).as_ref());
    }
    ui.filling.set(false);
    ui.state();
    // Shown once the keyring answers.
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let locked: Vec<Row> = u.keys.borrow().iter().filter(|r| r.key.encrypted == Some(true)).cloned().collect();
        for r in locked {
            let has = crate::keyring::has_key(&r.key.private.display().to_string()).await;
            r.saved.set_visible(has);
            if has { u.saved.borrow_mut().insert(r.key.id()) } else { u.saved.borrow_mut().remove(&r.key.id()) };
        }
    });
    ui.add(&ui.store_group, &store_row(ui));
    let agent_row = adw::ActionRow::builder().title("ssh-agent").build();
    match &agent {
        Some(a) => agent_row.set_subtitle(&format!("Running · {} key{} loaded", a.len(), if a.len() == 1 { "" } else { "s" })),
        None => agent_row.set_subtitle("Not running"),
    }
    ui.add(&ui.agent_group, &agent_row);

    let filter = ui.search.text().to_lowercase();
    let text = std::fs::read_to_string(keys::known_hosts_file()).unwrap_or_default();
    let hosts = keys::parse_known_hosts(&text);
    let mut shown = 0;
    for h in hosts.iter() {
        let title = h.hosts.clone().unwrap_or_else(|| "Hashed host name".into());
        if !filter.is_empty() && !title.to_lowercase().contains(&filter) && !h.fingerprint.to_lowercase().contains(&filter) {
            continue;
        }
        shown += 1;
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&title))
            .subtitle(format!("{}{} · {}", h.marker.as_ref().map(|m| format!("{m} · ")).unwrap_or_default(), keys::type_label(&h.kind), h.fingerprint))
            .subtitle_selectable(true)
            .build();
        let del = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Forget this key").valign(gtk::Align::Center).css_classes(["flat"]).build();
        let (u, line, t) = (ui.clone(), h.line, title.clone());
        del.connect_clicked(move |_| {
            let (u, t) = (u.clone(), t.clone());
            glib::spawn_future_local(async move {
                let d = adw::AlertDialog::builder()
                    .heading(format!("Forget the key of {t}?"))
                    .body("The next connection will show its key again and ask whether to trust it.")
                    .build();
                d.add_responses(&[("cancel", "Cancel"), ("forget", "Forget")]);
                d.set_response_appearance("forget", adw::ResponseAppearance::Destructive);
                d.set_close_response("cancel");
                if d.choose_future(Some(&u.dialog)).await == "forget" {
                    match keys::remove_known_host_lines(&keys::known_hosts_file(), &[line]) {
                        Ok(()) => u.toast(&format!("Forgot {t}")),
                        Err(e) => u.toast(&e),
                    }
                    refresh(&u);
                }
            });
        });
        row.add_suffix(&del);
        ui.add(&ui.hosts_group, &row);
    }
    ui.hosts_group.set_title(&format!("Known Hosts ({})", hosts.len()));
    if shown == 0 {
        ui.add(&ui.hosts_group, &adw::ActionRow::builder().title(if hosts.is_empty() { "No known hosts yet" } else { "No matches" }).build());
    }
}

fn badge(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder().label(text).valign(gtk::Align::Center).css_classes(["shellship-badge", class]).build()
}

/// Its row, and the badge for a saved passphrase.
fn key_row(ui: &Rc<Ui>, k: &Key, loaded: bool) -> (adw::ActionRow, gtk::Label) {
    let mut text = format!("{}{}\n{}", keys::type_label(&k.kind), if k.comment.is_empty() { String::new() } else { format!(" · {}", k.comment) }, k.fingerprint);
    let users: Vec<String> = sites::with_key(&k.private).into_iter().map(|s| s.title).collect();
    if !users.is_empty() {
        let more = if users.len() > 3 { format!(" and {} more", users.len() - 3) } else { String::new() };
        text += &format!("\nUsed for {}{more}", users[..users.len().min(3)].join(", "));
    }
    let row = adw::ActionRow::builder().title(glib::markup_escape_text(&k.name())).subtitle(glib::markup_escape_text(&text)).subtitle_lines(3).build();
    row.add_prefix(&gtk::Image::from_icon_name("shellship-key-symbolic"));
    if loaded {
        row.add_suffix(&badge("In agent", "accent"));
    }
    let protection = badge(k.protection(), if k.encrypted == Some(false) { "warning" } else if k.in_store { "accent" } else { "neutral" });
    row.add_suffix(&protection);
    let saved = badge("Passphrase saved", "accent");
    // One of the two says enough.
    saved.bind_property("visible", &protection, "visible").sync_create().invert_boolean().build();
    saved.set_visible(ui.is_saved(k));
    saved.set_tooltip_text(Some("The passphrase is in the keyring"));
    row.add_suffix(&saved);
    (row, saved)
}

/// What the menu of a key does, with the one that is selected.
fn key_actions(ui: &Rc<Ui>) -> gio::SimpleActionGroup {
    let actions = gio::SimpleActionGroup::new();
    let act = |name: &str, f: fn(&Rc<Ui>, &Key)| {
        let a = gio::SimpleAction::new(name, None);
        let u = ui.clone();
        a.connect_activate(move |_, _| {
            if let Some(r) = u.selected() {
                f(&u, &r.key);
            }
        });
        actions.add_action(&a);
    };
    act("copy", |u, k| {
        u.dialog.clipboard().set_text(&k.public_line);
        u.toast("Public key copied");
    });
    act("install", install_dialog);
    act("use-for", use_for_dialog);
    act("agent-add", |u, k| agent(u, k, true));
    act("agent-remove", |u, k| agent(u, k, false));
    act("passphrase", passphrase_dialog);
    act("save-passphrase", save_passphrase_dialog);
    act("forget", |u, k| {
        let path = k.private.display().to_string();
        change(u, async move { crate::keyring::forget_key(&path).await.map(|_| "Saved passphrase forgotten".into()).map_err(|e| format!("Keyring: {e}")) });
    });
    act("import", |u, k| import(u, k.private.clone()));
    act("export", export_dialog);
    act("remove", remove_dialog);
    act("delete", delete_dialog);
    actions
}

fn agent(ui: &Rc<Ui>, key: &Key, add: bool) {
    let p = key.private.clone();
    change(ui, async move {
        crate::rt::blocking(move || if add { keys::agent_add(&p) } else { keys::agent_remove(&p) }).await?;
        Ok(if add { "Added to the agent" } else { "Removed from the agent" }.into())
    });
}

fn key_menu(ui: &Ui, r: &Row) -> gio::Menu {
    let k = &r.key;
    let menu = gio::Menu::new();
    let part = |items: Vec<(&str, &str)>| {
        let m = gio::Menu::new();
        items.iter().for_each(|(label, action)| m.append(Some(label), Some(&format!("key.{action}"))));
        menu.append_section(None, &m);
    };
    part(vec![("Copy Public Key", "copy"), ("Install on Server…", "install")]);
    if k.is_usable() {
        part(vec![("Use for Connections…", "use-for")]);
    }
    if let Some(locked) = k.encrypted {
        let mut items = vec![if r.in_agent { ("Remove from Agent", "agent-remove") } else { ("Add to Agent", "agent-add") }];
        items.push((if locked { "Change Passphrase…" } else { "Set Passphrase…" }, "passphrase"));
        if locked {
            items.push(if ui.is_saved(k) { ("Forget Saved Passphrase", "forget") } else { ("Save Passphrase…", "save-passphrase") });
        }
        part(items);
    }
    part(match () {
        () if k.in_store => vec![("Export…", "export"), ("Delete…", "remove")],
        () if !k.own && k.is_usable() => vec![("Import…", "import"), ("Move to Trash…", "delete")],
        () => vec![("Move to Trash…", "delete")],
    });
    menu
}

// ---- import, and the connections of a key ----------------------------------------------------

fn choose_import(ui: &Rc<Ui>) {
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let d = gtk::FileDialog::builder().title("Import a Private Key").modal(true).build();
        if keys::ssh_dir().is_dir() {
            d.set_initial_folder(Some(&gio::File::for_path(keys::ssh_dir())));
        }
        if let Some(p) = d.open_future(u.window().as_ref()).await.ok().and_then(|f| f.path()) {
            import(&u, p);
        }
    });
}

/// A dialog with these rows; the answer is whether the user agrees.
async fn ask(ui: &Ui, heading: &str, action: &str, rows: &[&gtk::Widget], error: &str, needs: Option<&adw::PasswordEntryRow>) -> bool {
    let d = adw::AlertDialog::builder().heading(heading).build();
    let b = layout::column(1);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    rows.iter().for_each(|r| list.append(*r));
    b.append(&list);
    b.append(&gtk::Label::builder().label(error).visible(!error.is_empty()).wrap(true).xalign(0.0).css_classes(["error"]).build());
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("ok", action)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    if let Some(p) = needs {
        d.set_response_enabled("ok", !p.text().is_empty());
        let weak = d.downgrade();
        p.connect_changed(move |p| {
            if let Some(d) = weak.upgrade() {
                d.set_response_enabled("ok", !p.text().is_empty());
            }
        });
        d.set_focus(Some(p));
    }
    d.choose_future(Some(&ui.dialog)).await == "ok"
}

fn password_row() -> adw::PasswordEntryRow {
    adw::PasswordEntryRow::builder().title("Passphrase").activates_default(true).build()
}

fn import(ui: &Rc<Ui>, path: PathBuf) {
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let locked = match keystore::look_at(&path) {
            Ok(locked) => locked,
            Err(e) => return u.toast(&e),
        };
        let all = sites::all();
        let titles: Vec<&str> = std::iter::once("No connection").chain(all.iter().map(|s| s.title.as_str())).collect();
        let (mut save, mut chosen, mut error) = (false, 0, String::new());
        loop {
            let pass = password_row();
            let keep = adw::SwitchRow::builder().title("Save the passphrase").active(save).build();
            let site = adw::ComboRow::builder().title("Use for").model(&gtk::StringList::new(&titles)).selected(chosen).build();
            let mut rows: Vec<&gtk::Widget> = Vec::new();
            if locked {
                rows.push(pass.upcast_ref());
                if matches!(keystore::state(), State::Off | State::New) {
                    rows.push(keep.upcast_ref());
                }
            }
            rows.push(site.upcast_ref());
            if !ask(&u, &format!("Import {name}"), "Import", &rows, &error, locked.then_some(&pass)).await {
                return;
            }
            (save, chosen) = (keep.is_active(), site.selected());
            let secret = pass.text().to_string();
            // Its passphrase is saved here, where a failure doesn't look like one of the import.
            match keystore::import(path.clone(), secret.clone(), false).await {
                Ok(new) => {
                    if let Some(s) = (chosen as usize).checked_sub(1).and_then(|i| all.get(i)) {
                        let labels: Vec<String> = sites::with_key(&new).into_iter().map(|s| s.label).chain([s.label.clone()]).collect();
                        sites::use_key(&new, &labels);
                    }
                    let kept = if locked && save { keep_passphrase(&new, &secret).await } else { Ok(()) };
                    u.toast(&kept.err().unwrap_or_else(|| format!("Imported {name}")));
                    refresh(&u);
                    let i = u.keys.borrow().iter().position(|r| r.key.private == new);
                    return u.list.select_row(i.and_then(|i| u.list.row_at_index(i as i32)).as_ref());
                }
                Err(e) => error = e,
            }
        }
    });
}

async fn keep_passphrase(key: &std::path::Path, secret: &str) -> Result<(), String> {
    let owner = shellship_model::secrets::Owner::Key(key.display().to_string());
    crate::keyring::store(&owner, secret).await.map_err(|e| format!("The passphrase can't be saved: {e}"))
}

fn save_passphrase_dialog(ui: &Rc<Ui>, key: &Key) {
    let (u, key) = (ui.clone(), key.clone());
    glib::spawn_future_local(async move {
        let mut error = "";
        loop {
            let pass = password_row();
            if !ask(&u, &format!("Save the Passphrase of {}", key.name()), "Save", &[pass.upcast_ref()], error, Some(&pass)).await {
                return;
            }
            let (path, secret) = (key.private.clone(), pass.text().to_string());
            let tried = secret.clone();
            if crate::rt::blocking(move || shellship_core::native::keys::open(&path, &tried).is_ok()).await {
                return change(&u, async move { keep_passphrase(&key.private, &secret).await.map(|()| "Passphrase saved".into()) });
            }
            error = "Wrong passphrase";
        }
    });
}

fn use_for_dialog(ui: &Rc<Ui>, key: &Key) {
    let (u, key) = (ui.clone(), key.clone());
    glib::spawn_future_local(async move {
        let all = sites::all();
        let with: Vec<String> = sites::with_key(&key.private).into_iter().map(|s| s.label).collect();
        let d = adw::AlertDialog::builder().heading(format!("Use {} For", key.name())).build();
        let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        let boxes: Vec<gtk::CheckButton> = all
            .iter()
            .map(|s| {
                let name = gtk::Label::builder().label(&s.title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
                gtk::CheckButton::builder().child(&name).tooltip_text(&s.label).active(with.contains(&s.label)).build()
            })
            .collect();
        boxes.iter().for_each(|b| list.append(b));
        if all.is_empty() {
            list.append(&gtk::Label::builder().label("No connections yet").css_classes(["dim-label"]).build());
        }
        d.set_extra_child(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(layout::lines(16)).child(&list).build()));
        d.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
        d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        d.set_response_enabled("save", !all.is_empty());
        d.set_default_response(Some("save"));
        d.set_close_response("cancel");
        if d.choose_future(Some(&u.dialog)).await == "save" {
            let labels: Vec<String> = all.into_iter().zip(&boxes).filter(|(_, b)| b.is_active()).map(|(s, _)| s.label).collect();
            sites::use_key(&key.private, &labels);
            refresh(&u);
        }
    });
}

// ---- the key store ---------------------------------------------------------------------------

/// Run a change of the store, say what happened and show it.
fn change<F: std::future::Future<Output = Result<String, String>> + 'static>(ui: &Rc<Ui>, work: F) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        match work.await {
            Ok(t) if t.is_empty() => {}
            Ok(t) | Err(t) => ui.toast(&t),
        }
        refresh(&ui);
    });
}

fn store_row(ui: &Rc<Ui>) -> adw::ActionRow {
    let state = keystore::state();
    let row = adw::ActionRow::builder().title("Encrypted key store").subtitle(glib::markup_escape_text(&keystore::describe())).build();
    let set_up = state == State::New || (state == State::Off && !keystore::exists());
    let label = match state {
        _ if set_up => "Set Up…",
        State::Off => "Turn On",
        State::Locked => "Unlock…",
        _ => "Lock",
    };
    let b = gtk::Button::builder().label(label).valign(gtk::Align::Center).build();
    let u = ui.clone();
    b.connect_clicked(move |_| match state {
        _ if set_up => set_up_dialog(&u),
        State::Off => {
            change(&u, async { keystore::turn(true).map(|()| String::new()) });
        }
        State::Locked => change(&u, async { keystore::unlock().await.map(|_| String::new()) }),
        _ => {
            keystore::lock();
            refresh(&u);
        }
    });
    row.add_suffix(&b);
    if matches!(state, State::Locked | State::Unlocked) {
        let actions = gio::SimpleActionGroup::new();
        let act = |name: &str, f: Box<dyn Fn()>| {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(move |_, _| f());
            actions.add_action(&a);
        };
        let u = ui.clone();
        act("password", Box::new(move || master_password_dialog(&u)));
        let u = ui.clone();
        act("off", Box::new(move || {
            change(&u, async { keystore::turn(false).map(|()| String::new()) });
        }));
        row.insert_action_group("store", Some(&actions));
        let menu = gio::Menu::new();
        menu.append(Some("Change Master Password…"), Some("store.password"));
        menu.append(Some("Turn Off"), Some("store.off"));
        row.add_suffix(&gtk::MenuButton::builder().icon_name("view-more-symbolic").menu_model(&menu).valign(gtk::Align::Center).css_classes(["flat"]).build());
    }
    row
}

/// A dialog that asks for a new password twice, and maybe the current one.
/// Returns (current, new).
async fn ask_new(ui: &Rc<Ui>, heading: &str, body: &str, action: &str, current: Option<&str>, may_be_empty: bool) -> Option<(String, String)> {
    let d = adw::AlertDialog::builder().heading(heading).body(body).build();
    let (old, new, again) = (password(current.unwrap_or_default()), password(if may_be_empty { "Passphrase (recommended)" } else { "Master password" }), password("Again"));
    let b = layout::column(1);
    if current.is_some() {
        b.append(&old);
        new.set_placeholder_text(Some("New master password"));
    }
    b.append(&new);
    b.append(&again);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("ok", action)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    for e in [&old, &new, &again] {
        e.set_activates_default(true);
    }
    let check = {
        let (d, new, again) = (d.clone(), new.clone(), again.clone());
        move || d.set_response_enabled("ok", new.text() == again.text() && (may_be_empty || !new.text().is_empty()))
    };
    check();
    for e in [&new, &again] {
        let c = check.clone();
        e.connect_changed(move |_| c());
    }
    (d.choose_future(Some(&ui.dialog)).await == "ok").then(|| (old.text().to_string(), new.text().to_string()))
}

fn set_up_dialog(ui: &Rc<Ui>) {
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let Some((_, new)) = ask_new(&u, "Set Up the Key Store", &keystore::set_up(), "Set Up", None, false).await else { return };
        change(&u, async move { keystore::create(new).await.map(|_| "The key store is ready".into()) });
    });
}

fn master_password_dialog(ui: &Rc<Ui>) {
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let Some((old, new)) = ask_new(&u, "Change Master Password", "", "Change", Some("Current master password"), false).await else { return };
        change(&u, async move { keystore::change_password(old, new).await.map(|_| "Master password changed".into()) });
    });
}

fn export_dialog(ui: &Rc<Ui>, key: &Key) {
    let (u, key) = (ui.clone(), key.clone());
    glib::spawn_future_local(async move {
        let Some((_, pass)) = ask_new(&u, &format!("Export {}", key.name()), "The file gets its own passphrase.", "Choose File…", None, true).await else { return };
        let d = gtk::FileDialog::builder().title("Export Private Key").modal(true).initial_name("exported_key").build();
        let w = u.dialog.root().and_downcast::<gtk::Window>();
        let Some(path) = d.save_future(w.as_ref()).await.ok().and_then(|f| f.path()) else { return };
        let text = format!("Exported to {}", path.display());
        change(&u, async move { keystore::export(key.id(), path, pass).await.map(|_| text) });
    });
}

fn remove_dialog(ui: &Rc<Ui>, key: &Key) {
    let (u, key) = (ui.clone(), key.clone());
    glib::spawn_future_local(async move {
        let d = adw::AlertDialog::builder()
            .heading(format!("Delete {}?", key.name()))
            .body("The key can't be restored unless you exported it. Servers that only accept this key will refuse you.")
            .build();
        d.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
        d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        d.set_close_response("cancel");
        if d.choose_future(Some(&u.dialog)).await == "delete" {
            change(&u, async move { keystore::remove(key.id()).await.map(|_| "Deleted from the key store".into()) });
        }
    });
}

// ---- dialogs ---------------------------------------------------------------------------------

fn password(placeholder: &str) -> gtk::PasswordEntry {
    gtk::PasswordEntry::builder().placeholder_text(placeholder).show_peek_icon(true).build()
}

fn labelled(label: &str, w: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(layout::half()).build();
    b.append(&gtk::Label::builder().label(label).xalign(0.0).css_classes(["caption", "dim-label"]).build());
    b.append(w);
    b
}

fn new_key_dialog(ui: &Rc<Ui>) {
    let d = adw::AlertDialog::builder().heading("New SSH Key").build();
    let kinds = gtk::DropDown::from_strings(&KeyType::ALL.map(|k| k.label()));
    let free_name = |base: &str| -> String {
        let dir = keys::ssh_dir();
        (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base}_{n}") }).find(|n| !dir.join(n).exists() && !dir.join(format!("{n}.pub")).exists()).unwrap()
    };
    let file = gtk::Entry::builder().text(free_name(KeyType::Ed25519.file())).build();
    let comment = gtk::Entry::builder().text(format!("{}@{}", std::env::var("USER").unwrap_or_default(), shellship_core::os::computer_name())).build();
    let pass = password("Passphrase (recommended)");
    let again = password("Passphrase again");
    let note = gtk::Label::builder().css_classes(["caption", "error"]).xalign(0.0).visible(false).build();
    let b = layout::column(2);
    let place = gtk::DropDown::from_strings(&["File in ~/.ssh", "Encrypted key store"]);
    b.append(&labelled("Type", &kinds));
    if matches!(keystore::state(), State::Locked | State::Unlocked) {
        b.append(&labelled("Keep it in", &place));
    }
    let file_box = labelled("File in ~/.ssh", &file);
    let pass_box = labelled("Passphrase", &pass);
    pass_box.append(&again);
    b.append(&file_box);
    b.append(&labelled("Comment", &comment));
    b.append(&pass_box);
    b.append(&note);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("create", "Create")]);
    d.set_response_appearance("create", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    let f = file.clone();
    kinds.connect_selected_notify(move |k| f.set_text(&free_name(KeyType::ALL[k.selected() as usize].file())));
    let check = {
        let (d, file, pass, again, note, place, kinds) = (d.clone(), file.clone(), pass.clone(), again.clone(), note.clone(), place.clone(), kinds.clone());
        move || {
            let name = file.text();
            let problem = if place.selected() == 1 {
                (KeyType::ALL[kinds.selected() as usize] == KeyType::Ed25519Sk).then_some("Keys on a security key can't be kept in the key store")
            } else if name.is_empty() || name.contains('/') {
                Some("Enter a file name (no folders)")
            } else if keys::ssh_dir().join(name.as_str()).exists() {
                Some("A key with this file name exists")
            } else if pass.text() != again.text() {
                Some("The passphrases differ")
            } else {
                None
            };
            note.set_label(problem.unwrap_or(""));
            note.set_visible(problem.is_some());
            d.set_response_enabled("create", problem.is_none());
        }
    };
    check();
    for e in [file.upcast_ref::<gtk::Editable>(), pass.upcast_ref(), again.upcast_ref()] {
        let c = check.clone();
        e.connect_changed(move |_| c());
    }
    let c = check.clone();
    kinds.connect_selected_notify(move |_| c());
    let c = check.clone();
    place.connect_selected_notify(move |p| {
        for w in [&file_box, &pass_box] {
            w.set_visible(p.selected() == 0);
        }
        c();
    });
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if d.choose_future(Some(&ui.dialog)).await != "create" {
            return;
        }
        let kind = KeyType::ALL[kinds.selected() as usize];
        if place.selected() == 1 {
            let c = comment.text().to_string();
            change(&ui, async move { keystore::generate(kind, c).await.map(|_| "Created in the key store".into()) });
            return;
        }
        let path = keys::ssh_dir().join(file.text().as_str());
        let (c, p, path2) = (comment.text().to_string(), pass.text().to_string(), path.clone());
        if kind == KeyType::Ed25519Sk {
            ui.toast("Touch your security key when it blinks");
        }
        match crate::rt::blocking(move || keys::generate(kind, &path2, &c, &p)).await {
            Ok(()) => ui.toast(&format!("Created {}", path.display())),
            Err(e) => ui.toast(&format!("Can't create the key: {e}")),
        }
        refresh(&ui);
    });
}

fn passphrase_dialog(ui: &Rc<Ui>, key: &Key) {
    let d = adw::AlertDialog::builder().heading(format!("Passphrase of {}", key.name())).build();
    let old = password("Current passphrase");
    let new = password("New passphrase, empty for none");
    let again = password("New passphrase again");
    let b = layout::column(1);
    if key.encrypted == Some(true) {
        b.append(&old);
    }
    b.append(&new);
    b.append(&again);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("change", "Change")]);
    d.set_response_appearance("change", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    let check = {
        let (d, new, again) = (d.clone(), new.clone(), again.clone());
        move || d.set_response_enabled("change", new.text() == again.text())
    };
    for e in [&new, &again] {
        let c = check.clone();
        e.connect_changed(move |_| c());
    }
    let (ui, key) = (ui.clone(), key.clone());
    glib::spawn_future_local(async move {
        if d.choose_future(Some(&ui.dialog)).await != "change" {
            return;
        }
        let (p, o, n) = (key.private.clone(), old.text().to_string(), new.text().to_string());
        match crate::rt::blocking(move || keys::change_passphrase(&p, &o, &n)).await {
            Ok(()) => {
                // A saved copy of the old passphrase would now be wrong.
                let forgot = crate::keyring::forget_key(&key.private.display().to_string()).await.unwrap_or(0) > 0;
                ui.toast(if forgot { "Passphrase changed; the saved one was forgotten" } else { "Passphrase changed" });
            }
            Err(e) => ui.toast(&format!("Not changed: {e}")),
        }
        refresh(&ui);
    });
}

fn delete_dialog(ui: &Rc<Ui>, key: &Key) {
    let (ui, key) = (ui.clone(), key.clone());
    glib::spawn_future_local(async move {
        let d = adw::AlertDialog::builder()
            .heading(format!("Move {} to the Trash?", key.name()))
            .body("Servers that only accept this key will refuse you.")
            .build();
        d.add_responses(&[("cancel", "Cancel"), ("delete", "Move to Trash")]);
        d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        d.set_close_response("cancel");
        if d.choose_future(Some(&ui.dialog)).await != "delete" {
            return;
        }
        for p in key.files() {
            if let Err(e) = gio::File::for_path(&p).trash(None::<&gio::Cancellable>) {
                ui.toast(&format!("{}: {}", p.display(), e.message()));
            }
        }
        refresh(&ui);
    });
}

fn install_dialog(ui: &Rc<Ui>, key: &Key) {
    let mut servers: Vec<Server> = Vec::new();
    if let Some(s) = &ui.server {
        servers.push(s.clone());
    }
    for s in crate::favorites::servers() {
        if !servers.contains(&s) {
            servers.push(s);
        }
    }
    let d = adw::AlertDialog::builder()
        .heading(format!("Install {} on a Server", key.name()))
        .build();
    let entry = gtk::Entry::builder().placeholder_text("alias, host or user@host[:port]").build();
    if let Some(s) = servers.first() {
        entry.set_text(&s.label());
    }
    let b = layout::column(1);
    if servers.len() > 1 {
        let names: Vec<String> = servers.iter().map(|s| s.label()).collect();
        let pick = gtk::DropDown::from_strings(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let e = entry.clone();
        pick.connect_selected_notify(move |p| e.set_text(&names[p.selected() as usize]));
        b.append(&labelled("Known servers", &pick));
    }
    b.append(&labelled("Server", &entry));
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("install", "Install")]);
    d.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    let (ui, key) = (ui.clone(), key.clone());
    glib::spawn_future_local(async move {
        if d.choose_future(Some(&ui.dialog)).await != "install" {
            return;
        }
        let Some(server) = Server::parse(&entry.text()) else {
            ui.toast("Enter a server");
            return;
        };
        ui.toast(&format!("Installing on {}…", server.label()));
        match keys::install(&server, &key).await {
            Ok(()) => ui.toast(&format!("Installed {} on {}", key.name(), server.label())),
            Err(e) => ui.toast(&format!("Not installed: {e}")),
        }
    });
}
