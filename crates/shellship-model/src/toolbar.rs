//! Editing the toolbar layout (`settings::ToolbarLayout`), shared by both
//! front ends' Customize Toolbar: dropping items into the three zones, moving
//! them, removing them. Each front end has its own catalogue of items; spacers
//! and separators are the items that may appear more than once.

use crate::settings::{ToolbarLayout, Zone};

/// Fixed space, flexible space (takes the free width) and a separator line.
pub const SPACERS: [&str; 3] = ["space", "flex-space", "separator"];

pub fn repeatable(id: &str) -> bool {
    SPACERS.contains(&id)
}

/// A drag: "tb:<zone>:<index>" for an item on the toolbar, "add:<id>" for one
/// from the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    Placed(Zone, usize),
    New(String),
}

/// `known`: whether the front end has an item with this id.
pub fn parse_payload(s: &str, known: impl Fn(&str) -> bool) -> Option<Payload> {
    if let Some(rest) = s.strip_prefix("tb:") {
        let (z, i) = rest.split_once(':')?;
        return Some(Payload::Placed(Zone::parse(z)?, i.parse().ok()?));
    }
    s.strip_prefix("add:").filter(|id| known(id)).map(|id| Payload::New(id.to_string()))
}

/// Apply a drop of `payload` at `index` in `zone`, or remove it from the
/// toolbar when `target` is None (dropped back on the palette).
pub fn apply_drop(layout: &mut ToolbarLayout, payload: Payload, target: Option<(Zone, usize)>) {
    let (id, index) = match payload {
        Payload::Placed(z, i) => {
            if i >= layout.zone(z).len() {
                return;
            }
            let id = layout.zone_mut(z).remove(i);
            // Moving right within the same zone: the removal shifted the target.
            let index = match target {
                Some((tz, ti)) if tz == z && ti > i => ti - 1,
                Some((_, ti)) => ti,
                None => return,
            };
            (id, index)
        }
        Payload::New(id) => {
            let Some((_, mut ti)) = target else { return };
            if !repeatable(&id) {
                // A single-instance item that is already there moves instead.
                for z in Zone::ALL {
                    if let Some(pos) = layout.zone(z).iter().position(|x| *x == id) {
                        layout.zone_mut(z).remove(pos);
                        if Some(z) == target.map(|t| t.0) && pos < ti {
                            ti -= 1;
                        }
                    }
                }
            }
            (id, ti)
        }
    };
    let (zone, _) = target.expect("checked above");
    let list = layout.zone_mut(zone);
    let index = index.min(list.len());
    list.insert(index, id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_within_zone() {
        let mut l = ToolbarLayout::default(); // end: favorites connect terminal edit vscode sync
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), Some((Zone::End, 3)));
        assert_eq!(l.end, ["connect", "terminal", "favorites", "edit", "vscode", "sync"]);
        apply_drop(&mut l, Payload::Placed(Zone::End, 4), Some((Zone::End, 0)));
        assert_eq!(l.end, ["vscode", "connect", "terminal", "favorites", "edit", "sync"]);
    }

    #[test]
    fn move_between_zones_add_and_remove() {
        let mut l = ToolbarLayout::default();
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), Some((Zone::Start, 0)));
        assert_eq!(l.start[0], "favorites");
        assert!(!l.end.contains(&"favorites".to_string()));
        // Adding an item that is already present moves it.
        apply_drop(&mut l, Payload::New("favorites".into()), Some((Zone::End, 99)));
        assert_eq!(l.end.last().unwrap(), "favorites");
        assert!(!l.start.contains(&"favorites".to_string()));
        // Spacers repeat.
        for id in ["space", "space", "flex-space", "separator", "flex-space"] {
            apply_drop(&mut l, Payload::New(id.into()), Some((Zone::End, 0)));
        }
        assert_eq!(l.end.iter().filter(|i| *i == "space").count(), 2);
        assert_eq!(l.end.iter().filter(|i| *i == "flex-space").count(), 2);
        // Removal.
        apply_drop(&mut l, Payload::Placed(Zone::End, 0), None);
        assert_eq!(l.end.iter().filter(|i| *i == "flex-space").count(), 1);
    }

    #[test]
    fn payloads() {
        let known = |id: &str| id == "sync";
        assert_eq!(parse_payload("tb:end:2", known), Some(Payload::Placed(Zone::End, 2)));
        assert_eq!(parse_payload("add:sync", known), Some(Payload::New("sync".into())));
        assert!(parse_payload("add:nope", known).is_none());
        assert!(parse_payload("tb:middle:1", known).is_none());
    }
}
