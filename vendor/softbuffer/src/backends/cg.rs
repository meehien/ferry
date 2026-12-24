//! Softbuffer implementation using CoreGraphics.
//!
//! Changed for ShellShip: the pixels are those of an `IOSurface`, which the window server shows without a copy, and the
//! surfaces are used again. `Buffer::age` says what is in them, so that only what has changed is drawn.
use crate::backend_interface::*;
use crate::error::InitError;
use crate::{Rect, SoftBufferError};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass, MainThreadMarker, Message};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint};
use objc2_io_surface::{
    kIOSurfaceBytesPerElement, kIOSurfaceBytesPerRow, kIOSurfaceHeight, kIOSurfacePixelFormat,
    kIOSurfaceWidth, IOSurfaceLockOptions, IOSurfaceRef,
};
use objc2_foundation::{
    ns_string, NSDictionary, NSKeyValueChangeKey, NSKeyValueChangeNewKey,
    NSKeyValueObservingOptions, NSNumber, NSObject, NSObjectNSKeyValueObserverRegistration,
    NSString, NSValue,
};
use objc2_quartz_core::{kCAGravityTopLeft, CALayer, CATransaction};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};

use std::ffi::c_void;
use std::marker::PhantomData;
use std::num::NonZeroU32;
use std::ops::Deref;
use std::ptr;

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "SoftbufferObserver"]
    #[ivars = SendCALayer]
    #[derive(Debug)]
    struct Observer;

    /// NSKeyValueObserving
    impl Observer {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            self.update(key_path, change);
        }
    }
);

impl Observer {
    fn new(layer: &CALayer) -> Retained<Self> {
        let this = Self::alloc().set_ivars(SendCALayer(layer.retain()));
        unsafe { msg_send![super(this), init] }
    }

    fn update(
        &self,
        key_path: Option<&NSString>,
        change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
    ) {
        let layer = self.ivars();

        let change =
            change.expect("requested a change dictionary in `addObserver`, but none was provided");
        let new = change
            .objectForKey(unsafe { NSKeyValueChangeNewKey })
            .expect("requested change dictionary did not contain `NSKeyValueChangeNewKey`");

        // NOTE: Setting these values usually causes a quarter second animation to occur, which is
        // undesirable.
        //
        // However, since we're setting them inside an observer, there already is a transaction
        // ongoing, and as such we don't need to wrap this in a `CATransaction` ourselves.

        if key_path == Some(ns_string!("contentsScale")) {
            let new = new.downcast::<NSNumber>().unwrap();
            let scale_factor = new.as_cgfloat();

            // Set the scale factor of the layer to match the root layer when it changes (e.g. if
            // moved to a different monitor, or monitor settings changed).
            layer.setContentsScale(scale_factor);
        } else if key_path == Some(ns_string!("bounds")) {
            let new = new.downcast::<NSValue>().unwrap();
            let bounds = new.get_rect().expect("new bounds value was not CGRect");

            // Set `bounds` and `position` so that the new layer is inside the superlayer.
            //
            // This differs from just setting the `bounds`, as it also takes into account any
            // translation that the superlayer may have that we'd want to preserve.
            layer.setFrame(bounds);
        } else {
            panic!("unknown observed keypath {key_path:?}");
        }
    }
}

#[derive(Debug)]
pub struct CGImpl<D, W> {
    /// Our layer.
    layer: SendCALayer,
    /// The layer that our layer was created from.
    ///
    /// Can also be retrieved from `layer.superlayer()`.
    root_layer: SendCALayer,
    observer: Retained<Observer>,
    /// The pictures of the present size: the one that is shown, and those that were shown before it.
    pictures: Vec<Picture>,
    /// The one of the size before, until there is one of the present size.
    last: Vec<Picture>,
    /// The window for widths whose lines a surface cannot have without a gap. What changes in it is copied into the pictures.
    own: Vec<u32>,
    /// What changed for the picture that is shown, if it was copied from there.
    changed: Vec<Rect>,
    /// How many were shown.
    shown: u64,
    /// The width of the underlying buffer.
    width: usize,
    /// The height of the underlying buffer.
    height: usize,
    window_handle: W,
    _display: PhantomData<D>,
}

impl<D, W> Drop for CGImpl<D, W> {
    fn drop(&mut self) {
        // SAFETY: Registered in `new`, must be removed before the observer is deallocated.
        unsafe {
            self.root_layer
                .removeObserver_forKeyPath(&self.observer, ns_string!("contentsScale"));
            self.root_layer
                .removeObserver_forKeyPath(&self.observer, ns_string!("bounds"));
        }
    }
}

impl<D: HasDisplayHandle, W: HasWindowHandle> SurfaceInterface<D, W> for CGImpl<D, W> {
    type Context = D;
    type Buffer<'a>
        = BufferImpl<'a, D, W>
    where
        Self: 'a;

    fn new(window_src: W, _display: &D) -> Result<Self, InitError<W>> {
        // `NSView`/`UIView` can only be accessed from the main thread.
        let _mtm = MainThreadMarker::new().ok_or(SoftBufferError::PlatformError(
            Some("can only access Core Graphics handles from the main thread".to_string()),
            None,
        ))?;

        let root_layer = match window_src.window_handle()?.as_raw() {
            RawWindowHandle::AppKit(handle) => {
                // SAFETY: The pointer came from `WindowHandle`, which ensures that the
                // `AppKitWindowHandle` contains a valid pointer to an `NSView`.
                //
                // We use `NSObject` here to avoid importing `objc2-app-kit`.
                let view: &NSObject = unsafe { handle.ns_view.cast().as_ref() };

                // Force the view to become layer backed
                let _: () = unsafe { msg_send![view, setWantsLayer: Bool::YES] };

                // SAFETY: `-[NSView layer]` returns an optional `CALayer`
                let layer: Option<Retained<CALayer>> = unsafe { msg_send![view, layer] };
                layer.expect("failed making the view layer-backed")
            }
            RawWindowHandle::UiKit(handle) => {
                // SAFETY: The pointer came from `WindowHandle`, which ensures that the
                // `UiKitWindowHandle` contains a valid pointer to an `UIView`.
                //
                // We use `NSObject` here to avoid importing `objc2-ui-kit`.
                let view: &NSObject = unsafe { handle.ui_view.cast().as_ref() };

                // SAFETY: `-[UIView layer]` returns `CALayer`
                let layer: Retained<CALayer> = unsafe { msg_send![view, layer] };
                layer
            }
            _ => return Err(InitError::Unsupported(window_src)),
        };

        // Add a sublayer, to avoid interfering with the root layer, since setting the contents of
        // e.g. a view-controlled layer is brittle.
        let layer = CALayer::new();
        root_layer.addSublayer(&layer);

        // Set the anchor point and geometry. Softbuffer's uses a coordinate system with the origin
        // in the top-left corner.
        //
        // NOTE: This doesn't really matter unless we start modifying the `position` of our layer
        // ourselves, but it's nice to have in place.
        layer.setAnchorPoint(CGPoint::new(0.0, 0.0));
        layer.setGeometryFlipped(true);

        // Do not use auto-resizing mask.
        //
        // This is done to work around a bug in macOS 14 and above, where views using auto layout
        // may end up setting fractional values as the bounds, and that in turn doesn't propagate
        // properly through the auto-resizing mask and with contents gravity.
        //
        // Instead, we keep the bounds of the layer in sync with the root layer using an observer,
        // see below.
        //
        // layer.setAutoresizingMask(kCALayerHeightSizable | kCALayerWidthSizable);

        let observer = Observer::new(&layer);
        // Observe changes to the root layer's bounds and scale factor, and apply them to our layer.
        //
        // The previous implementation updated the scale factor inside `resize`, but this works
        // poorly with transactions, and is generally inefficient. Instead, we update the scale
        // factor only when needed because the super layer's scale factor changed.
        //
        // Note that inherent in this is an explicit design decision: We control the `bounds` and
        // `contentsScale` of the layer directly, and instead let the `resize` call that the user
        // controls only be the size of the underlying buffer.
        //
        // SAFETY: Observer deregistered in `Drop` before the observer object is deallocated.
        unsafe {
            root_layer.addObserver_forKeyPath_options_context(
                &observer,
                ns_string!("contentsScale"),
                NSKeyValueObservingOptions::New | NSKeyValueObservingOptions::Initial,
                ptr::null_mut(),
            );
            root_layer.addObserver_forKeyPath_options_context(
                &observer,
                ns_string!("bounds"),
                NSKeyValueObservingOptions::New | NSKeyValueObservingOptions::Initial,
                ptr::null_mut(),
            );
        }

        // Set the content so that it is placed in the top-left corner if it does not have the same
        // size as the surface itself.
        //
        // TODO(madsmtm): Consider changing this to `kCAGravityResize` to stretch the content if
        // resized to something that doesn't fit, see #177.
        layer.setContentsGravity(unsafe { kCAGravityTopLeft });

        // No pixel is transparent, so nothing has to be drawn below it.
        layer.setOpaque(true);

        // Grab initial width and height from the layer (whose properties have just been initialized
        // by the observer using `NSKeyValueObservingOptionInitial`).
        let size = layer.bounds().size;
        let scale_factor = layer.contentsScale();
        let width = (size.width * scale_factor) as usize;
        let height = (size.height * scale_factor) as usize;

        Ok(Self {
            layer: SendCALayer(layer),
            root_layer: SendCALayer(root_layer),
            observer,
            pictures: Vec::new(),
            last: Vec::new(),
            own: Vec::new(),
            changed: Vec::new(),
            shown: 0,
            width,
            height,
            _display: PhantomData,
            window_handle: window_src,
        })
    }

    #[inline]
    fn window(&self) -> &W {
        &self.window_handle
    }

    fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<(), SoftBufferError> {
        let (width, height) = (width.get() as usize, height.get() as usize);
        if (self.width, self.height) != (width, height) {
            let shown = self.shown;
            self.last.extend(self.pictures.drain(..).filter(|p| p.shown == shown));
            self.own = Vec::new();
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    fn buffer_mut(&mut self) -> Result<BufferImpl<'_, D, W>, SoftBufferError> {
        if line_length(self.width) != self.width * 4 {
            let age = u8::from(!self.own.is_empty());
            self.own.resize(self.width * self.height, 0);
            return Ok(BufferImpl { picture: None, age, imp: self });
        }
        let picture = self.next()?;
        picture.lock()?;
        let age = match picture.shown {
            0 => 0,
            n => (self.shown + 1 - n).try_into().unwrap_or(0),
        };
        Ok(BufferImpl { picture: Some(picture), age, imp: self })
    }
}

/// How long a line of a surface has to be, in bytes. The window server shows nothing of one with other lines.
fn line_length(width: usize) -> usize {
    // SAFETY: a constant of the framework.
    IOSurfaceRef::align_property(unsafe { kIOSurfaceBytesPerRow }, width * 4)
}

impl<D, W> CGImpl<D, W> {
    /// The picture to draw into. Two take turns, never more: the one behind has not been on the screen since the last
    /// refresh, because the window is drawn once for each. (A surface counts as in use as long as a layer has it, so that
    /// says nothing.)
    fn next(&mut self) -> Result<Picture, SoftBufferError> {
        if self.pictures.len() < 2 {
            return Picture::new(self.width, self.height, &self.layer);
        }
        let behind = usize::from(self.pictures[0].shown > self.pictures[1].shown);
        Ok(self.pictures.swap_remove(behind))
    }

    fn show(&mut self, mut picture: Picture) {
        self.shown += 1;
        picture.shown = self.shown;
        without_animation(|| {
            let (layer, window) = (&picture.layer, &self.layer);
            layer.setContentsScale(window.contentsScale());
            layer.setFrame(window.bounds());
            // The layer has this surface already, and does not know that the pixels are new. A change of something else,
            // by less than anybody can see, has them shown.
            let mut part = layer.contentsRect();
            part.size.height = if part.size.height == 1.0 { 1.0 - 1e-7 } else { 1.0 };
            layer.setContentsRect(part);
            layer.setZPosition(1.0);
            self.pictures.iter().for_each(|p| p.layer.setZPosition(0.0));
        });
        self.last.clear();
        self.pictures.push(picture);
    }

    /// Bring the changes of our own memory into the next picture, and show it.
    fn copy(&mut self, changed: Vec<Rect>) -> Result<(), SoftBufferError> {
        let picture = self.next()?;
        // It also has not got what changed for the one that is shown.
        let all = [Rect { x: 0, y: 0, width: self.width_now(), height: self.height_now() }];
        let there = picture.shown != 0 && picture.shown + 1 == self.shown;
        let parts: Vec<&Rect> = if there { changed.iter().chain(&self.changed).collect() } else { all.iter().collect() };
        picture.lock()?;
        let (line, to) = (line_length(self.width), picture.surface.base_address().cast::<u8>().as_ptr());
        for r in parts {
            let (x, width) = (r.x as usize, (r.width.get() as usize).min(self.width.saturating_sub(r.x as usize)));
            for y in r.y as usize..(r.y as usize + r.height.get() as usize).min(self.height) {
                let from = &self.own[y * self.width + x..][..width];
                // SAFETY: the surface is locked and has `height` lines of `line` bytes, of which this is a part.
                unsafe { ptr::copy_nonoverlapping(from.as_ptr().cast(), to.add(y * line + x * 4), width * 4) };
            }
        }
        picture.unlock();
        self.show(picture);
        self.changed = changed;
        Ok(())
    }

    fn width_now(&self) -> NonZeroU32 {
        NonZeroU32::new(self.width as u32).unwrap()
    }

    fn height_now(&self) -> NonZeroU32 {
        NonZeroU32::new(self.height as u32).unwrap()
    }
}

/// A surface with the pixels of the window.
/// It always has the same layer: a layer that gets another surface makes the window server work much more.
#[derive(Debug)]
struct Picture {
    surface: CFRetained<IOSurfaceRef>,
    layer: SendCALayer,
    pixels: usize,
    /// It was the picture of this number, 0: of none.
    shown: u64,
}

// SAFETY: IOSurface can be used from any thread, and the pixels are only reached through the picture.
unsafe impl Send for Picture {}
// SAFETY: Same as above.
unsafe impl Sync for Picture {}

impl Drop for Picture {
    fn drop(&mut self) {
        without_animation(|| self.layer.removeFromSuperlayer());
    }
}

/// A change of a layer is animated for a quarter of a second otherwise.
fn without_animation(change: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    change();
    CATransaction::commit();
}

impl Picture {
    fn new(width: usize, height: usize, window: &CALayer) -> Result<Self, SoftBufferError> {
        let failed = || SoftBufferError::PlatformError(Some("no memory for the picture of the window".to_string()), None);
        let number = |n: usize| CFNumber::new_i64(n as i64);
        let values = [
            number(width),
            number(height),
            number(4),
            number(line_length(width)),
            number(u32::from_be_bytes(*b"BGRA") as usize),
        ];
        // SAFETY: constants of the framework.
        let keys: [&CFString; 5] = unsafe {
            [
                kIOSurfaceWidth,
                kIOSurfaceHeight,
                kIOSurfaceBytesPerElement,
                kIOSurfaceBytesPerRow,
                kIOSurfacePixelFormat,
            ]
        };
        let values: [&CFType; 5] = [&values[0], &values[1], &values[2], &values[3], &values[4]];
        let properties = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        // SAFETY: the keys and values are those that it knows.
        let surface = unsafe { IOSurfaceRef::new(properties.as_opaque()) }.ok_or_else(failed)?;
        if surface.bytes_per_row() != line_length(width) || surface.alloc_size() < line_length(width) * height {
            return Err(failed());
        }
        let layer = CALayer::new();
        without_animation(|| {
            layer.setAnchorPoint(CGPoint::new(0.0, 0.0));
            // No pixel is transparent, so nothing has to be drawn below it.
            layer.setOpaque(true);
            // SAFETY: a constant, and an `IOSurface` is valid for `contents`.
            unsafe {
                layer.setContentsGravity(kCAGravityTopLeft);
                layer.setContents(Some(surface.as_ref()));
            }
            layer.setZPosition(-1.0);
            window.addSublayer(&layer);
        });
        Ok(Self {
            surface,
            layer: SendCALayer(layer),
            pixels: width * height,
            shown: 0,
        })
    }

    fn lock(&self) -> Result<(), SoftBufferError> {
        // SAFETY: the seed can be null.
        match unsafe { self.surface.lock(IOSurfaceLockOptions::empty(), ptr::null_mut()) } {
            0 => Ok(()),
            e => Err(SoftBufferError::PlatformError(Some(format!("IOSurfaceLock: {e}")), None)),
        }
    }

    fn unlock(&self) {
        // SAFETY: as in `lock`.
        unsafe { self.surface.unlock(IOSurfaceLockOptions::empty(), ptr::null_mut()) };
    }
}

#[derive(Debug)]
pub struct BufferImpl<'a, D, W> {
    imp: &'a mut CGImpl<D, W>,
    /// Locked, and with its lines one after the other. None: it is our own memory.
    picture: Option<Picture>,
    age: u8,
}

impl<D, W> Drop for BufferImpl<'_, D, W> {
    fn drop(&mut self) {
        // Not shown, because nothing has changed. It has what it had before.
        if let Some(p) = self.picture.take() {
            p.unlock();
            self.imp.pictures.push(p);
        }
    }
}

impl<D: HasDisplayHandle, W: HasWindowHandle> BufferInterface for BufferImpl<'_, D, W> {
    fn width(&self) -> NonZeroU32 {
        self.imp.width_now()
    }

    fn height(&self) -> NonZeroU32 {
        self.imp.height_now()
    }

    #[inline]
    fn pixels(&self) -> &[u32] {
        match &self.picture {
            // SAFETY: the surface is locked, has so many pixels, and nothing else writes to it.
            Some(p) => unsafe { std::slice::from_raw_parts(p.surface.base_address().cast::<u32>().as_ptr(), p.pixels) },
            None => &self.imp.own,
        }
    }

    #[inline]
    fn pixels_mut(&mut self) -> &mut [u32] {
        match &mut self.picture {
            // SAFETY: as above, and this is the only reference to them.
            Some(p) => unsafe { std::slice::from_raw_parts_mut(p.surface.base_address().cast::<u32>().as_ptr(), p.pixels) },
            None => &mut self.imp.own,
        }
    }

    fn age(&self) -> u8 {
        self.age
    }

    fn present(self) -> Result<(), SoftBufferError> {
        let all = Rect { x: 0, y: 0, width: self.width(), height: self.height() };
        self.present_with_damage(&[all])
    }

    fn present_with_damage(mut self, damage: &[Rect]) -> Result<(), SoftBufferError> {
        match self.picture.take() {
            Some(p) => {
                p.unlock();
                self.imp.show(p);
                Ok(())
            }
            None => self.imp.copy(damage.to_vec()),
        }
    }
}

#[derive(Debug)]
struct SendCALayer(Retained<CALayer>);

// SAFETY: CALayer is dubiously thread safe, like most things in Core Animation.
// But since we make sure to do our changes within a CATransaction, it is
// _probably_ fine for us to use CALayer from different threads.
//
// See also:
// https://developer.apple.com/documentation/quartzcore/catransaction/1448267-lock?language=objc
// https://stackoverflow.com/questions/76250226/how-to-render-content-of-calayer-on-a-background-thread
unsafe impl Send for SendCALayer {}
// SAFETY: Same as above.
unsafe impl Sync for SendCALayer {}

impl Deref for SendCALayer {
    type Target = CALayer;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
