//! Per-server file-name encodings ("File Name Encoding…" in the main menu),
//! The dialog; the codecs are in shellship_model::encoding.

use std::rc::Rc;

use adw::prelude::*;
pub use shellship_model::encoding::*;
use gtk::glib;

use crate::pane::Ctx;
use crate::settings::{self, Change};

pub fn dialog(ctx: &Rc<Ctx>) {
    let Some(server) = ctx.active_tab().and_then(|t| t.loc.borrow().server().cloned()) else {
        ctx.toast("File name encodings are set per server: open a server tab first");
        return;
    };
    let current = settings::get().encodings.get(&server.label()).cloned().unwrap_or_default();
    let d = adw::AlertDialog::builder()
        .heading(format!("File Name Encoding for {}", server.label()))
        .body("For old servers that store file names in a legacy character set. Names look garbled (�) when this is wrong. ShellShip reconnects to apply it.")
        .build();
    let pick = gtk::DropDown::from_strings(&CHARSETS.iter().map(|(_, l)| *l).collect::<Vec<_>>());
    pick.set_selected(CHARSETS.iter().position(|(c, _)| *c == current).unwrap_or(0) as u32);
    d.set_extra_child(Some(&pick));
    d.add_responses(&[("cancel", "Cancel"), ("apply", "Apply")]);
    d.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        if d.choose_future(ctx.toasts.root().as_ref()).await != "apply" {
            return;
        }
        let charset = CHARSETS[pick.selected() as usize].0.to_string();
        let label = server.label();
        settings::update(Change::Session, |s| {
            if charset.is_empty() {
                s.encodings.remove(&label);
            } else {
                s.encodings.insert(label.clone(), charset);
            }
        });
        ctx.reconnect(&server);
    });
}

