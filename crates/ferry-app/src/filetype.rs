//! File-type classification for Ferry's colour file icons.
//!
//! Ferry ships its own full-colour icon set (data/icons/scalable/mimetypes),
//! because desktop themes (Breeze 6, Adwaita) draw small file icons as
//! monochrome line art. Classification is by name first, then by the content
//! type guessed from the name, so it works for remote files without reading them.

use gtk::gio;

/// Icon name for an entry.
pub fn icon_for(name: &str, is_dir: bool, executable: bool) -> &'static str {
    if is_dir {
        return "ferry-folder";
    }
    let lower = name.to_ascii_lowercase();
    if let Some(icon) = by_name(&lower) {
        return icon;
    }
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if let Some(icon) = by_extension(ext) {
        return icon;
    }
    let (ct, _) = gio::content_type_guess(Some(name), None);
    let ct = ct.as_str();
    let family = ct.split('/').next().unwrap_or("");
    match family {
        "image" => "ferry-image",
        "audio" => "ferry-audio",
        "video" => "ferry-video",
        "font" => "ferry-font",
        "text" => "ferry-text",
        _ if executable => "ferry-executable",
        _ => "ferry-file",
    }
}

fn by_name(lower: &str) -> Option<&'static str> {
    Some(match lower {
        "license" | "licence" | "copying" | "readme" | "authors" | "changelog" | "notice" => "ferry-text",
        "makefile" | "dockerfile" | "containerfile" | "justfile" | "pkgbuild" | "cmakelists.txt" => "ferry-code",
        ".env" | ".gitignore" | ".gitattributes" | ".htaccess" | ".editorconfig" | ".dockerignore" | ".npmrc" | ".bashrc" | ".zshrc" | ".profile" => "ferry-config",
        _ if lower.starts_with(".env.") => "ferry-config",
        _ => return None,
    })
}

fn by_extension(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "rs" | "c" | "h" | "cc" | "cpp" | "hpp" | "py" | "js" | "mjs" | "ts" | "jsx" | "tsx" | "php" | "rb" | "go" | "java" | "kt" | "swift" | "cs" | "html" | "htm" | "css" | "scss" | "json" | "xml" | "lua" | "pl" | "vue" | "svelte" | "zig" | "dart" | "qml" => "ferry-code",
        "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "env" | "lock" | "properties" | "service" | "desktop" => "ferry-config",
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => "ferry-script",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff" | "avif" | "heic" | "psd" | "xcf" => "ferry-image",
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "lz4" | "deb" | "rpm" | "apk" | "jar" => "ferry-archive",
        "pdf" => "ferry-pdf",
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "m4a" | "opus" | "aac" => "ferry-audio",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" => "ferry-video",
        "csv" | "tsv" | "xls" | "xlsx" | "ods" => "ferry-spreadsheet",
        "sql" | "sqlite" | "sqlite3" | "db" | "mdb" => "ferry-database",
        "iso" | "img" | "dmg" | "qcow2" | "vmdk" | "vdi" => "ferry-diskimage",
        "ttf" | "otf" | "woff" | "woff2" => "ferry-font",
        "log" => "ferry-log",
        "txt" | "md" | "markdown" | "rst" | "adoc" | "org" => "ferry-text",
        "exe" | "bin" | "appimage" | "so" => "ferry-executable",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::icon_for;

    #[test]
    fn classification() {
        assert_eq!(icon_for("src", true, false), "ferry-folder");
        assert_eq!(icon_for("index.php", false, false), "ferry-code");
        assert_eq!(icon_for(".env", false, false), "ferry-config");
        assert_eq!(icon_for("deploy.sh", false, true), "ferry-script");
        assert_eq!(icon_for("release-2026-12-14.tar.gz", false, false), "ferry-archive");
        assert_eq!(icon_for("db-dump-2026-12-15.sql.gz", false, false), "ferry-archive");
        assert_eq!(icon_for("schema.sql", false, false), "ferry-database");
        assert_eq!(icon_for("LICENSE", false, false), "ferry-text");
        assert_eq!(icon_for("deploy.log", false, false), "ferry-log");
        assert_eq!(icon_for("logo.PNG", false, false), "ferry-image");
        assert_eq!(icon_for("a.out", false, true), "ferry-executable");
    }
}
