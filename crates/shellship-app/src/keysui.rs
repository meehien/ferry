//! The SSH Keys window (Ctrl+Shift+K): your keys, the agent, and
//! known_hosts; New Key, Install on Server, passphrases.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use shellship_model::keystore::{self, State};

use crate::keys::{self, Key, KeyType};
use crate::vfs::Server;

struct Ui {
    dialog: adw::Dialog,
    toasts: adw::ToastOverlay,
    keys_group: adw::PreferencesGroup,
    store_group: adw::PreferencesGroup,
    agent_group: adw::PreferencesGroup,
    hosts_group: adw::PreferencesGroup,
    search: gtk::SearchEntry,
    /// Rows added to the groups, so a refresh can remove them.
    rows: std::cell::RefCell<Vec<(adw::PreferencesGroup, gtk::Widget)>>,
    /// The server to preselect in Install on Server.
    server: Option<Server>,
}

impl Ui {
    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(4).build());
    }

    fn add(&self, group: &adw::PreferencesGroup, w: &impl IsA<gtk::Widget>) {
        group.add(w);
        self.rows.borrow_mut().push((group.clone(), w.clone().upcast()));
    }
}

pub fn dialog(server: Option<Server>) -> adw::Dialog {
    let keys_page = adw::PreferencesPage::new();
    let keys_group = adw::PreferencesGroup::builder().title("Your Keys").build();
    let new_key = gtk::Button::builder().css_classes(["flat"]).build();
    new_key.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label("New Key…").build()));
    keys_group.set_header_suffix(Some(&new_key));
    let agent_group = adw::PreferencesGroup::builder().title("SSH Agent").build();
    let store_group = adw::PreferencesGroup::builder().title("Key Store").build();
    keys_page.add(&keys_group);
    keys_page.add(&store_group);
    keys_page.add(&agent_group);

    let hosts_page = adw::PreferencesPage::new();
    let hosts_group = adw::PreferencesGroup::builder().title("Known Hosts").description("Servers whose keys you have trusted, from ~/.ssh/known_hosts").build();
    let search = gtk::SearchEntry::builder().placeholder_text("Filter by host or fingerprint").margin_bottom(10).build();
    let filter_box = adw::PreferencesGroup::new();
    filter_box.add(&search);
    hosts_page.add(&filter_box);
    hosts_page.add(&hosts_group);

    let stack = adw::ViewStack::new();
    stack.add_titled_with_icon(&keys_page, Some("keys"), "Keys", "shellship-key-symbolic");
    stack.add_titled_with_icon(&hosts_page, Some("hosts"), "Known Hosts", "network-server-symbolic");
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build()));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&stack));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&toasts));
    let dialog = adw::Dialog::builder().title("SSH Keys").content_width(760).content_height(680).child(&view).build();

    let ui = Rc::new(Ui { dialog: dialog.clone(), toasts, keys_group, store_group, agent_group, hosts_group, search: search.clone(), rows: Default::default(), server });
    refresh(&ui);
    let u = ui.clone();
    new_key.connect_clicked(move |_| new_key_dialog(&u));
    let u = ui.clone();
    search.connect_search_changed(move |_| refresh(&u));
    dialog
}

fn refresh(ui: &Rc<Ui>) {
    for (g, w) in ui.rows.borrow_mut().drain(..) {
        g.remove(&w);
    }
    let agent = keys::agent_fingerprints();
    let list = keys::all_keys();
    if list.is_empty() {
        ui.add(&ui.keys_group, &adw::ActionRow::builder().title("No keys yet").subtitle("Create one with New Key… and install it on your servers to log in without a password.").build());
    }
    for k in &list {
        ui.add(&ui.keys_group, &key_row(ui, k, agent.as_ref().is_some_and(|a| a.contains(&k.fingerprint))));
    }
    ui.add(&ui.store_group, &store_row(ui));
    let agent_row = adw::ActionRow::builder().title("ssh-agent").build();
    match &agent {
        Some(a) => agent_row.set_subtitle(&format!("Running · {} key{} loaded", a.len(), if a.len() == 1 { "" } else { "s" })),
        None => agent_row.set_subtitle("Not running (SSH_AUTH_SOCK is not set). Keys with a passphrase are asked for at each connection."),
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

fn key_row(ui: &Rc<Ui>, k: &Key, loaded: bool) -> adw::ActionRow {
    let subtitle = format!("{}{}\n{}", keys::type_label(&k.kind), if k.comment.is_empty() { String::new() } else { format!(" · {}", k.comment) }, k.fingerprint);
    let row = adw::ActionRow::builder().title(k.name()).subtitle(glib::markup_escape_text(&subtitle)).subtitle_lines(2).subtitle_selectable(true).build();
    row.add_prefix(&gtk::Image::from_icon_name("shellship-key-symbolic"));
    if loaded {
        row.add_suffix(&badge("In agent", "accent"));
    }
    match k.encrypted {
        Some(true) => row.add_suffix(&badge("Passphrase", "neutral")),
        Some(false) => row.add_suffix(&badge("No passphrase", "warning")),
        None if k.in_store => row.add_suffix(&badge("Key store", "accent")),
        None => row.add_suffix(&badge("Public key only", "neutral")),
    }
    // Shown once the keyring answers: the passphrase is saved for this key (all servers).
    let saved = badge("Passphrase saved", "accent");
    saved.set_visible(false);
    saved.set_tooltip_text(Some("ShellShip answers this key's passphrase from the keyring, for every server"));
    row.add_suffix(&saved);

    let actions = gio::SimpleActionGroup::new();
    let act = |name: &str, f: Box<dyn Fn()>| {
        let a = gio::SimpleAction::new(name, None);
        a.connect_activate(move |_, _| f());
        actions.add_action(&a);
    };
    let (u, key) = (ui.clone(), k.clone());
    act("copy", Box::new(move || {
        gdk::Display::default().expect("display").clipboard().set_text(&key.public_line);
        u.toast("Public key copied");
    }));
    let (u, key) = (ui.clone(), k.clone());
    act("install", Box::new(move || install_dialog(&u, &key)));
    let (u, key) = (ui.clone(), k.clone());
    act("agent", Box::new(move || {
        let (u, key) = (u.clone(), key.clone());
        glib::spawn_future_local(async move {
            let p = key.private.clone();
            let r = if loaded { crate::rt::blocking(move || keys::agent_remove(&p)).await } else { crate::rt::blocking(move || keys::agent_add(&p)).await };
            match r {
                Ok(()) => u.toast(if loaded { "Removed from the agent" } else { "Added to the agent" }),
                Err(e) => u.toast(&e),
            }
            refresh(&u);
        });
    }));
    let (u, key) = (ui.clone(), k.clone());
    act("passphrase", Box::new(move || passphrase_dialog(&u, &key)));
    let (u, key) = (ui.clone(), k.clone());
    act("delete", Box::new(move || delete_dialog(&u, &key)));
    let (u, key) = (ui.clone(), k.clone());
    act("forget", Box::new(move || {
        let (u, path) = (u.clone(), key.private.display().to_string());
        glib::spawn_future_local(async move {
            match crate::keyring::forget_key(&path).await {
                Ok(_) => u.toast("Saved passphrase forgotten"),
                Err(e) => u.toast(&format!("Keyring: {e}")),
            }
            refresh(&u);
        });
    }));
    let (u, key) = (ui.clone(), k.clone());
    act("import", Box::new(move || import(&u, key.private.clone())));
    let (u, key) = (ui.clone(), k.clone());
    act("export", Box::new(move || export_dialog(&u, &key)));
    let (u, key) = (ui.clone(), k.clone());
    act("remove", Box::new(move || remove_dialog(&u, &key)));
    row.insert_action_group("key", Some(&actions));
    if let Some(a) = actions.lookup_action("forget").and_downcast::<gio::SimpleAction>() {
        a.set_enabled(false);
        if k.encrypted == Some(true) {
            let (path, badge) = (k.private.display().to_string(), saved.downgrade());
            glib::spawn_future_local(async move {
                let has = crate::keyring::has_key(&path).await;
                a.set_enabled(has);
                if let Some(b) = badge.upgrade() {
                    b.set_visible(has);
                }
            });
        }
    }

    let menu = gio::Menu::new();
    let a = gio::Menu::new();
    a.append(Some("Copy Public Key"), Some("key.copy"));
    a.append(Some("Install on Server…"), Some("key.install"));
    menu.append_section(None, &a);
    if k.encrypted.is_some() {
        let b = gio::Menu::new();
        b.append(Some(if loaded { "Remove from Agent" } else { "Add to Agent" }), Some("key.agent"));
        b.append(Some(if k.encrypted == Some(true) { "Change Passphrase…" } else { "Set Passphrase…" }), Some("key.passphrase"));
        b.append(Some("Forget Saved Passphrase"), Some("key.forget"));
        menu.append_section(None, &b);
    }
    let c = gio::Menu::new();
    if k.in_store {
        c.append(Some("Export…"), Some("key.export"));
        c.append(Some("Delete…"), Some("key.remove"));
    } else {
        if k.encrypted.is_some() && matches!(keystore::state(), State::Locked | State::Unlocked) {
            c.append(Some("Copy to Key Store"), Some("key.import"));
        }
        c.append(Some("Move to Trash…"), Some("key.delete"));
    }
    menu.append_section(None, &c);
    row.add_suffix(&gtk::MenuButton::builder().icon_name("view-more-symbolic").menu_model(&menu).valign(gtk::Align::Center).css_classes(["flat"]).build());
    row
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
            keystore::turn(true);
            refresh(&u);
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
        act("import", Box::new(move || {
            let u = u.clone();
            glib::spawn_future_local(async move {
                let d = gtk::FileDialog::builder().title("Import a Private Key").modal(true).build();
                d.set_initial_folder(Some(&gio::File::for_path(keys::ssh_dir())));
                let w = u.dialog.root().and_downcast::<gtk::Window>();
                if let Some(p) = d.open_future(w.as_ref()).await.ok().and_then(|f| f.path()) {
                    import(&u, p);
                }
            });
        }));
        let u = ui.clone();
        act("password", Box::new(move || master_password_dialog(&u)));
        let u = ui.clone();
        act("off", Box::new(move || {
            keystore::turn(false);
            refresh(&u);
        }));
        row.insert_action_group("store", Some(&actions));
        let menu = gio::Menu::new();
        menu.append(Some("Import Key File…"), Some("store.import"));
        menu.append(Some("Change Master Password…"), Some("store.password"));
        menu.append(Some("Turn Off"), Some("store.off"));
        row.add_suffix(&gtk::MenuButton::builder().icon_name("view-more-symbolic").menu_model(&menu).valign(gtk::Align::Center).css_classes(["flat"]).build());
    }
    row
}

fn import(ui: &Rc<Ui>, path: std::path::PathBuf) {
    let text = format!("Copied into the key store. {} is still there", path.display());
    change(ui, async move { keystore::import(path).await.map(|_| text) });
}

/// A dialog that asks for a new password twice, and maybe the current one.
/// Returns (current, new).
async fn ask_new(ui: &Rc<Ui>, heading: &str, body: &str, action: &str, current: Option<&str>, may_be_empty: bool) -> Option<(String, String)> {
    let d = adw::AlertDialog::builder().heading(heading).body(body).build();
    let (old, new, again) = (password(current.unwrap_or_default()), password(if may_be_empty { "Passphrase (recommended)" } else { "Master password" }), password("Again"));
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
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
        let body = "Choose the master password. Nobody can recover it: without it the keys in the store are lost, so export a copy of any key you can't replace.";
        let Some((_, new)) = ask_new(&u, "Set Up the Key Store", body, "Set Up", None, false).await else { return };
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
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    b.append(&gtk::Label::builder().label(label).xalign(0.0).css_classes(["caption", "dim-label"]).build());
    b.append(w);
    b
}

const FILE_NOTE: &str = "A passphrase protects the key if the file is ever copied; the agent or the keyring can remember it.";

fn new_key_dialog(ui: &Rc<Ui>) {
    let d = adw::AlertDialog::builder().heading("New SSH Key").body(FILE_NOTE).build();
    let kinds = gtk::DropDown::from_strings(&KeyType::ALL.map(|k| k.label()));
    let free_name = |base: &str| -> String {
        let dir = keys::ssh_dir();
        (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base}_{n}") }).find(|n| !dir.join(n).exists() && !dir.join(format!("{n}.pub")).exists()).unwrap()
    };
    let file = gtk::Entry::builder().text(free_name(KeyType::Ed25519.file())).build();
    let user = std::env::var("USER").unwrap_or_default();
    let comment = gtk::Entry::builder().text(format!("{user}@{}", glib::host_name())).build();
    let pass = password("Passphrase (recommended)");
    let again = password("Passphrase again");
    let note = gtk::Label::builder().css_classes(["caption", "error"]).xalign(0.0).visible(false).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).build();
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
    let body = d.clone();
    place.connect_selected_notify(move |p| {
        for w in [&file_box, &pass_box] {
            w.set_visible(p.selected() == 0);
        }
        body.set_body(if p.selected() == 0 { FILE_NOTE } else { "The key stays in the key store, encrypted under its master password." });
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
    let d = adw::AlertDialog::builder().heading(format!("Passphrase of {}", key.name())).body("Leave the new passphrase empty to remove it.").build();
    let old = password("Current passphrase");
    let new = password("New passphrase");
    let again = password("New passphrase again");
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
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
            .body("Servers that only accept this key will refuse you. You can restore it from the Trash.")
            .build();
        d.add_responses(&[("cancel", "Cancel"), ("delete", "Move to Trash")]);
        d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        d.set_close_response("cancel");
        if d.choose_future(Some(&ui.dialog)).await != "delete" {
            return;
        }
        for p in [key.private.clone(), key.private.with_extension("pub")] {
            if p.exists()
                && let Err(e) = gio::File::for_path(&p).trash(None::<&gio::Cancellable>) {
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
        .body("Adds the public key to ~/.ssh/authorized_keys on the server, once, with the right permissions. You may be asked for the server's password one last time.")
        .build();
    let entry = gtk::Entry::builder().placeholder_text("alias, host or user@host[:port]").build();
    if let Some(s) = servers.first() {
        entry.set_text(&s.label());
    }
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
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
