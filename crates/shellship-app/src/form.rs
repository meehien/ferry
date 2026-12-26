//! The rows of a window in their groups. A group is made again only when it has other rows.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use shellship_ui::draw::{Row, RowKind};

use crate::layout;
use crate::rows::{self, Ctx, Made};
use crate::tiles;

/// A group: its title, where that is, and its rows.
struct Part {
    key: Vec<(String, RowKind, usize)>,
    widget: gtk::Widget,
    title: Option<adw::PreferencesGroup>,
    rows: Vec<Made>,
}

pub struct Form {
    ctx: Rc<Ctx>,
    pub widget: gtk::Box,
    /// The rows stand in two columns, by turns.
    halves: bool,
    parts: RefCell<Vec<Part>>,
    shown: RefCell<Vec<Row>>,
}

impl Form {
    pub fn new(ctx: &Rc<Ctx>, halves: bool) -> Form {
        let widget = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(if ctx.question { layout::units(1) } else { layout::units(4) }).visible(false).build();
        Form { ctx: ctx.clone(), widget, halves, parts: RefCell::default(), shown: RefCell::default() }
    }

    pub fn show(&self, all: &[Row]) {
        if *self.shown.borrow() == all {
            return;
        }
        self.shown.replace(all.to_vec());
        self.ctx.busy.set(true);
        let groups = groups(all, self.ctx.question);
        let mut parts = self.parts.borrow_mut();
        let stay = groups.len().min(parts.len());
        for old in parts.drain(stay..) {
            self.widget.remove(&old.widget);
        }
        for (n, group) in groups.iter().enumerate() {
            let key: Vec<_> = group.iter().map(|r| (r.id.clone(), r.kind, if r.kind == RowKind::Buttons { r.buttons.len() } else { usize::from(rows::is_bare(r)) })).collect();
            if parts.get(n).is_none_or(|p| p.key != key) {
                let part = self.part(key, group);
                self.widget.insert_child_after(&part.widget, n.checked_sub(1).map(|n| &parts[n].widget));
                if n < parts.len() {
                    self.widget.remove(&parts[n].widget);
                    parts[n] = part;
                } else {
                    parts.push(part);
                }
            }
            parts[n].show(group);
        }
        self.widget.set_visible(!all.is_empty());
        self.ctx.busy.set(false);
    }

    fn part(&self, key: Vec<(String, RowKind, usize)>, all: &[&Row]) -> Part {
        let ctx = &self.ctx;
        if ctx.question {
            let widget = layout::column(0);
            let rows: Vec<Made> = all.iter().map(|r| rows::make(ctx, r)).collect();
            for (n, (m, r)) in rows.iter().zip(all).enumerate() {
                // The second field of a password belongs to the first one.
                let again = [RowKind::Password, RowKind::Secret].contains(&r.kind) && r.title.is_empty();
                // The groups of pictures stand as close as their pictures.
                let far = rows::is_named(ctx, r) && all.get(n + 1).is_none_or(|r| r.kind != RowKind::Signs);
                m.widget.set_margin_top(if n == 0 { 0 } else if again { layout::half() } else { layout::units(1 + i32::from(far)) });
                widget.append(&m.widget);
            }
            return Part { key, widget: widget.upcast(), title: None, rows };
        }
        let (head, all) = split(all);
        let group = adw::PreferencesGroup::new();
        if all.iter().any(|r| tiles::is_one(r)) {
            let (widget, rows) = tiles::editor(ctx, all, self.halves);
            group.add(&widget);
            return Part { key, widget: group.clone().upcast(), title: Some(group), rows };
        }
        // Buttons have rows of their own where nothing else is, and are beside the title otherwise.
        let alone = all.iter().all(|r| r.kind == RowKind::Buttons);
        let end = layout::line(1);
        let mut made = Vec::new();
        let second = (self.halves && !alone).then(adw::PreferencesGroup::new);
        for (n, r) in all.iter().enumerate() {
            if alone {
                if !r.help.is_empty() {
                    end.append(&layout::hint(&r.help));
                }
                for n in 0..r.buttons.len() {
                    let m = rows::link(ctx, r, n);
                    group.add(&m.widget);
                    made.push(m);
                }
                continue;
            }
            let m = rows::make(ctx, r);
            // Nothing else is there, or it is about the boxes above it.
            if r.kind == RowKind::Note && (all.len() == 1 || all[n.saturating_sub(1)].kind == RowKind::Cells) {
                m.widget.set_property("xalign", 0.5_f32);
                m.widget.set_property("justify", gtk::Justification::Center);
                if all.len() > 1 {
                    // As wide as they are.
                    let boxes = ctx.column(all[n - 1].cells.len() + 1);
                    boxes.add_widget(&made[n - 1].widget);
                    boxes.add_widget(&m.widget);
                    m.widget.set_halign(gtk::Align::Center);
                    m.widget.set_property("selectable", true);
                } else {
                    m.widget.set_margin_top(layout::units(2));
                    m.widget.set_margin_bottom(layout::units(2));
                }
            }
            if r.kind == RowKind::Note && all.len() == 1 && head.is_some() {
                // In place of the list.
                group.add(&adw::PreferencesRow::builder().child(&m.widget).activatable(false).css_classes(["shellship-note"]).build());
                made.push(m);
                continue;
            }
            // More about the same.
            if r.kind == RowKind::Note && n > 0 && all[n - 1].kind == RowKind::Note {
                m.widget.set_property("xalign", 0.5_f32);
                m.widget.set_property("justify", gtk::Justification::Center);
                m.widget.set_margin_top(layout::units(1));
            }
            if n == 0 && r.kind == RowKind::Cells {
                m.widget.set_margin_top(layout::units(1));
            }
            if r.kind == RowKind::Buttons {
                end.append(&m.widget);
            } else {
                second.as_ref().filter(|_| n % 2 == 1).unwrap_or(&group).add(&m.widget);
            }
            made.push(m);
        }
        if let Some(h) = head {
            if !h.help.is_empty() {
                end.append(&layout::hint(&h.help));
            }
            if !h.among.is_empty() {
                rows::drop_on(&group, h);
            }
        }
        if end.first_child().is_some() {
            group.set_header_suffix(Some(&end));
        }
        let widget = match second {
            Some(second) => {
                let both = gtk::Box::builder().spacing(layout::units(2)).homogeneous(true).build();
                both.append(&group);
                both.append(&second);
                both.upcast()
            }
            None => group.clone().upcast(),
        };
        Part { key, widget, title: Some(group), rows: made }
    }

    /// Put the cursor in a row, with the first `part` bytes of its text selected.
    pub fn focus(&self, id: &str) -> Option<gtk::Widget> {
        let parts = self.parts.borrow();
        let row = self.shown.borrow().iter().find(|r| r.id == id).cloned()?;
        let field = parts.iter().find_map(|p| {
            let skip = usize::from(p.title.is_some() && p.key.first().is_some_and(|k| k.1 == RowKind::Heading));
            p.key.iter().skip(skip).position(|k| k.0 == id).and_then(|n| p.rows.get(n))
        });
        let field = field.and_then(|m| m.field.clone())?;
        field.grab_focus();
        if let (Some(e), true) = (field.dynamic_cast_ref::<gtk::Editable>(), row.part > 0) {
            e.select_region(0, row.value.get(..row.part).map_or(-1, |t| t.chars().count() as i32));
        }
        Some(field)
    }
}

impl Part {
    fn show(&self, all: &[&Row]) {
        let Some(group) = &self.title else {
            return self.rows.iter().zip(all).for_each(|(m, r)| (m.show)(r));
        };
        let (head, all) = split(all);
        if let Some(h) = head {
            group.set_title(&glib::markup_escape_text(&h.title));
            group.set_description(Some(h.detail.as_str()).filter(|d| !d.is_empty()));
        }
        if all.iter().all(|r| r.kind == RowKind::Buttons) {
            let each = all.iter().flat_map(|r| std::iter::repeat_n(r, r.buttons.len()));
            return self.rows.iter().zip(each).for_each(|(m, r)| (m.show)(r));
        }
        self.rows.iter().zip(all).for_each(|(m, r)| (m.show)(r));
    }
}

fn split<'a, 'b>(all: &'b [&'a Row]) -> (Option<&'a Row>, &'b [&'a Row]) {
    all.split_first().filter(|(h, _)| h.kind == RowKind::Heading).map_or((None, all), |(h, rest)| (Some(*h), rest))
}

/// A heading begins another one. A question has no groups.
fn groups(all: &[Row], question: bool) -> Vec<Vec<&Row>> {
    let mut out: Vec<Vec<&Row>> = Vec::new();
    for r in all {
        // What belongs to the whole page stands below the lists in it.
        let own = r.kind == RowKind::Buttons && r.among.is_empty() && out.last().is_some_and(|g| g.iter().any(|x| !x.among.is_empty()));
        // Those outside the list of a group would stand below it.
        let list = !loose(r) && r.among.is_empty() && out.last().is_some_and(|g| g.last().is_some_and(|x| loose(x)));
        let stays = question || (r.kind != RowKind::Heading && !own && !list);
        match out.last_mut().filter(|_| stays) {
            Some(g) => g.push(r),
            None => out.push(vec![r]),
        }
    }
    out
}

fn loose(r: &Row) -> bool {
    [RowKind::Cells, RowKind::Signs, RowKind::Chips, RowKind::Note, RowKind::Code, RowKind::Tick].contains(&r.kind)
}
