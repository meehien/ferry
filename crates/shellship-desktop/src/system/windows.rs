use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use shellship_ui::draw::Colour;
use shellship_ui::system::{Program, drives};
use slint::winit_030::winit::platform::windows::{CornerPreference, WindowExtWindows};
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::{Theme, Window};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GlobalFree, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Registry::{HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, KEY_READ, REG_EXPAND_SZ, REG_SZ, RRF_RT_REG_DWORD, RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegQueryValueExW};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass, SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHLoadIndirectString, ShellExecuteExW, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetClientRect, GetCursorPos, HICON, HTMAXBUTTON, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON, SendMessageW, WM_DPICHANGED, WM_SETICON, IsZoomed, MB_ICONERROR, MessageBoxW, SW_SHOWNORMAL, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SPI_GETSCREENREADER, SystemParametersInfoW, WM_GETOBJECT,
};

use crate::top::Bar;

pub use super::store::{keep_secret, secret};

/// Where passwords go, in the text of a checkbox.
pub const STORE: &str = "Credential Manager";
pub const MONO: &str = "Consolas";

/// Of a text, and of one that says less, in pixels. Windows writes its own windows in one size, which the user can change.
pub fn text_sizes() -> (f32, f32) {
    // SAFETY: a structure of numbers, for which 0 is a value; it is filled in when the call works.
    let height = unsafe {
        let mut m: NONCLIENTMETRICSW = std::mem::zeroed();
        m.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        (SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, m.cbSize, (&raw mut m).cast(), 0, 96) != 0).then_some(m.lfMessageFont.lfHeight)
    };
    let size = height.map_or(12.0, |h| h.unsigned_abs() as f32).clamp(11.0, 18.0);
    (size, size)
}

/// ShellShip draws the window itself and only what has changed. With OpenGL each picture is a whole new one and waits for the
/// screen, so on a large screen the menus came after the pointer.
pub fn backend() -> Result<(), slint::PlatformError> {
    if std::env::var_os("SLINT_BACKEND").is_some() {
        return Ok(());
    }
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into()).select()
}

/// They are in the window.
pub fn menus() {}

pub fn start() {
    if let Ok(s) = windows_native_keyring_store::Store::new() {
        keyring_core::set_default_store(s);
    }
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn text(buffer: &[u16]) -> String {
    String::from_utf16_lossy(&buffer[..buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len())])
}

/// To the Recycle Bin.
pub fn trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// With the program that Windows has for it.
pub fn open(path: &Path) -> Result<(), String> {
    let (verb, file) = (wide("open"), wide(path));
    // SAFETY: both texts end with 0 and live until it returns.
    let r = unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL) } as usize;
    match r {
        33.. => Ok(()),
        31 => Err("no program is set for this kind of file".into()),
        _ => Err(std::io::Error::last_os_error().to_string()),
    }
}

/// The argument that makes this program open a file with an app from the Store.
/// Such an app has no command of its own, only a class in the registry.
const OPEN_WITH: &str = "--open-with";

/// Do that, if it is what the program was started for.
pub fn opened_with() -> Option<Result<(), String>> {
    let args: Vec<_> = std::env::args_os().skip(1).take(4).collect();
    let [flag, class, file] = args.as_slice() else { return None };
    (flag == OPEN_WITH).then(|| open_with(class, Path::new(file)))
}

fn open_with(class: &OsStr, file: &Path) -> Result<(), String> {
    let file = std::path::absolute(file).map_err(|e| e.to_string())?;
    let (verb, file, class) = (wide("open"), wide(file), wide(class));
    // SAFETY: the texts end with 0 and live until it returns; all that is not set is 0, which means nothing.
    unsafe {
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        (i.lpVerb, i.lpFile, i.lpClass, i.nShow) = (verb.as_ptr(), file.as_ptr(), class.as_ptr(), SW_SHOWNORMAL);
        if ShellExecuteExW(&mut i) != 0 { Ok(()) } else { Err(std::io::Error::last_os_error().to_string()) }
    }
}

/// Without a window of our own.
pub fn complain(message: &str) {
    let (text, title) = (wide(message), wide("ShellShip"));
    // SAFETY: both texts end with 0 and live until it returns.
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

/// Where the pointer is on the screen.
pub fn pointer() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: it writes only `p`.
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

/// Apps are to be dark.
pub fn dark() -> bool {
    let (key, name) = (wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), wide("AppsUseLightTheme"));
    let (mut light, mut size) = (1u32, 4u32);
    // SAFETY: it writes at most the 4 bytes of `light`.
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&raw mut light).cast(), &mut size) };
    r == ERROR_SUCCESS && light == 0
}

// ---- the title bar ----------------------------------------------------------------------------

/// How wide a button of the window is (ui/top.slint), and what is left to the edge that changes the size.
const BUTTON: f32 = 46.0;
const EDGE: f32 = 5.0;

thread_local! {
    /// How high our title bar is in pixels, or 0, and how large a pixel of the interface is.
    static TITLE: Cell<(f32, f32)> = const { Cell::new((0.0, 1.0)) };
}

pub fn dress(window: &Window, bar: Bar) {
    let ours = matches!(bar, Bar::Ours(_));
    window.set_undecorated_shadow(ours);
    window.set_corner_preference(CornerPreference::Round);
    let scale = window.scale_factor() as f32;
    TITLE.set((if let Bar::Ours(h) = bar { h * scale } else { 0.0 }, scale));
    if let Ok(RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) {
        // SAFETY: the window is of this thread. A second call changes nothing.
        unsafe { SetWindowSubclass(h.hwnd.get() as HWND, Some(title), 1, 0) };
        own_icons(h.hwnd.get() as HWND);
    }
}

/// A window beside the main one has the title bar of Windows in the colours of the theme, with the program's icon. Windows 10
/// knows only light and dark.
pub fn dress_beside(window: &Window, dark: bool, bar: Colour, text: Colour) {
    use slint::winit_030::winit::platform::windows::{Color, IconExtWindows};
    window.set_theme(Some(if dark { Theme::Dark } else { Theme::Light }));
    window.set_title_background_color(Some(Color::from_rgb(bar.r, bar.g, bar.b)));
    window.set_title_text_color(Color::from_rgb(text.r, text.g, text.b));
    window.set_window_icon(slint::winit_030::winit::window::Icon::from_resource(1, None).ok());
}

/// The program's icon in the title bar and in the taskbar, each in the size that this screen shows: Windows picks the
/// drawing of that size from the program, and does not scale another one.
fn own_icons(window: HWND) {
    thread_local! { static NOW: Cell<(HWND, u32, [HICON; 2])> = const { Cell::new((null_mut(), 0, [null_mut(); 2])) }; }
    // SAFETY: the window is of this thread. The icons that it had before are ours, and it has the new ones then.
    unsafe {
        let dpi = GetDpiForWindow(window);
        let (before, was, old) = NOW.get();
        if dpi == 0 || (window, dpi) == (before, was) {
            return;
        }
        let mut new = [null_mut(); 2];
        for (i, (which, side)) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)].into_iter().enumerate() {
            let side = GetSystemMetricsForDpi(side, dpi);
            // app.rc has it under the number 1.
            new[i] = LoadImageW(GetModuleHandleW(null()), 1 as *const u16, IMAGE_ICON, side, side, LR_DEFAULTCOLOR);
            if !new[i].is_null() {
                SendMessageW(window, WM_SETICON, which as WPARAM, new[i] as LPARAM);
            }
        }
        NOW.set((window, dpi, new));
        old.into_iter().filter(|i| !i.is_null()).for_each(|i| {
            DestroyIcon(i);
        });
    }
}

/// The number in a question about the accessible objects of a window.
const UIA_ROOT: i32 = -25;

/// A program that reads the screen to the user is running.
fn read_aloud() -> bool {
    let mut on: i32 = 0;
    // SAFETY: it writes one number.
    unsafe { SystemParametersInfoW(SPI_GETSCREENREADER, 0, (&raw mut on).cast(), 0) != 0 && on != 0 }
}

/// Windows 11 shows its layouts beside a button only if it knows that this one makes the window large.
/// It then has the pointer for itself, so that the button hears from here what happens to it.
unsafe extern "system" fn title(window: HWND, message: u32, w: WPARAM, l: LPARAM, _id: usize, _data: usize) -> LRESULT {
    let on_button = w as u32 == HTMAXBUTTON;
    match message {
        // Many programs ask every window what is in it. From the first answer on, Windows is told of each change, and a new
        // size changes the place of everything: 7 ms each time, half of what drawing the window takes. Only those for
        // people who can't see the screen get an answer, and they tell Windows that they are there.
        WM_GETOBJECT if l as i32 == UIA_ROOT && !read_aloud() => return 0,
        WM_NCHITTEST if is_zoom(window, l) => return HTMAXBUTTON as LRESULT,
        WM_NCMOUSEMOVE => {
            hover(on_button);
            if on_button {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: window, dwHoverTime: 0 };
                // SAFETY: it reads only `t`.
                unsafe { TrackMouseEvent(&mut t) };
                return 0;
            }
        }
        WM_NCMOUSELEAVE => hover(false),
        WM_DPICHANGED => own_icons(window),
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if on_button => return 0,
        WM_NCLBUTTONUP if on_button => {
            let _ = slint::invoke_from_event_loop(|| crate::top::button(1));
            return 0;
        }
        _ => {}
    }
    // SAFETY: what came in goes on.
    unsafe { DefSubclassProc(window, message, w, l) }
}

fn is_zoom(window: HWND, at: LPARAM) -> bool {
    let (height, scale) = TITLE.get();
    let mut p = POINT { x: i32::from(at as i16), y: i32::from((at >> 16) as i16) };
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: both write only what is passed.
    let large = unsafe {
        ScreenToClient(window, &mut p);
        GetClientRect(window, &mut r);
        IsZoomed(window) != 0
    };
    in_zoom(p.x as f32, p.y as f32, r.right as f32, height, scale, large)
}

fn in_zoom(x: f32, y: f32, width: f32, height: f32, scale: f32, large: bool) -> bool {
    let top = if large { 0.0 } else { EDGE * scale };
    (top..height).contains(&y) && (width - 2.0 * BUTTON * scale..width - BUTTON * scale).contains(&x)
}

fn hover(on: bool) {
    thread_local! { static NOW: Cell<bool> = const { Cell::new(false) }; }
    if NOW.replace(on) != on {
        let _ = slint::invoke_from_event_loop(move || crate::screen::window().ui.set_zoom_hover(on));
    }
}

pub fn zoomed(_window: &Window) -> bool {
    false
}

// ---- programs -------------------------------------------------------------------------------

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: it was opened by `Key::open` and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn open(root: HKEY, path: &str) -> Option<Key> {
        let mut key = null_mut();
        // SAFETY: the path ends with 0, and `key` is written only on success.
        (unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut key) } == ERROR_SUCCESS).then_some(Key(key))
    }

    /// A text ("": the one of the key itself).
    fn text(&self, name: &str) -> Option<String> {
        let (mut kind, mut buffer) = (0, vec![0u16; 2048]);
        let mut size = buffer.len() as u32 * 2;
        // SAFETY: it writes at most `size` bytes into the buffer.
        let r = unsafe { RegQueryValueExW(self.0, wide(name).as_ptr(), null(), &mut kind, buffer.as_mut_ptr().cast(), &mut size) };
        (r == ERROR_SUCCESS && (kind == REG_SZ || kind == REG_EXPAND_SZ)).then(|| text(&buffer[..size as usize / 2])).filter(|t| !t.is_empty())
    }

    fn names(&self, keys: bool) -> Vec<String> {
        let mut all = Vec::new();
        for n in 0.. {
            let mut buffer = [0u16; 512];
            let mut size = buffer.len() as u32;
            // SAFETY: both write at most `size` characters into the buffer.
            let r = unsafe {
                if keys { RegEnumKeyExW(self.0, n, buffer.as_mut_ptr(), &mut size, null(), null_mut(), null_mut(), null_mut()) } else { RegEnumValueW(self.0, n, buffer.as_mut_ptr(), &mut size, null(), null_mut(), null_mut(), null_mut()) }
            };
            if r != ERROR_SUCCESS {
                break;
            }
            all.push(text(&buffer));
        }
        all
    }
}

/// "%1" and its kind as ours, and `%SystemRoot%` as what it stands for. None: it has no file to open.
fn line(command: &str) -> Option<String> {
    let mut all = command.to_string();
    for name in ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "LocalAppData", "ProgramW6432", "windir"] {
        if let Ok(v) = std::env::var(name) {
            for n in [name.to_string(), name.to_lowercase(), name.to_uppercase()] {
                all = all.replace(&format!("%{n}%"), &v);
            }
        }
    }
    for p in ["%1", "%L", "%l", "%V", "%v"] {
        all = all.replace(p, "{file}");
    }
    let program = exe(&all)?;
    if !Path::new(&program).is_file() {
        return None;
    }
    let mut rest = all.trim_start();
    rest = rest.strip_prefix(&format!("\"{program}\"")).or_else(|| rest.strip_prefix(program.as_str())).unwrap_or_default().trim();
    let rest = if rest.contains("{file}") { rest.replace("%*", "") } else { format!("{} \"{{file}}\"", rest.replace("%*", "")) };
    Some(format!("\"{program}\" {}", rest.trim()))
}

/// An app from the Store: what tells it from the others, and its line.
fn store_app(class: &str) -> Option<(String, String)> {
    let id = Key::open(HKEY_CLASSES_ROOT, &format!(r"{class}\shell\open"))?.text("AppUserModelID")?;
    let me = std::env::current_exe().ok()?;
    Some((id, format!("\"{}\" {OPEN_WITH} {class} \"{{file}}\"", me.display())))
}

/// The program of a command. Without quotes its path can have spaces.
fn exe(command: &str) -> Option<String> {
    let c = command.trim_start();
    if let Some(q) = c.strip_prefix('"') {
        return q.split_once('"').map(|(p, _)| p.to_string());
    }
    let end = c.to_ascii_lowercase().find(".exe")? + 4;
    Some(c[..end].to_string())
}

/// What Windows calls the program.
fn name(program: &str, key: &str) -> String {
    let own = Key::open(HKEY_CLASSES_ROOT, key).and_then(|k| k.text("FriendlyAppName")).or_else(|| Key::open(HKEY_CLASSES_ROOT, &format!(r"{key}\Application")).and_then(|k| k.text("ApplicationName")));
    let seen = || Key::open(HKEY_CURRENT_USER, r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache").and_then(|k| k.text(&format!("{program}.FriendlyAppName")));
    let stem = || Path::new(program).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    match own.or_else(seen) {
        Some(n) if n.starts_with('@') => {
            let mut buffer = [0u16; 512];
            // SAFETY: it writes at most the length that is passed.
            let r = unsafe { SHLoadIndirectString(wide(&n).as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32, null_mut()) };
            if r == 0 { text(&buffer) } else { stem() }
        }
        Some(n) => n,
        None => stem(),
    }
}

/// The programs that are registered for these kinds of files, and then the others that open files.
pub fn programs(names: &[String]) -> Vec<Program> {
    let mut all: Vec<Program> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |key: &str, fits: bool| {
        if Key::open(HKEY_CLASSES_ROOT, key).is_none_or(|k| k.names(false).iter().any(|n| n.eq_ignore_ascii_case("NoOpenWith"))) {
            return;
        }
        if let Some((id, line)) = store_app(key) {
            if seen.insert(id.to_lowercase()) {
                all.push(Program { name: name(id.split(['_', '!']).next().unwrap_or_default(), key), line, fits });
            }
            return;
        }
        let found = ["open", "edit"].iter().find_map(|verb| Key::open(HKEY_CLASSES_ROOT, &format!(r"{key}\shell\{verb}\command"))?.text(""));
        if let Some(l) = found.as_deref().and_then(line)
            && let Some(program) = exe(&l)
            && seen.insert(program.to_lowercase())
        {
            all.push(Program { name: name(&program, key), line: l, fits });
        }
    };
    let ends: HashSet<String> = names.iter().filter_map(|n| Path::new(n).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))).collect();
    for e in &ends {
        let own = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{e}");
        let ids = [
            Key::open(HKEY_CURRENT_USER, &format!(r"{own}\UserChoice")).and_then(|k| k.text("ProgId")).into_iter().collect::<Vec<_>>(),
            Key::open(HKEY_CLASSES_ROOT, e).and_then(|k| k.text("")).into_iter().collect(),
            Key::open(HKEY_CURRENT_USER, &format!(r"{own}\OpenWithProgids")).map(|k| k.names(false)).unwrap_or_default(),
            Key::open(HKEY_CLASSES_ROOT, &format!(r"{e}\OpenWithProgids")).map(|k| k.names(false)).unwrap_or_default(),
        ];
        for id in ids.iter().flatten().filter(|i| !i.is_empty()) {
            add(id, true);
        }
        for app in Key::open(HKEY_CLASSES_ROOT, &format!(r"{e}\OpenWithList")).map(|k| k.names(true)).unwrap_or_default() {
            add(&format!(r"Applications\{app}"), true);
        }
    }
    for app in Key::open(HKEY_CLASSES_ROOT, "Applications").map(|k| k.names(true)).unwrap_or_default() {
        add(&format!(r"Applications\{app}"), false);
    }
    let from = all.iter().take_while(|a| a.fits).count();
    all[from..].sort_by_key(|a| a.name.to_lowercase());
    all
}

// ---- the clipboard and dragging -----------------------------------------------------------------

struct Board;

impl Board {
    fn open() -> Option<(Board, u32)> {
        // SAFETY: the name ends with 0; the clipboard is closed when Board is dropped.
        unsafe {
            let form = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
            (form != 0 && OpenClipboard(null_mut()) != 0).then_some((Board, form))
        }
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        // SAFETY: it is open.
        unsafe { CloseClipboard() };
    }
}

const MOVE: u32 = 2;

/// The files that were just put on the clipboard are moved when they are pasted.
pub fn mark_cut() {
    let Some((_board, form)) = Board::open() else { return };
    // SAFETY: the memory has 4 bytes, and belongs to the clipboard once that has taken it.
    unsafe {
        let m = GlobalAlloc(GMEM_MOVEABLE, 4);
        let p = GlobalLock(m).cast::<u32>();
        if p.is_null() {
            return;
        }
        p.write_unaligned(MOVE);
        GlobalUnlock(m);
        if SetClipboardData(form, m).is_null() {
            GlobalFree(m);
        }
    }
}

/// The files on the clipboard are to be moved.
pub fn is_cut() -> bool {
    let Some((_board, form)) = Board::open() else { return false };
    // SAFETY: the data stays while the clipboard is open, and it is read only where it is large enough.
    unsafe {
        let m = GetClipboardData(form);
        if m.is_null() || GlobalSize(m) < 4 {
            return false;
        }
        let p = GlobalLock(m).cast::<u32>();
        let on = !p.is_null() && p.read_unaligned() & MOVE != 0;
        GlobalUnlock(m);
        on
    }
}

/// Give files to another program: it takes them where the button is let go.
pub fn drag(window: &impl slint::winit_030::winit::raw_window_handle::HasWindowHandle, files: Vec<PathBuf>) -> Result<(), String> {
    drag::start_drag(window, drag::DragItem::Files(files), drag::Image::Raw(include_bytes!("../../icon.ico").to_vec()), |_, _| {}, drag::Options::default()).map_err(|e| e.to_string())
}

/// The drives, with their names.
pub fn devices() -> Vec<(PathBuf, String)> {
    drives().into_iter().map(|(p, name)| {
        let letter = p.display().to_string().trim_end_matches('\\').to_string();
        let title = if name.is_empty() { letter } else { format!("{name} ({letter})") };
        (p, title)
    }).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_that_makes_the_window_large() {
        // A window of 1000 x 800 at 125 %, whose title bar has 40 pixels.
        let on = |x, y, large| in_zoom(x, y, 1000.0, 40.0, 1.25, large);
        assert!(on(900.0, 20.0, false) && !on(884.0, 20.0, false) && !on(943.0, 20.0, false));
        assert!(!on(900.0, 3.0, false) && on(900.0, 3.0, true) && !on(900.0, 40.0, true));
        assert!(!in_zoom(900.0, 0.0, 1000.0, 0.0, 1.25, true), "the title bar of Windows");
    }

    #[test]
    fn commands_of_the_registry() {
        // Notepad can be missing.
        let cmd = format!(r"{}\System32\cmd.exe", std::env::var("SystemRoot").unwrap());
        for c in [format!("\"{cmd}\" \"%1\""), format!("{cmd} %1"), r"%SystemRoot%\System32\cmd.exe".into()] {
            let l = line(&c).unwrap();
            assert!(l.starts_with(&format!("\"{cmd}\" ")) && l.contains("{file}"), "{l}");
        }
        assert_eq!(line(r#""C:\no\such.exe" "%1""#), None);
        let all = programs(&["a.png".into()]);
        for a in &all {
            println!("{} {} | {}", a.fits, a.name, a.line);
            assert!(!a.name.is_empty() && !a.name.starts_with(['@', '{']) && a.line.contains("{file}"), "{} {}", a.name, a.line);
        }
        assert!(!all.is_empty() && open_with("no-such-class".as_ref(), Path::new(r"C:\no\such.png")).is_err());
    }
}
