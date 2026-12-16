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

/// A local file to preview `loc` from: the file itself, or a copy of a server
/// file in ~/.cache/shellship/preview (refused over MAX_REMOTE bytes).
pub async fn fetch(loc: &crate::vfs::Location, size: u64) -> Result<std::path::PathBuf, String> {
    use crate::vfs::Location;
    match loc {
        Location::Local(p) => Ok(p.clone()),
        Location::Remote { server, path } => {
            if size > MAX_REMOTE {
                return Err("Too large to preview from the server (over 50 MB)".into());
            }
            let local = crate::util::cache_dir().join("shellship").join("preview").join(server.label()).join(path.trim_start_matches('/'));
            let conn = crate::conn::get(server).await?;
            let (p, l) = (path.clone(), local.clone());
            crate::rt::run(async move {
                if let Some(d) = l.parent() {
                    std::fs::create_dir_all(d)?;
                }
                let pool = shellship_core::transfer::Pool::open(conn.master.clone(), 1).await?;
                shellship_core::transfer::get_file(&pool, &p, &l, &Default::default(), &Default::default()).await.map(|_| ())
            })
            .await
            .map_err(|e| format!("{e:#}"))?;
            Ok(local)
        }
    }
}
