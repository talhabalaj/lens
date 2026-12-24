//! What macOS itself draws behind the window: the material of the sidebar. And the symbols that all of
//! Apple's apps use. GPUI lays it out and draws the words on top.
//!
//! The way to do this is from `NativeGPUI`, <https://github.com/cafekery/nativegpui>, which needs another
//! version of GPUI. Copyright (c) 2026 Jace, MIT License, see `NATIVEGPUI-LICENSE` in this folder.

use std::rc::Rc;

use gpui_kit::*;

#[cfg(target_os = "macos")]
use {
    objc2::rc::Retained,
    objc2_app_kit::NSVisualEffectView,
    objc2_foundation::{NSPoint, NSRect, NSSize},
    std::cell::Cell,
};

use crate::theme::{Colors, px};

/// The opening ends on whole pixels, and would show a line of black where the view ends before.
#[cfg(target_os = "macos")]
const OVERLAP: f64 = 1.;

/// Lets through what is behind the window, as the sidebars of Apple's apps do.
///
/// GPUI can show a view of macOS under its own content, but not in a window that also has a web
/// page: there it only cuts the opening. So the opening is for an empty view, and the material goes
/// under it by `Pane::place`.
pub struct Sidebar {
    opening: NativeView,
    pane: Rc<Pane>,
}

impl Sidebar {
    /// To lay under everything in the sidebar.
    pub fn show(this: Option<&Self>, colors: &Colors) -> Div {
        let place = div().absolute().inset_0();
        let Some(this) = this else {
            return place.bg(colors.hover);
        };
        let pane = this.pane.clone();
        let show = move |bounds, (), _: &mut Window, _: &mut App| pane.place(bounds);
        place
            .child(this.opening.clone())
            .child(canvas(|_, _, _| (), show).absolute().inset_0())
    }

    /// Has to be the last thing in the window: takes it away if this frame did not use it.
    pub fn sweep(this: Option<&Self>) -> impl IntoElement + use<> {
        let pane = this.map(|it| it.pane.clone());
        let sweep = move |_, (), _: &mut Window, _: &mut App| {
            if let Some(pane) = &pane {
                pane.sweep();
            }
        };
        canvas(|_, _, _| (), sweep).absolute().size_0()
    }
}

#[cfg(target_os = "macos")]
struct Pane {
    /// As large as the opening.
    view: Retained<NSVisualEffectView>,
    placed: Cell<bool>,
}

#[cfg(target_os = "macos")]
impl Sidebar {
    pub fn new(window: &mut Window, cx: &mut App) -> Option<Self> {
        use std::ptr::NonNull;

        use objc2::MainThreadMarker;
        use objc2_app_kit::{
            NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSWindowOrderingMode,
        };

        let main = MainThreadMarker::new()?;
        let view = NSVisualEffectView::new(main);
        view.setMaterial(NSVisualEffectMaterial::Sidebar);
        view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        view.setHidden(true);
        let empty = NSView::new(main);
        // SAFETY: it is a live NSView in no other window. From here on GPUI alone places it.
        let opening = unsafe { NativeView::new(NonNull::from(&*empty).cast(), window, cx) }.ok()?;
        // GPUI has put it in a view of its own, next to the one that it draws in and under that.
        // SAFETY: both are views of a window that is there, and this is the main thread.
        let neighbor = unsafe { empty.superview() }?;
        // SAFETY: as above.
        let content = unsafe { neighbor.superview() }?;
        content.addSubview_positioned_relativeTo(
            &view,
            NSWindowOrderingMode::Below,
            Some(&neighbor),
        );
        Some(Self {
            opening,
            pane: Rc::new(Pane {
                view,
                placed: Cell::default(),
            }),
        })
    }
}

#[cfg(target_os = "macos")]
impl Pane {
    /// Shows it in this part of the window.
    fn place(&self, bounds: Bounds<Pixels>) {
        self.placed.set(true);
        // SAFETY: the window keeps the view that holds this one, and this is the main thread.
        let Some(content) = (unsafe { self.view.superview() }) else {
            return;
        };
        // AppKit measures from the bottom.
        let from_top = f64::from(bounds.origin.y + bounds.size.height);
        let frame = NSRect::new(
            NSPoint::new(
                f64::from(bounds.origin.x) - OVERLAP,
                content.bounds().size.height - from_top - OVERLAP,
            ),
            NSSize::new(
                f64::from(bounds.size.width) + 2. * OVERLAP,
                f64::from(bounds.size.height) + 2. * OVERLAP,
            ),
        );
        if self.view.frame() != frame {
            self.view.setFrame(frame);
        }
        if self.view.isHidden() {
            self.view.setHidden(false);
        }
    }

    fn sweep(&self) {
        if !self.placed.replace(false) && !self.view.isHidden() {
            self.view.setHidden(true);
        }
    }
}

#[cfg(not(target_os = "macos"))]
struct Pane;

#[cfg(not(target_os = "macos"))]
impl Sidebar {
    pub fn new(_: &mut Window, _: &mut App) -> Option<Self> {
        None
    }
}

#[cfg(not(target_os = "macos"))]
#[expect(clippy::unused_self, reason = "there is never one")]
impl Pane {
    fn place(&self, _: Bounds<Pixels>) {}
    fn sweep(&self) {}
}

/// One of Apple's symbols by its name, in the middle of a square with this side. `points` is the size
/// of the text that it goes with.
pub fn symbol(name: &'static str, points: f32, side: f32, color: Hsla) -> Div {
    let side = px(side).round();
    let image = draw(name, f32::from(px(points)), f32::from(side), color);
    div()
        .flex_none()
        .size(side)
        .children(image.map(|image| img(image).size_full()))
}

#[cfg(target_os = "macos")]
fn draw(
    name: &'static str,
    points: f32,
    side: f32,
    color: Hsla,
) -> Option<std::sync::Arc<RenderImage>> {
    use std::{cell::RefCell, collections::HashMap, sync::Arc};

    type Drawn = HashMap<(&'static str, u32, u32), Option<Arc<RenderImage>>>;
    thread_local! {
        /// They are few: each symbol in the sizes and colors that the window uses.
        static DRAWN: RefCell<Drawn> = RefCell::default();
    }
    let color = color.to_rgb();
    let key = (name, points.to_bits(), u32::from(color));
    if let Some(image) = DRAWN.with_borrow(|drawn| drawn.get(&key).cloned()) {
        return image;
    }
    let image = rasterize(name, points, side, color);
    DRAWN.with_borrow_mut(|drawn| drawn.insert(key, image.clone()));
    image
}

/// Has macOS draw the symbol, and takes over only how much of each pixel it covers.
#[cfg(target_os = "macos")]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "sizes are small, and colors go from 0 to 1"
)]
fn rasterize(
    name: &str,
    points: f32,
    side: f32,
    color: Rgba,
) -> Option<std::sync::Arc<RenderImage>> {
    use objc2::AllocAnyThread as _;
    use objc2_app_kit::{
        NSBitmapImageRep, NSDeviceRGBColorSpace, NSFontWeightMedium, NSGraphicsContext, NSImage,
        NSImageSymbolConfiguration, NSImageSymbolScale,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    /// Sharp on every Mac with a Retina screen.
    const DENSITY: f64 = 2.;

    let name = NSString::from_str(name);
    // SAFETY: a constant of AppKit.
    let weight = unsafe { NSFontWeightMedium };
    let look = NSImageSymbolConfiguration::configurationWithPointSize_weight_scale(
        points.into(),
        weight,
        NSImageSymbolScale::Medium,
    );
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)?
        .imageWithSymbolConfiguration(&look)?;
    let pixels = (f64::from(side) * DENSITY).round() as isize;
    // SAFETY: without planes it makes room for the pixels itself, four bytes for each.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            pixels,
            pixels,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            pixels * 4,
            32,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    let (own, room) = (image.size(), pixels as f64);
    let (width, height) = (own.width * DENSITY, own.height * DENSITY);
    let corner = NSPoint::new(
        ((room - width) / 2.).round(),
        ((room - height) / 2.).round(),
    );
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    image.drawInRect(NSRect::new(corner, NSSize::new(width, height)));
    context.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();

    let data = bitmap.bitmapData();
    if data.is_null() {
        return None;
    }
    let pixels = pixels as u32;
    // SAFETY: the bitmap was made with this many bytes, and lives until the end of this function.
    let drawn = unsafe { std::slice::from_raw_parts(data, (pixels * pixels * 4) as usize) };
    let byte = |value: f32| (value * 255.).round() as u8;
    // GPUI wants blue first.
    let ink = [byte(color.b), byte(color.g), byte(color.r)];
    let colored = drawn.as_chunks::<4>().0.iter().flat_map(|pixel| {
        let covered = f32::from(pixel[3]) / 255. * color.a;
        [ink[0], ink[1], ink[2], byte(covered)]
    });
    let image = image::RgbaImage::from_raw(pixels, pixels, colored.collect())?;
    Some(std::sync::Arc::new(RenderImage::new([image::Frame::new(
        image,
    )])))
}

#[cfg(not(target_os = "macos"))]
fn draw(_: &'static str, _: f32, _: f32, _: Hsla) -> Option<std::sync::Arc<RenderImage>> {
    None
}
