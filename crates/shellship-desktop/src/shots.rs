//! Pictures of everything the window shows, without a display:
//! `shellship-shots FOLDER [scale] [width] [height] [only the scenes with this in their name]`.

use std::io::BufWriter;
use std::path::Path;

use shellship_desktop::stage::{self, Stage};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let number = |n: usize, usual: f32| args.get(n).and_then(|s| s.parse().ok()).unwrap_or(usual);
    let out = std::path::absolute(args.get(1).map_or(".", String::as_str)).expect("a folder");
    let (scale, width, height) = (number(2, 1.0), number(3, 1280.0), number(4, 800.0));
    std::fs::create_dir_all(&out).expect("the folder");
    let s = stage::open(width, height, scale);
    stage::walk(&s, |s, name| {
        if args.get(5).is_none_or(|only| name.contains(only.as_str())) {
            picture(s, &out.join(format!("{name}.png")));
        }
    });
}

fn picture(s: &Stage, file: &Path) {
    let (width, height, pixels) = s.draw();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    let f = std::fs::File::create(file).expect("the picture");
    let mut e = png::Encoder::new(BufWriter::new(f), width, height);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().and_then(|mut w| w.write_image_data(&bytes)).expect("the picture");
    println!("{}", file.display());
}
