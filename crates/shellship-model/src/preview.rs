//! Preview (Space): which files show as images, and the text of text files.

use std::path::Path;

/// Server files larger than this are not downloaded for a preview.
pub const MAX_REMOTE: u64 = 50_000_000;
/// Text previews show this much.
pub const MAX_TEXT: usize = 512 * 1024;

pub fn is_image(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "avif"].iter().any(|e| n.ends_with(&format!(".{e}")))
}

/// The text of a file if it looks like text (no NUL bytes early on), and whether it was cut.
pub fn text_of(path: &Path) -> Option<(String, bool)> {
    let data = std::fs::read(path).ok()?;
    if data.iter().take(8192).any(|&b| b == 0) {
        return None;
    }
    let cut = data.len() > MAX_TEXT;
    Some((String::from_utf8_lossy(&data[..data.len().min(MAX_TEXT)]).into_owned(), cut))
}
