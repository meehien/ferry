//! Quick Open's model: candidates (items in both panes, favorites, servers,
//! recent folders), fuzzy scoring and ranking; and Quick Select's patterns.

use crate::places;
use crate::settings;
use crate::vfs::{FileEntry, Location};

#[derive(Clone, Debug)]
pub enum Target {
    Folder(Location),
    File(Location, String),
    /// A favorite with a folder for each pane: its id (places.rs).
    Pair(String),
}

/// One result: `icon` is a freedesktop icon name.
#[derive(Clone, Debug)]
pub struct Cand {
    pub title: String,
    pub detail: String,
    pub icon: String,
    pub target: Target,
}

/// Subsequence match with bonuses for word starts and runs; None if no match.
pub fn score(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut s = 0;
    let mut ti = 0;
    let mut last: Option<usize> = None;
    for qc in query.to_lowercase().chars().filter(|c| !c.is_whitespace()) {
        let pos = (ti..t.len()).find(|&i| t[i] == qc)?;
        s += 10;
        if pos == 0 || matches!(t[pos - 1], '/' | '-' | '_' | '.' | ' ' | ':') {
            s += 15;
        }
        if last == Some(pos.wrapping_sub(1)) {
            s += 8;
        }
        s -= (pos - ti).min(10) as i32;
        last = Some(pos);
        ti = pos + 1;
    }
    // Shorter names first among equals.
    Some(s * 4 - t.len() as i32 / 4)
}

/// Everything Quick Open can go to: the panes' items (active pane first;
/// `panes` holds each pane's folder and listing), favorites, servers, recent
/// folders. `file_icon` names a file's icon. Duplicates are left out.
pub fn candidates(panes: &[(Location, Vec<FileEntry>)], file_icon: impl Fn(&FileEntry) -> String) -> Vec<Cand> {
    let mut out: Vec<Cand> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |c: Cand, out: &mut Vec<Cand>| {
        let key = match &c.target {
            Target::Folder(l) => l.encode(),
            Target::File(l, n) => l.join(n).encode(),
            Target::Pair(id) => id.clone(),
        };
        if seen.insert(key) {
            out.push(c);
        }
    };
    for (dir, entries) in panes {
        for e in entries {
            let c = if e.is_dir {
                Cand { title: e.name.clone(), detail: dir.display(), icon: "folder-symbolic".into(), target: Target::Folder(dir.join(&e.name)) }
            } else {
                Cand { title: e.name.clone(), detail: dir.display(), icon: file_icon(e), target: Target::File(dir.clone(), e.name.clone()) }
            };
            push(c, &mut out);
        }
    }
    for p in places::places() {
        let target = if p.right.is_some() { Target::Pair(p.id()) } else { Target::Folder(p.loc) };
        push(Cand { title: p.name, detail: p.detail, icon: "starred-symbolic".into(), target }, &mut out);
    }
    for s in places::servers() {
        push(Cand { title: crate::sites::title(&s), detail: "Server".into(), icon: "network-server-symbolic".into(), target: Target::Folder(Location::Remote { server: s, path: String::new() }) }, &mut out);
    }
    for r in settings::get().recent {
        if let Some(l) = Location::decode(&r) {
            push(Cand { title: l.name(), detail: l.display(), icon: "document-open-recent-symbolic".into(), target: Target::Folder(l) }, &mut out);
        }
    }
    out
}

/// The best `limit` matches for `query`: by title, or (weaker) by detail.
pub fn rank<'a>(query: &str, all: &'a [Cand], limit: usize) -> Vec<&'a Cand> {
    let mut scored: Vec<(i32, &Cand)> = all.iter().filter_map(|c| score(query, &c.title).map(|s| (s, c)).or_else(|| score(query, &c.detail).map(|s| (s / 3, c)))).collect();
    scored.sort_by_key(|(s, _)| -s);
    scored.into_iter().take(limit).map(|(_, c)| c).collect()
}

/// "*.php *.js, README*": case-insensitive globs.
pub fn matches(patterns: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    patterns.split([' ', ',', ';']).filter(|p| !p.is_empty()).any(|p| shellship_core::native::config::glob(&p.to_lowercase(), &name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy() {
        assert!(score("cfg", "config").is_some());
        assert!(score("xyz", "config").is_none());
        // Word starts and runs beat scattered letters.
        assert!(score("dep", "deploy.log").unwrap() > score("dep", "index.php.bak").unwrap_or(i32::MIN));
        assert!(score("rel", "releases").unwrap() > score("rel", "maintenance.html").unwrap_or(i32::MIN));
    }

    #[test]
    fn patterns() {
        assert!(matches("*.php *.js", "Index.PHP"));
        assert!(matches("img-??.jpg", "img-12.jpg"));
        assert!(!matches("*.php", "index.html"));
        assert!(matches("a*, b*", "beta"));
    }
}
