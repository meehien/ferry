//! Per-server file-name encodings ("File Name Encoding…" in the main menu),
//! converted with GLib's iconv so every charset the system knows works.

use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use shellship_core::codec::{Codec, NameCodec};
use gtk::glib;

use crate::pane::Ctx;
use crate::settings::{self, Change};

pub const CHARSETS: &[(&str, &str)] = &[
    ("", "Unicode (UTF-8, the default)"),
    ("ISO-8859-1", "Western (ISO-8859-1)"),
    ("WINDOWS-1252", "Western (Windows-1252)"),
    ("ISO-8859-15", "Western (ISO-8859-15)"),
    ("WINDOWS-1250", "Central European (Windows-1250)"),
    ("ISO-8859-2", "Central European (ISO-8859-2)"),
    ("WINDOWS-1251", "Cyrillic (Windows-1251)"),
    ("KOI8-R", "Cyrillic (KOI8-R)"),
    ("WINDOWS-1253", "Greek (Windows-1253)"),
    ("WINDOWS-1254", "Turkish (Windows-1254)"),
    ("SHIFT_JIS", "Japanese (Shift_JIS)"),
    ("EUC-JP", "Japanese (EUC-JP)"),
    ("GB18030", "Chinese, Simplified (GB18030)"),
    ("BIG5", "Chinese, Traditional (Big5)"),
    ("EUC-KR", "Korean (EUC-KR)"),
];

struct GlibCodec(String);

impl Codec for GlibCodec {
    fn decode(&self, raw: &[u8]) -> String {
        match glib::convert(raw, "UTF-8", &self.0) {
            Ok((bytes, _)) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => String::from_utf8_lossy(raw).into_owned(),
        }
    }
    fn encode(&self, text: &str) -> Vec<u8> {
        match glib::convert(text.as_bytes(), &self.0, "UTF-8") {
            Ok((bytes, _)) => bytes.to_vec(),
            Err(_) => text.as_bytes().to_vec(),
        }
    }
}

/// The codec configured for a server, if it does not use UTF-8.
pub fn codec_for(server_label: &str) -> Option<NameCodec> {
    let charset = settings::get().encodings.get(server_label).cloned().filter(|c| !c.is_empty())?;
    Some(NameCodec(Arc::new(GlibCodec(charset))))
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iconv_round_trip() {
        let c = GlibCodec("ISO-8859-1".into());
        assert_eq!(c.decode(b"caf\xe9"), "café");
        assert_eq!(c.encode("über"), b"\xfcber");
        let j = GlibCodec("SHIFT_JIS".into());
        assert_eq!(j.decode(&j.encode("日本語.txt")), "日本語.txt");
    }
}
