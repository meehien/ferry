// ShellShip: the operating system draws the letters, Core Text on macOS and DirectWrite on Windows, as in its own
// programs. Which letters stand where stays the work of the layout, which is the
// same everywhere. Glyphs that the system cannot draw here (colors, strokes, slanted by the program) are drawn as before.

use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use i_slint_common::sharedfontique::fontique;
use skrifa::MetadataProvider;

#[cfg(target_os = "macos")]
#[path = "native/macos.rs"]
mod system;
#[cfg(target_os = "windows")]
#[path = "native/windows.rs"]
mod system;

/// How many different glyphs the system has drawn, for the tests.
pub static DRAWN: AtomicU32 = AtomicU32::new(0);
/// How many it could not draw.
pub static REFUSED: AtomicU32 = AtomicU32::new(0);

/// The brightness of a text in this many steps: both systems draw dark texts with thicker strokes than light ones.
const BRIGHTNESS_STEPS: u32 = 8;

pub(super) fn brightness([r, g, b]: [u8; 3]) -> u8 {
    let light = 30 * r as u32 + 59 * g as u32 + 11 * b as u32;
    system::brightness(((light * (BRIGHTNESS_STEPS - 1) + 12750) / 25500) as u8)
}

/// One glyph to draw.
pub(super) struct Request<'a> {
    pub blob: &'a fontique::Blob<u8>,
    pub index: u32,
    pub coords: &'a [i16],
    pub coords_hash: u64,
    /// Pixels per em.
    pub size: f32,
    pub glyph: u16,
    /// Distance from the left edge of a pixel to the pen.
    pub offset: f32,
    pub brightness: u8,
}

/// How much of each pixel the glyph covers. `left` and `top` are the distances of the first pixel from the pen, `top`
/// upwards.
pub(super) struct Drawn {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub coverage: Vec<u8>,
}

impl Drawn {
    /// Without empty lines and columns at the edges: each pixel costs time whenever the text is drawn.
    fn trimmed(self) -> Self {
        let Self { left, top, width, height, coverage } = self;
        let mut x = width..0;
        let mut y = height..0;
        for (line, pixels) in coverage.chunks_exact(width.max(1)).enumerate() {
            if let Some(first) = pixels.iter().position(|p| *p != 0) {
                let last = pixels.iter().rposition(|p| *p != 0).unwrap_or(first);
                x = x.start.min(first)..x.end.max(last + 1);
                y = y.start.min(line)..line + 1;
            }
        }
        if x.start >= x.end {
            return Self { left: 0, top: 0, width: 0, height: 0, coverage: Vec::new() };
        }
        if x.len() == width && y.len() == height {
            return Self { left, top, width, height, coverage };
        }
        let mut kept = Vec::with_capacity(x.len() * y.len());
        for line in y.clone() {
            kept.extend_from_slice(&coverage[line * width..][x.clone()]);
        }
        Self {
            left: left + x.start as i32,
            top: top - y.start as i32,
            width: x.len(),
            height: y.len(),
            coverage: kept,
        }
    }
}

#[derive(PartialEq)]
struct FaceKey {
    blob: u64,
    index: u32,
    coords_hash: u64,
    size: u32,
}

/// The fonts of the system last used, the newest at the end. `None` for one that the system could not open.
const FACES: usize = 16;

i_slint_core::thread_local! {
    static OPEN: RefCell<Vec<(FaceKey, Option<system::Face>)>> = RefCell::default()
}

pub(super) fn draw(request: &Request) -> Option<Drawn> {
    let drawn = draw_with_open(request);
    let count = if drawn.is_some() { &DRAWN } else { &REFUSED };
    count.fetch_add(1, Ordering::Relaxed);
    drawn
}

fn draw_with_open(request: &Request) -> Option<Drawn> {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let key = FaceKey {
            blob: request.blob.id(),
            index: request.index,
            coords_hash: request.coords_hash,
            size: system::size_of_face(request.size).to_bits(),
        };
        match open.iter().position(|(k, _)| *k == key) {
            Some(at) => open[at..].rotate_left(1),
            None => {
                if open.len() == FACES {
                    open.remove(0);
                }
                open.push((key, system::Face::open(request)));
            }
        }
        let (_, face) = open.last()?;
        face.as_ref()?.draw(request).map(Drawn::trimmed)
    })
}

/// The data of a font for the system, which reads it where it is and may do so until the program ends. The few fonts
/// of a program stay open anyway, so they are never closed.
fn kept(blob: &fontique::Blob<u8>) -> &'static [u8] {
    i_slint_core::thread_local! {
        static KEPT: RefCell<Vec<(u64, &'static [u8])>> = RefCell::default()
    }
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, data)) = kept.iter().find(|(id, _)| *id == blob.id()) {
            return *data;
        }
        let data: &'static [u8] = alloc::boxed::Box::leak(alloc::boxed::Box::new(blob.clone())).data();
        kept.push((blob.id(), data));
        data
    })
}

/// The values of the font's axes, which the system wants as the font's author wrote them (a weight of 400). The layout
/// has them as the font's tables use them, from -1 to 1.
fn axis_values(font: &skrifa::FontRef, coords: &[i16]) -> Vec<(skrifa::Tag, f32)> {
    let axes = font.axes();
    let value_at = |i: usize, value: f32| {
        let tag = axes.get(i).map(|axis| axis.tag()).unwrap_or_default();
        axes.location([(tag, value)]).coords().get(i).map_or(0, |c| c.to_bits())
    };
    axes.iter()
        .enumerate()
        .map(|(i, axis)| {
            let wanted = coords.get(i).copied().unwrap_or(0);
            if wanted == 0 {
                return (axis.tag(), axis.default_value());
            }
            let (mut low, mut high) = (axis.min_value(), axis.max_value());
            for _ in 0..24 {
                let middle = (low + high) / 2.;
                if value_at(i, middle) < wanted { low = middle } else { high = middle }
            }
            (axis.tag(), high)
        })
        .collect()
}
