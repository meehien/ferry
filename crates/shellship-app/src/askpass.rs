//! ssh's prompts as ShellShip dialogs. The protocol and the keyring-first flow are
//! in shellship_model::askpass; this is the GTK side of its `Prompts`.

use std::time::Duration;

use adw::prelude::*;
use shellship_model::askpass::Prompts;
use shellship_model::secrets::LocalFuture;
use gtk::{gio, glib};

pub use shellship_model::askpass::{client_main, remove_socket};

struct Dialogs;

impl Prompts for Dialogs {
    fn notice(&self, host: &str, text: &str) {
        if let Some(w) = parent() {
            notice(&w, host, text);
        }
    }
    fn confirm(&self, host: String, text: String) -> LocalFuture<bool> {
        Box::pin(async move { confirm(&host, &text).await })
    }
    fn host_key(&self, host: String, text: String) -> LocalFuture<bool> {
        Box::pin(async move { host_key(&host, &text).await })
    }
    fn secret(&self, host: String, prompt: String, can_remember: bool, for_key: bool) -> LocalFuture<Option<(String, bool)>> {
        Box::pin(async move { secret(&host, &prompt, can_remember, for_key).await })
    }
}

/// Listen for askpass requests and answer them with dialogs, one at a time.
pub fn start() {
    shellship_model::askpass::start(Dialogs, crate::keyring::Keyring);
}

fn parent() -> Option<gtk::Window> {
    gio::Application::default().and_downcast::<gtk::Application>().and_then(|a| a.active_window())
}

fn notice(w: &gtk::Window, host: &str, text: &str) {
    let d = adw::AlertDialog::builder().heading(host).body(text).build();
    d.add_response("ok", "OK");
    d.present(Some(w));
    // ssh ends the prompt itself; close ours after a while.
    let d2 = d.clone();
    glib::timeout_add_local_once(Duration::from_secs(20), move || {
        d2.close();
    });
}

async fn confirm(host: &str, text: &str) -> bool {
    let d = adw::AlertDialog::builder().heading(host.to_string()).body(text).build();
    d.add_responses(&[("deny", "Deny"), ("allow", "Allow")]);
    d.set_response_appearance("allow", adw::ResponseAppearance::Suggested);
    d.set_close_response("deny");
    d.choose_future(parent().as_ref()).await == "allow"
}

/// "Are you sure you want to continue connecting?" as a trust dialog with the fingerprint.
async fn host_key(host: &str, text: &str) -> bool {
    let fingerprint = text.lines().find(|l| l.contains("fingerprint is")).map(|l| l.trim().trim_end_matches('.').to_string());
    let details: String = text.lines().filter(|l| !l.contains("continue connecting")).collect::<Vec<_>>().join("\n");
    let d = adw::AlertDialog::builder()
        .heading(format!("Trust {host}?"))
        .body("ShellShip has not connected to this server before. Compare the key fingerprint with the one your server administrator gave you. Once trusted, it is saved in your known_hosts file.")
        .build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    if let Some(f) = fingerprint {
        b.append(&gtk::Label::builder().label(f).selectable(true).wrap(true).wrap_mode(gtk::pango::WrapMode::Char).css_classes(["monospace"]).build());
    }
    let more = gtk::Expander::builder().label("Details").build();
    more.set_child(Some(&gtk::Label::builder().label(details).selectable(true).wrap(true).xalign(0.0).css_classes(["monospace", "caption"]).build()));
    b.append(&more);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("trust", "Trust and Connect")]);
    d.set_response_appearance("trust", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.choose_future(parent().as_ref()).await == "trust"
}

/// Password, passphrase or one-time code. Returns the secret and whether to save it.
async fn secret(host: &str, prompt: &str, can_remember: bool, for_key: bool) -> Option<(String, bool)> {
    let lower = prompt.to_ascii_lowercase();
    let store = lower.contains("master password");
    let heading = if store {
        "Unlock the Key Store".to_string()
    } else if lower.contains("passphrase") {
        "Unlock SSH Key".to_string()
    } else if lower.contains("password") {
        format!("Password for {host}")
    } else {
        host.to_string()
    };
    let d = adw::AlertDialog::builder().heading(heading).body(prompt.trim_end_matches(':').trim()).build();
    let entry = gtk::PasswordEntry::builder().show_peek_icon(true).activates_default(true).build();
    let remember = gtk::CheckButton::builder()
        .label(if for_key { "Remember for this key in the keyring (all servers)" } else { "Remember in the keyring" })
        .active(false)
        .build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).build();
    b.append(&entry);
    if can_remember && crate::keyring::available().await {
        b.append(&remember);
    }
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "Cancel"), ("ok", if store { "Unlock" } else { "Connect" })]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let e = entry.clone();
    glib::idle_add_local_once(move || {
        e.grab_focus();
    });
    if d.choose_future(parent().as_ref()).await != "ok" {
        return None;
    }
    Some((entry.text().to_string(), remember.is_active()))
}
