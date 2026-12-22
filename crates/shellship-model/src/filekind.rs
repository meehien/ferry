//! Kinds of files by their names, so that files on servers are known without
//! reading them: the icons of the GTK version, and the groups of lists.

/// The groups by kind, in the order of a list. Folders are above them.
pub const GROUPS: [&str; 13] = ["Archives", "Audio", "Code and Scripts", "Configuration", "Databases", "Disk Images", "Documents", "Fonts", "Images", "Logs", "Programs", "Videos", "Other Files"];

/// Index in [`GROUPS`].
pub fn group(name: &str, executable: bool) -> usize {
    let title = match icon(name) {
        Some("shellship-archive") => "Archives",
        Some("shellship-audio") => "Audio",
        Some("shellship-code" | "shellship-script") => "Code and Scripts",
        Some("shellship-config") => "Configuration",
        Some("shellship-database") => "Databases",
        Some("shellship-diskimage") => "Disk Images",
        Some("shellship-pdf" | "shellship-text" | "shellship-spreadsheet") => "Documents",
        Some("shellship-font") => "Fonts",
        Some("shellship-image") => "Images",
        Some("shellship-log") => "Logs",
        Some("shellship-executable") => "Programs",
        Some("shellship-video") => "Videos",
        _ => match extension(&name.to_ascii_lowercase()) {
            "doc" | "docx" | "odt" | "rtf" | "ppt" | "pptx" | "odp" | "epub" | "tex" | "ps" => "Documents",
            _ if executable => "Programs",
            _ => "Other Files",
        },
    };
    GROUPS.iter().position(|g| *g == title).unwrap_or(GROUPS.len() - 1)
}

/// Name of the icon, for names that are known.
pub fn icon(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    by_name(&lower).or_else(|| by_extension(extension(&lower)))
}

fn extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, e)| e)
}

fn by_name(lower: &str) -> Option<&'static str> {
    Some(match lower {
        "license" | "licence" | "copying" | "readme" | "authors" | "changelog" | "notice" => "shellship-text",
        "makefile" | "dockerfile" | "containerfile" | "justfile" | "pkgbuild" | "cmakelists.txt" => "shellship-code",
        ".env" | ".gitignore" | ".gitattributes" | ".htaccess" | ".editorconfig" | ".dockerignore" | ".npmrc" | ".bashrc" | ".zshrc" | ".profile" => "shellship-config",
        _ if lower.starts_with(".env.") => "shellship-config",
        _ => return None,
    })
}

fn by_extension(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "rs" | "c" | "h" | "cc" | "cpp" | "hpp" | "py" | "js" | "mjs" | "ts" | "jsx" | "tsx" | "php" | "rb" | "go" | "java" | "kt" | "swift" | "cs" | "html" | "htm" | "css" | "scss" | "json" | "xml" | "lua" | "pl" | "vue" | "svelte" | "zig" | "dart" | "qml" => "shellship-code",
        "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "env" | "lock" | "properties" | "service" | "desktop" => "shellship-config",
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => "shellship-script",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff" | "avif" | "heic" | "psd" | "xcf" => "shellship-image",
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "lz4" | "deb" | "rpm" | "apk" | "jar" => "shellship-archive",
        "pdf" => "shellship-pdf",
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "m4a" | "opus" | "aac" => "shellship-audio",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" => "shellship-video",
        "csv" | "tsv" | "xls" | "xlsx" | "ods" => "shellship-spreadsheet",
        "sql" | "sqlite" | "sqlite3" | "db" | "mdb" => "shellship-database",
        "iso" | "img" | "dmg" | "qcow2" | "vmdk" | "vdi" => "shellship-diskimage",
        "ttf" | "otf" | "woff" | "woff2" => "shellship-font",
        "log" => "shellship-log",
        "txt" | "md" | "markdown" | "rst" | "adoc" | "org" => "shellship-text",
        "exe" | "bin" | "appimage" | "so" => "shellship-executable",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups() {
        for (name, title) in [("a.PNG", "Images"), ("deploy.sh", "Code and Scripts"), ("report.pdf", "Documents"), ("letter.docx", "Documents"), ("x.tar.gz", "Archives"), (".env", "Configuration"), ("strange", "Other Files")] {
            assert_eq!(GROUPS[group(name, false)], title, "{name}");
        }
        assert_eq!(GROUPS[group("a.out", true)], "Programs");
    }
}
