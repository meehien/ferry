// ShellShip: see native.rs

use alloc::string::{String, ToString};
use alloc::vec;
use core::ffi::c_void;
use core::ptr::{NonNull, null, null_mut};

use objc2_core_foundation::{
    CFArray, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint,
    CFPreferencesGetAppIntegerValue, kCFAllocatorNull, kCFPreferencesCurrentApplication,
};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo};
use objc2_core_text::{
    CTFont, CTFontDescriptor, CTFontManagerCreateFontDescriptorsFromData, CTFontOrientation,
    kCTFontNameAttribute, kCTFontVariationAttribute,
};
use skrifa::MetadataProvider;
use skrifa::string::StringId;

use super::{Drawn, Request};

/// Core Graphics knows two kinds of texts, see `Face::draw`.
pub fn brightness(step: u8) -> u8 {
    (step as u32 * 2 >= super::BRIGHTNESS_STEPS) as u8
}

/// The setting AppleFontSmoothing: 0 is without thicker strokes. AppKit follows it for its own texts only. As there, a
/// change needs a new start of the program.
fn smoothing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let mut found = 0;
        // SAFETY: the name is a string, and `found` lives until the call returns.
        let value = unsafe {
            let name = CFString::from_static_str("AppleFontSmoothing");
            CFPreferencesGetAppIntegerValue(&name, kCFPreferencesCurrentApplication, &mut found)
        };
        found == 0 || value != 0
    })
}

pub struct Face(CFRetained<CTFont>);

pub fn size_of_face(size: f32) -> f32 {
    size
}

impl Face {
    pub fn open(request: &Request) -> Option<Self> {
        let data = super::kept(request.blob);
        let font = skrifa::FontRef::from_index(data, request.index).ok()?;
        // SAFETY: `kept` data is never freed or changed, and nothing is to be freed with the CFData.
        let found = unsafe {
            let data = CFData::with_bytes_no_copy(
                None,
                data.as_ptr(),
                data.len().try_into().ok()?,
                kCFAllocatorNull,
            )?;
            CTFontManagerCreateFontDescriptorsFromData(&data)
        };
        // SAFETY: the array has font descriptors, as its documentation says.
        let found: &CFArray<CTFontDescriptor> = unsafe { found.cast_unchecked() };
        // A file can have several fonts, in any order.
        let name = font.localized_strings(StringId::POSTSCRIPT_NAME).english_or_first();
        let name = name.map(|name| name.chars().collect::<String>());
        let named = found.iter().find(|descriptor| {
            // SAFETY: the attribute is a constant of the system.
            let found = unsafe { descriptor.attribute(kCTFontNameAttribute) };
            let found = found.as_ref().and_then(|v| v.downcast_ref::<CFString>());
            found.map(|v| v.to_string()) == name
        });
        let descriptor = named.or_else(|| found.iter().next().filter(|_| found.len() == 1))?;

        let axes = super::axis_values(&font, request.coords);
        let descriptor = if axes.is_empty() {
            descriptor
        } else {
            let tags: vec::Vec<_> =
                axes.iter().map(|(tag, _)| CFNumber::new_i64(u32::from_be_bytes(tag.to_be_bytes()) as i64)).collect();
            let values: vec::Vec<_> = axes.iter().map(|(_, v)| CFNumber::new_f64(*v as f64)).collect();
            let tags: vec::Vec<&CFNumber> = tags.iter().map(|t| &**t).collect();
            let values: vec::Vec<&CFNumber> = values.iter().map(|v| &**v).collect();
            let variation = CFDictionary::from_slices(&tags, &values);
            let variation: &CFType = variation.as_opaque();
            // SAFETY: the values have the types that the documentation of the attribute asks for.
            unsafe {
                let attributes = CFDictionary::from_slices(&[kCTFontVariationAttribute], &[variation]);
                descriptor.copy_with_attributes(attributes.as_opaque())
            }
        };
        // SAFETY: no matrix is given, which is allowed.
        Some(Self(unsafe { CTFont::with_font_descriptor(&descriptor, request.size as f64, null()) }))
    }

    pub fn draw(&self, request: &Request) -> Option<Drawn> {
        let glyph = NonNull::from(&request.glyph);
        // SAFETY: one glyph is given and one is asked for.
        let bounds = unsafe {
            self.0.bounding_rects_for_glyphs(CTFontOrientation::Default, glyph, null_mut(), 1)
        };
        if bounds.size.width <= 0. || bounds.size.height <= 0. {
            return Some(Drawn { left: 0, top: 0, width: 0, height: 0, coverage: vec![] });
        }
        // Thicker strokes reach over the bounds of the outline.
        const ROOM: f64 = 1.;
        let start = bounds.origin.x + request.offset as f64;
        let left = (start - ROOM).floor();
        let bottom = (bounds.origin.y - ROOM).floor();
        let width = ((start + bounds.size.width + ROOM).ceil() - left) as usize;
        let height = ((bounds.origin.y + bounds.size.height + ROOM).ceil() - bottom) as usize;
        if width > 4096 || height > 4096 {
            return None;
        }

        // Text in black on white and in white on black: how thick the strokes get depends on the color of the text.
        let light = request.brightness != 0;
        let (paper, ink) = if light { (0, 1.) } else { (255, 0.) };
        let mut coverage = vec![paper; width * height];
        {
            let gray = CGColorSpace::new_device_gray()?;
            // SAFETY: the context has lines of `width` bytes in `coverage`, which outlives it.
            let context = unsafe {
                CGBitmapContextCreate(
                    coverage.as_mut_ptr().cast::<c_void>(),
                    width,
                    height,
                    8,
                    width,
                    Some(&gray),
                    CGImageAlphaInfo::None.0,
                )
            }?;
            let context = Some(&*context);
            // With this the strokes get as thick as in the programs of Apple.
            CGContext::set_allows_font_smoothing(context, true);
            CGContext::set_should_smooth_fonts(context, smoothing());
            CGContext::set_allows_font_subpixel_positioning(context, true);
            CGContext::set_should_subpixel_position_fonts(context, true);
            // The layout has chosen the position within the pixel.
            CGContext::set_allows_font_subpixel_quantization(context, false);
            CGContext::set_should_subpixel_quantize_fonts(context, false);
            CGContext::set_gray_fill_color(context, ink, 1.);
            let pen = CGPoint { x: request.offset as f64 - left, y: -bottom };
            // SAFETY: one glyph with its position.
            unsafe { self.0.draw_glyphs(glyph, NonNull::from(&pen), 1, context?) };
        }
        if !light {
            coverage.iter_mut().for_each(|pixel| *pixel = 255 - *pixel);
        }
        Some(Drawn { left: left as i32, top: bottom as i32 + height as i32, width, height, coverage })
    }
}
