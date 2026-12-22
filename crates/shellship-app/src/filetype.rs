//! File-type classification for ShellShip's colour file icons.
//!
//! ShellShip ships its own full-colour icon set (data/icons/scalable/mimetypes),
//! because desktop themes (Breeze 6, Adwaita) draw small file icons as
//! monochrome line art. Classification is by name first, then by the content
//! type guessed from the name, so it works for remote files without reading them.

use gtk::gio;

/// Icon name for an entry.
pub fn icon_for(name: &str, is_dir: bool, executable: bool) -> &'static str {
    if is_dir {
        return "shellship-folder";
    }
    if let Some(icon) = shellship_model::filekind::icon(name) {
        return icon;
    }
    let (ct, _) = gio::content_type_guess(Some(name), None);
    let ct = ct.as_str();
    let family = ct.split('/').next().unwrap_or("");
    match family {
        "image" => "shellship-image",
        "audio" => "shellship-audio",
        "video" => "shellship-video",
        "font" => "shellship-font",
        "text" => "shellship-text",
        _ if executable => "shellship-executable",
        _ => "shellship-file",
    }
}

#[cfg(test)]
mod tests {
    use super::icon_for;

    #[test]
    fn classification() {
        assert_eq!(icon_for("src", true, false), "shellship-folder");
        assert_eq!(icon_for("index.php", false, false), "shellship-code");
        assert_eq!(icon_for(".env", false, false), "shellship-config");
        assert_eq!(icon_for("deploy.sh", false, true), "shellship-script");
        assert_eq!(icon_for("release-2026-12-14.tar.gz", false, false), "shellship-archive");
        assert_eq!(icon_for("db-dump-2026-12-15.sql.gz", false, false), "shellship-archive");
        assert_eq!(icon_for("schema.sql", false, false), "shellship-database");
        assert_eq!(icon_for("LICENSE", false, false), "shellship-text");
        assert_eq!(icon_for("deploy.log", false, false), "shellship-log");
        assert_eq!(icon_for("logo.PNG", false, false), "shellship-image");
        assert_eq!(icon_for("a.out", false, true), "shellship-executable");
    }
}
