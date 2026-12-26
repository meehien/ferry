//! The themes as small pictures of the window in their colours.

use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;

use adw::prelude::*;
use gtk::cairo;
use shellship_ui::draw::{Colour, Look, Row};

use crate::layout;
use crate::rows::{Ctx, Made};

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

fn set(cr: &cairo::Context, c: Colour) {
    cr.set_source_rgb(f64::from(c.r) / 255.0, f64::from(c.g) / 255.0, f64::from(c.b) / 255.0);
}

/// One box in one colour.
fn block(cr: &cairo::Context, c: Colour, (x, y, w, h): (f64, f64, f64, f64), r: f64) -> Result<(), cairo::Error> {
    set(cr, c);
    if r > 0.0 { rounded(cr, x, y, w, h, r) } else { cr.rectangle(x, y, w, h) }
    cr.fill()
}

fn mini(cr: &cairo::Context, w: f64, h: f64, c: &Look) -> Result<(), cairo::Error> {
    const BAR: f64 = 15.0;
    const LINE: f64 = 7.0;
    let half = w / 2.0;
    rounded(cr, 0.5, 0.5, w - 1.0, h - 1.0, 7.0);
    cr.save()?;
    cr.clip_preserve();
    set(cr, c.window);
    cr.fill()?;
    block(cr, c.toolbar, (0.0, 0.0, w, BAR), 0.0)?;
    for i in 0..3 {
        block(cr, c.secondary, (8.0 + f64::from(i) * 11.0, 5.0, 7.0, 5.0), 1.5)?;
    }
    block(cr, c.accent, (w - 22.0, 5.0, 14.0, 5.0), 1.5)?;
    // A line is selected in both panes, and the first one is in use.
    for (x, chosen, selection) in [(0.0, 2, c.accent), (half, 1, c.inactive_selection)] {
        block(cr, c.bars, (x, BAR, half, LINE), 0.0)?;
        for i in 0..((h - BAR) / LINE) as i32 {
            let y = BAR + LINE * f64::from(i + 1);
            let selected = i == chosen;
            block(cr, if selected { selection } else if i % 2 == 1 { c.alternate } else { c.list }, (x, y, half, LINE), 0.0)?;
            block(cr, if i < 3 { c.folder } else { c.secondary }, (x + 5.0, y + 1.5, 5.0, 4.0), 1.0)?;
            if selected && x == 0.0 { cr.set_source_rgb(1.0, 1.0, 1.0) } else { set(cr, c.text) }
            rounded(cr, x + 13.0, y + 2.5, 18.0 + f64::from((i * 7) % 13), 2.0, 1.0);
            cr.fill()?;
        }
    }
    block(cr, c.lines, (half - 0.5, BAR, 1.0, h - BAR), 0.0)?;
    block(cr, c.lines, (0.0, BAR - 0.5, w, 1.0), 0.0)?;
    cr.restore()?;
    rounded(cr, 0.5, 0.5, w - 1.0, h - 1.0, 7.0);
    cr.set_source_rgba(0.5, 0.5, 0.5, 0.45);
    cr.set_line_width(1.0);
    cr.stroke()
}

/// A choice as cards; one with more than one look has a part of each.
pub fn cards(ctx: &Rc<Ctx>, r: &Row) -> Made {
    let space = layout::units(1);
    let all = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(space as u32).row_spacing(space as u32).homogeneous(true).min_children_per_line(2).max_children_per_line(r.choices.len() as u32).build();
    let looks = Rc::new(RefCell::new(Vec::<Vec<Look>>::new()));
    let mut cards: Vec<(gtk::ToggleButton, gtk::DrawingArea)> = Vec::new();
    for (n, name) in r.choices.iter().enumerate() {
        let area = gtk::DrawingArea::builder().content_width(layout::chars(13)).content_height(layout::lines(4)).build();
        let looks = looks.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let looks = looks.borrow();
            let Some(parts) = looks.get(n) else { return };
            let part = f64::from(w) / parts.len() as f64;
            for (i, look) in parts.iter().enumerate() {
                // A surface that cannot be painted on says so itself.
                let _ = cr.save().and_then(|()| {
                    cr.rectangle(part * i as f64, 0.0, part, h.into());
                    cr.clip();
                    mini(cr, w.into(), h.into(), look)?;
                    cr.restore()
                });
            }
        });
        let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(space).margin_top(space).margin_bottom(layout::half()).margin_start(space).margin_end(space).build();
        card.append(&area);
        card.append(&gtk::Label::new(Some(name)));
        let button = gtk::ToggleButton::builder().child(&card).css_classes(["flat", "shellship-theme-card"]).tooltip_text(name).build();
        button.set_group(cards.first().map(|(b, _)| b));
        let (c, id) = (ctx.clone(), r.id.clone());
        button.connect_toggled(move |b| {
            if b.is_active() {
                c.pick(&id, n as u32);
            }
        });
        all.append(&gtk::FlowBoxChild::builder().child(&button).focusable(false).halign(gtk::Align::Center).build());
        cards.push((button, area));
    }
    Made::new(&all, None, move |r| {
        for ((b, _), name) in cards.iter().zip(&r.choices) {
            b.set_active(*name == r.choice);
        }
        if *looks.borrow() != r.looks {
            looks.replace(r.looks.clone());
            cards.iter().for_each(|(_, area)| area.queue_draw());
        }
    })
}
