//! "Connect to Server" (Ctrl+K): type an alias, host or user@host[:port], or
//! pick a server from ~/.ssh/config. The connection opens in a new tab.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use shellship_model::protocol;

use crate::favorites;
use crate::pane::Ctx;
use crate::vfs::{Location, Server};

fn open(ctx: &Rc<Ctx>, server: Server, folder: &str) {
    let path = folder.trim().to_string();
    ctx.active_pane().open_tab(Location::Remote { server, path });
}

/// The protocol choice. It follows what is stored for the server being typed,
/// until the user picks something.
pub fn protocol_row(server: &adw::EntryRow, port: &adw::EntryRow) -> adw::ComboRow {
    let labels: Vec<&str> = protocol::CHOICES.iter().map(|(_, l)| *l).collect();
    let row = adw::ComboRow::builder().title("Protocol").subtitle(protocol::HINT).model(&gtk::StringList::new(&labels)).build();
    let picked = Rc::new(Cell::new(false));
    let filling = Rc::new(Cell::new(false));
    let (p, f) = (picked.clone(), filling.clone());
    row.connect_selected_notify(move |_| {
        if !f.get() {
            p.set(true);
        }
    });
    let (s, p, r) = (server.clone(), port.clone(), row.clone());
    let follow = Rc::new(move || {
        if !picked.get() {
            filling.set(true);
            r.set_selected(protocol::index_of(&protocol::chosen_in_form(&s.text(), &p.text()).unwrap_or_default()) as u32);
            filling.set(false);
        }
    });
    follow();
    for e in [server, port] {
        let follow = follow.clone();
        e.connect_changed(move |_| follow());
    }
    row
}

pub fn dialog(ctx: &Rc<Ctx>) -> adw::Dialog {
    let dialog = adw::Dialog::builder().title("Connect to Server").content_width(520).content_height(560).build();
    let page = adw::PreferencesPage::new();

    let group = adw::PreferencesGroup::builder()
        .description("ShellShip connects with your OpenSSH setup: ~/.ssh/config, keys, agent, jump hosts and known_hosts all apply.")
        .build();
    let server = adw::EntryRow::builder().title("Server (alias, host or user@host)").build();
    let port = adw::EntryRow::builder().title("Port (optional)").input_purpose(gtk::InputPurpose::Digits).build();
    let folder = adw::EntryRow::builder().title("Folder (optional, default: login folder)").build();
    group.add(&server);
    group.add(&port);
    let choice = protocol_row(&server, &port);
    group.add(&folder);
    group.add(&choice);
    let error = gtk::Label::builder().css_classes(["error", "caption"]).xalign(0.0).visible(false).margin_top(6).build();
    group.add(&error);
    page.add(&group);

    let connect = gtk::Button::builder().label("Connect").css_classes(["suggested-action"]).build();
    let submit = {
        let (ctx, dialog, server, port, folder, error, choice) = (ctx.clone(), dialog.clone(), server.clone(), port.clone(), folder.clone(), error.clone(), choice.clone());
        move || {
            let host = server.text();
            let Some(mut s) = Server::parse(&host) else {
                error.set_label("Enter a server: an alias from ~/.ssh/config, a host name, or user@host.");
                error.set_visible(true);
                return;
            };
            let p = port.text();
            if !p.trim().is_empty() {
                match p.trim().parse::<u16>() {
                    Ok(n) => s.port = Some(n),
                    Err(_) => {
                        error.set_label("The port must be a number from 1 to 65535.");
                        error.set_visible(true);
                        return;
                    }
                }
            }
            dialog.close();
            protocol::set(&s, protocol::CHOICES[choice.selected() as usize].0);
            open(&ctx, s, &folder.text());
        }
    };
    let submit = Rc::new(submit);
    let s = submit.clone();
    connect.connect_clicked(move |_| s());
    for row in [&server, &port, &folder] {
        let s = submit.clone();
        row.connect_entry_activated(move |_| s());
    }

    let hosts = favorites::servers();
    if !hosts.is_empty() {
        let known = adw::PreferencesGroup::builder().title("From ~/.ssh/config").build();
        for s in hosts {
            let row = adw::ActionRow::builder().title(s.label()).activatable(true).build();
            row.add_prefix(&gtk::Image::from_icon_name("network-server-symbolic"));
            let detail = gtk::Label::builder().css_classes(["dim-label", "caption"]).build();
            favorites::fill_summary(&s.host, &detail);
            row.add_suffix(&detail);
            row.add_suffix(&favorites::status_dot(&s));
            let (ctx, dialog) = (ctx.clone(), dialog.clone());
            row.connect_activated(move |_| {
                dialog.close();
                open(&ctx, s.clone(), "");
            });
            known.add(&row);
        }
        page.add(&known);
    }

    let header = adw::HeaderBar::new();
    header.pack_end(&connect);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&page));
    dialog.set_child(Some(&view));
    dialog.set_focus(Some(&server));
    dialog
}
