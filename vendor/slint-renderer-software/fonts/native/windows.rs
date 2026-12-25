// ShellShip: see native.rs

use alloc::string::String;
use alloc::vec;
use core::mem::ManuallyDrop;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::System::ProcessStatus::K32GetMappedFileNameW;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{BOOL, HSTRING, Interface};

use super::{Drawn, Request};

pub fn brightness(step: u8) -> u8 {
    step
}

/// DirectWrite and the user's settings for texts (the ClearType text tuner).
struct System {
    factory: IDWriteFactory5,
    memory: IDWriteInMemoryFontFileLoader,
    parameters: IDWriteRenderingParams,
    /// What each coverage becomes in a text of each brightness.
    corrected: [[u8; 256]; super::BRIGHTNESS_STEPS as usize],
}

impl System {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: calls of DirectWrite with values that live until they return.
        unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let memory = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&memory)?;
            let parameters = factory.CreateRenderingParams()?;
            let contrast = parameters.cast::<IDWriteRenderingParams1>()?.GetGrayscaleEnhancedContrast();
            let corrected = corrections(parameters.GetGamma(), contrast);
            Ok(Self { factory, memory, parameters, corrected })
        }
    }

    fn with<R>(f: impl FnOnce(&Self) -> Option<R>) -> Option<R> {
        i_slint_core::thread_local! {
            static SYSTEM: Option<System> = System::new().ok()
        }
        SYSTEM.with(|system| f(system.as_ref()?))
    }
}

/// DirectWrite gives the coverage of the pixels. Windows makes it stronger for dark texts and adjusts it to the screen's
/// gamma, with these formulas (dwrite_helpers in Microsoft's Windows Terminal, MIT license).
fn corrections(gamma: f32, contrast: f32) -> [[u8; 256]; super::BRIGHTNESS_STEPS as usize] {
    const RATIOS: [[f32; 4]; 13] = [
        [0.0000, 0.0000, 0.0000, 0.0000],
        [0.0166, -0.0807, 0.2227, -0.0751],
        [0.0350, -0.1760, 0.4325, -0.1370],
        [0.0543, -0.2821, 0.6302, -0.1876],
        [0.0739, -0.3963, 0.8167, -0.2287],
        [0.0933, -0.5161, 0.9926, -0.2616],
        [0.1121, -0.6395, 1.1588, -0.2877],
        [0.1300, -0.7649, 1.3159, -0.3080],
        [0.1469, -0.8911, 1.4644, -0.3234],
        [0.1627, -1.0170, 1.6051, -0.3347],
        [0.1773, -1.1420, 1.7385, -0.3426],
        [0.1908, -1.2652, 1.8650, -0.3476],
        [0.2031, -1.3864, 1.9851, -0.3501],
    ];
    let row = RATIOS[((gamma * 10. + 0.5) as usize).clamp(10, 22) - 10];
    let (norm13, norm24) = (65536. / (255. * 255.), 256. / 255.);
    let g = [row[0] * norm13, row[1] * norm24, row[2] * norm13, row[3] * norm24];
    core::array::from_fn(|step| {
        let light = step as f32 / (super::BRIGHTNESS_STEPS - 1) as f32;
        let k = contrast * (4. * (0.75 - light)).clamp(0., 1.);
        core::array::from_fn(|coverage| {
            let a = coverage as f32 / 255.;
            let a = a * (k + 1.) / (a * k + 1.);
            let a = a + a * (1. - a) * ((g[0] * light + g[1]) * a + (g[2] * light + g[3]));
            (a.clamp(0., 1.) * 255.).round() as u8
        })
    })
}

/// The path of a font that came with Windows, whose data is a view of its file. DirectWrite has these fonts ready in a
/// cache for all programs; for others it needs up to half a megabyte in this one.
fn file_of_windows(data: &[u8]) -> Option<HSTRING> {
    let mut name = [0; 1024];
    // SAFETY: the address is only compared with the views of files that this program has.
    let length = unsafe { K32GetMappedFileNameW(GetCurrentProcess(), data.as_ptr().cast(), &mut name) };
    let name = String::from_utf16(name.get(..length as usize)?).ok()?;
    // As \Device\HarddiskVolume3\Windows\Fonts\segoeui.ttf
    let fonts = std::format!("{}\\Fonts\\", std::env::var("SystemRoot").ok()?);
    let (_, below_drive) = fonts.split_once(':')?;
    let (folder, file) = name.split_at(name.rfind('\\')? + 1);
    let start = folder.len().checked_sub(below_drive.len())?;
    let same = folder.get(start..)?.eq_ignore_ascii_case(below_drive);
    same.then(|| HSTRING::from(std::format!("{fonts}{file}")))
}

pub struct Face(IDWriteFontFace3);

/// A font is the same object for all sizes.
pub fn size_of_face(_: f32) -> f32 {
    0.
}

impl Face {
    pub fn open(request: &Request) -> Option<Self> {
        let data = super::kept(request.blob);
        let axes = skrifa::FontRef::from_index(data, request.index).ok()?;
        let axes: vec::Vec<_> = super::axis_values(&axes, request.coords)
            .into_iter()
            .map(|(tag, value)| DWRITE_FONT_AXIS_VALUE {
                axisTag: DWRITE_FONT_AXIS_TAG(u32::from_le_bytes(tag.to_be_bytes())),
                value,
            })
            .collect();
        System::with(|system| {
            // SAFETY: `kept` data is never freed or changed. The factory as its owner tells DirectWrite not to copy it.
            // All other values live until the calls return.
            unsafe {
                let file = match file_of_windows(data) {
                    Some(path) => system.factory.CreateFontFileReference(&path, None),
                    None => system.memory.CreateInMemoryFontFileReference(
                        &system.factory,
                        data.as_ptr().cast(),
                        data.len().try_into().ok()?,
                        &system.factory,
                    ),
                };
                let file = file.ok()?;
                let face: IDWriteFontFace3 = if axes.is_empty() {
                    let (mut supported, mut file_type) = (BOOL(0), DWRITE_FONT_FILE_TYPE::default());
                    let (mut face_type, mut faces) = (DWRITE_FONT_FACE_TYPE::default(), 0);
                    file.Analyze(&mut supported, &mut file_type, Some(&mut face_type), &mut faces).ok()?;
                    if !supported.as_bool() || request.index >= faces {
                        return None;
                    }
                    let none = DWRITE_FONT_SIMULATIONS_NONE;
                    system.factory.CreateFontFace(face_type, &[Some(file)], request.index, none).ok()?.cast().ok()?
                } else {
                    let factory: IDWriteFactory6 = system.factory.cast().ok()?;
                    let font = factory.CreateFontResource(&file, request.index).ok()?;
                    font.CreateFontFace(DWRITE_FONT_SIMULATIONS_NONE, &axes).ok()?.cast().ok()?
                };
                Some(Self(face))
            }
        })
    }

    pub fn draw(&self, request: &Request) -> Option<Drawn> {
        System::with(|system| {
            let (mut mode, mut grid_fit) = Default::default();
            // SAFETY: all values live until the call returns.
            let recommended = unsafe {
                self.0.GetRecommendedRenderingMode(
                    request.size,
                    96.,
                    96.,
                    None,
                    false,
                    DWRITE_OUTLINE_THRESHOLD_ANTIALIASED,
                    DWRITE_MEASURING_MODE_NATURAL,
                    &system.parameters,
                    &mut mode,
                    &mut grid_fit,
                )
            };
            // Very large letters are drawn from their outline.
            if recommended.is_err() || mode == DWRITE_RENDERING_MODE1_OUTLINE {
                return None;
            }
            let advance = 0f32;
            let run = DWRITE_GLYPH_RUN {
                fontFace: ManuallyDrop::new(Some(self.0.cast().ok()?)),
                fontEmSize: request.size,
                glyphCount: 1,
                glyphIndices: &request.glyph,
                glyphAdvances: &advance,
                ..Default::default()
            };
            // SAFETY: the run has one glyph and lives until the call returns.
            let analysis = unsafe {
                system.factory.CreateGlyphRunAnalysis(
                    &run,
                    None,
                    mode,
                    DWRITE_MEASURING_MODE_NATURAL,
                    grid_fit,
                    DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                    request.offset,
                    0.,
                )
            };
            drop(ManuallyDrop::into_inner(run.fontFace));
            let analysis = analysis.ok()?;
            // One byte for each pixel; with this way of antialiasing it is the coverage.
            let kind = DWRITE_TEXTURE_ALIASED_1x1;
            // SAFETY: a call without values of ours.
            let bounds: RECT = unsafe { analysis.GetAlphaTextureBounds(kind) }.ok()?;
            let width = usize::try_from(bounds.right - bounds.left).ok()?;
            let height = usize::try_from(bounds.bottom - bounds.top).ok()?;
            let mut coverage = vec![0; width * height];
            if !coverage.is_empty() {
                // SAFETY: the size of the picture is the one of the bounds.
                unsafe { analysis.CreateAlphaTexture(kind, &bounds, &mut coverage) }.ok()?;
                let corrected = &system.corrected[request.brightness as usize];
                coverage.iter_mut().for_each(|pixel| *pixel = corrected[*pixel as usize]);
            }
            Some(Drawn { left: bounds.left, top: -bounds.top, width, height, coverage })
        })
    }
}
