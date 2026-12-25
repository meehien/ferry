//! The clipboard, which every program has in common.

use std::cell::RefCell;
use std::path::PathBuf;

use shellship_ui::system::{Forms, OWN, Offer, uri};

use super::own;

thread_local! {
    static BOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
    /// What was put there last, in ShellShip's own form, and how the clipboard shows it.
    static OFFERED: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

fn with_board<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Option<T> {
    BOARD.with(|b| {
        let mut b = b.borrow_mut();
        if b.is_none() {
            *b = arboard::Clipboard::new().ok();
        }
        f(b.as_mut()?).ok()
    })
}

/// The files or the text that the clipboard has now.
fn content() -> (Vec<PathBuf>, String) {
    let files = with_board(|b| b.get().file_list()).unwrap_or_default();
    let text = if files.is_empty() { with_board(arboard::Clipboard::get_text).unwrap_or_default() } else { String::new() };
    (files, text)
}

fn uris(files: &[PathBuf]) -> String {
    files.iter().map(|f| format!("{}\r\n", uri(f))).collect()
}

pub fn copy_text(text: &str) {
    with_board(|b| b.set_text(text));
}

pub fn offer(o: Offer) -> bool {
    let done = if o.files.is_empty() {
        with_board(|b| b.set_text(o.text))
    } else {
        let done = with_board(|b| b.set().file_list(&o.files));
        if o.cut {
            own::mark_cut();
        }
        done
    };
    if done.is_none() {
        return false;
    }
    let mine = o.forms.into_iter().find(|(form, _)| *form == OWN).map(|(_, t)| t).unwrap_or_default();
    let (files, text) = content();
    OFFERED.set(Some((mine, format!("{}{text}", uris(&files)))));
    true
}

pub fn read() -> Forms {
    let (files, text) = content();
    let uris = uris(&files);
    let mine = OFFERED.with_borrow(|o| o.as_ref().filter(|(_, seen)| !seen.is_empty() && *seen == format!("{uris}{text}")).map(|(mine, _)| mine.clone()));
    let cut = !files.is_empty() && own::is_cut();
    Box::new(move |form| match form {
        OWN => mine.clone(),
        "text/uri-list" => Some(uris.clone()).filter(|u| !u.is_empty()),
        "application/x-kde-cutselection" => cut.then(|| "1".into()),
        "text/plain" => Some(text.clone()),
        _ => None,
    })
}

pub fn clear() {
    OFFERED.set(None);
    with_board(arboard::Clipboard::clear);
}
