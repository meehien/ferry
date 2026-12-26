//! `shellship_ui::System`: what the desktop does, through Qt.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};

use shellship_ui::system::{FileKind, Forms, LocalFuture, Offer, Owner, Program, System};

use crate::bridge::{List, Pair, Text};
use crate::host;

pub struct Desktop;

/// Who waits for the answer to a `req`. The channel is closed when the program ends.
type Asked = HashMap<u64, mpsc::Sender<Option<Vec<u8>>>>;
static ASKED: Mutex<Option<Asked>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

fn asks(f: impl FnOnce(u64)) -> mpsc::Receiver<Option<Vec<u8>>> {
    let (tell, hear) = mpsc::channel();
    let req = NEXT.fetch_add(1, Ordering::Relaxed);
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(req, tell);
    f(req);
    hear
}

/// To what was asked with this `req`.
#[unsafe(no_mangle)]
pub extern "C" fn answered(req: u64, text: Text) {
    let waits = ASKED.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|a| a.remove(&req));
    if let Some(w) = waits {
        // Nobody listens any more when its window was closed.
        let _ = w.send((!text.at.is_null()).then(|| text.bytes().to_vec()));
    }
}

fn path(p: &Path) -> Text {
    Text::new(p.as_os_str().as_encoded_bytes())
}

/// The text that C++ gives, if it gives one.
fn given(f: impl FnOnce(*mut c_void, crate::bridge::Take)) -> Option<String> {
    extern "C" fn take(to: *mut c_void, text: Text) {
        // SAFETY: `to` is the pointer below, which lives during the call.
        unsafe { *to.cast::<Option<String>>() = Some(text.str()) };
    }
    let mut text: Option<String> = None;
    f((&raw mut text).cast(), take);
    text
}

fn owner(o: &Owner) -> Vec<(String, String)> {
    o.attributes().into_iter().collect()
}
fn pairs(all: &[(String, String)]) -> Vec<Pair> {
    all.iter().map(|(n, v)| Pair { name: Text::new(n.as_bytes()), value: Text::new(v.as_bytes()) }).collect()
}

impl System for Desktop {
    fn text_sizes(&self) -> (f32, f32) {
        (host().text_sizes)().into()
    }
    fn mono(&self) -> &'static str {
        static NAME: OnceLock<String> = OnceLock::new();
        NAME.get_or_init(|| given(|to, take| (host().mono)(to, take)).unwrap_or_default())
    }

    fn file_kind(&self, name: &str, local: Option<&Path>) -> Option<FileKind> {
        extern "C" fn take(to: *mut c_void, kind: Pair) {
            // SAFETY: `to` is the pointer below, which lives during the call.
            unsafe { *to.cast::<Option<FileKind>>() = Some(FileKind { icon: kind.name.str(), kind: kind.value.str(), form: String::new() }) };
        }
        let mut kind: Option<FileKind> = None;
        (host().file_kind)(Text::new(name.as_bytes()), local.map_or(Text::NONE, path), (&raw mut kind).cast(), take);
        kind
    }
    fn devices(&self) -> Vec<(PathBuf, String)> {
        extern "C" fn take(to: *mut c_void, d: Pair) {
            // SAFETY: `to` is the pointer below, which lives during the call.
            unsafe { (*to.cast::<Vec<(PathBuf, String)>>()).push((d.name.path(), d.value.str())) };
        }
        let mut all: Vec<(PathBuf, String)> = Vec::new();
        (host().devices)((&raw mut all).cast(), take);
        all
    }
    fn open(&self, file: &Path) -> Result<(), String> {
        given(|to, take| (host().open)(path(file), to, take)).map_or(Ok(()), Err)
    }
    fn trash(&self, file: &Path) -> Result<(), String> {
        given(|to, take| (host().trash)(path(file), to, take)).map_or(Ok(()), Err)
    }
    fn programs(&self, _: &[String]) -> Option<Vec<Program>> {
        None
    }

    fn store(&self) -> &'static str {
        shellship_ui::words::PASSWORD_STORE
    }
    fn keeps_secrets(&self) -> bool {
        (host().keeps_secrets)()
    }
    fn secret(&self, of: &Owner) -> Option<String> {
        let of = owner(of);
        let answer = asks(|req| (host().find_secret)(req, List::new(&pairs(&of)))).recv().ok()??;
        String::from_utf8(answer).ok()
    }
    fn keep_secret(&self, of: &Owner, secret: &str) -> Result<(), String> {
        let (label, of) = (of.label(), owner(of));
        let answer = asks(|req| (host().keep_secret)(req, Text::new(label.as_bytes()), List::new(&pairs(&of)), Text::new(secret.as_bytes()))).recv();
        answer.ok().flatten().map_or(Ok(()), |problem| Err(String::from_utf8_lossy(&problem).into_owned()))
    }

    fn copy_text(&self, text: &str) {
        (host().copy_text)(Text::new(text.as_bytes()));
    }
    fn offer(&self, o: Offer) -> bool {
        let forms: Vec<Pair> = o.forms.iter().map(|(n, v)| Pair { name: Text::new(n.as_bytes()), value: Text::new(v.as_bytes()) }).collect();
        let files: Vec<Text> = o.files.iter().map(|f| path(f)).collect();
        (host().offer)(List::new(&forms), List::new(&files), Text::new(o.text.as_bytes()), o.cut)
    }
    fn read_clipboard(&self, then: Box<dyn FnOnce(Forms)>) {
        then(Box::new(|form| given(|to, take| (host().clipboard)(Text::new(form.as_bytes()), to, take))));
    }
    fn clear_clipboard(&self) {
        (host().clear_clipboard)();
    }

    fn drag(&self, files: Vec<PathBuf>) -> Result<(), String> {
        let files: Vec<Text> = files.iter().map(|f| path(f)).collect();
        (host().drag_files)(List::new(&files));
        Ok(())
    }

    fn choose(&self, title: &str, folder: bool, from: Option<&Path>) -> LocalFuture<Option<PathBuf>> {
        file(asks(|req| (host().choose)(req, Text::new(title.as_bytes()), folder, from.map_or(Text::NONE, path))))
    }
    fn save(&self, title: &str, name: &str) -> LocalFuture<Option<PathBuf>> {
        file(asks(|req| (host().save)(req, Text::new(title.as_bytes()), Text::new(name.as_bytes()))))
    }
}

/// The file that was chosen. The wait has a thread, as that for a secret has.
fn file(answer: mpsc::Receiver<Option<Vec<u8>>>) -> LocalFuture<Option<PathBuf>> {
    use std::os::unix::ffi::OsStringExt;
    Box::pin(async move { shellship_ui::system::blocking(move || answer.recv().ok().flatten()).await.map(|f| PathBuf::from(std::ffi::OsString::from_vec(f))) })
}
