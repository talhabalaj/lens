//! What macOS itself draws: the material of the sidebar, the glass under what floats, and the symbols that
//! all of Apple's apps use. GPUI lays it out and draws the words on top.
//!
//! The way to do this is from `NativeGPUI`, <https://github.com/cafekery/nativegpui>, which needs another
//! version of GPUI. Copyright (c) 2026 Jace, MIT License, see `NATIVEGPUI-LICENSE` in this folder.

use std::rc::Rc;

use gpui_kit::*;

#[cfg(target_os = "macos")]
use {
    objc2::{MainThreadMarker, rc::Retained},
    objc2_app_kit::{NSColor, NSGlassEffectView, NSView, NSVisualEffectView, NSWindowOrderingMode},
    objc2_foundation::{NSPoint, NSRect, NSSize},
    std::cell::{Cell, OnceCell},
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

        use objc2_app_kit::{NSVisualEffectBlendingMode, NSVisualEffectMaterial};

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

/// The same place as AppKit gives it, which measures from the bottom.
#[cfg(target_os = "macos")]
fn in_view(content: &NSView, bounds: Bounds<Pixels>) -> NSRect {
    let from_top = f64::from(bounds.origin.y + bounds.size.height);
    NSRect::new(
        NSPoint::new(
            f64::from(bounds.origin.x),
            content.bounds().size.height - from_top,
        ),
        NSSize::new(f64::from(bounds.size.width), f64::from(bounds.size.height)),
    )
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
        let mut frame = in_view(&content, bounds);
        frame.origin.x -= OVERLAP;
        frame.origin.y -= OVERLAP;
        frame.size.width += 2. * OVERLAP;
        frame.size.height += 2. * OVERLAP;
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

/// Liquid Glass under something that floats over the mail. The mail bends at its edges.
///
/// GPUI draws what is `deferred` in a view of its own, above the web page. The glass goes right below
/// that view, so it only suits what is deferred.
#[derive(Clone)]
pub struct Sheet(Rc<Glass>);

impl Sheet {
    /// To lay under what floats, as the first child of a box of the same size. Where macOS has no
    /// glass it is a plain ground with a shadow.
    pub fn show(this: Option<&Self>, radius: f32, colors: &Colors) -> Div {
        let place = div().absolute().inset_0();
        let radius = px(radius);
        let Some(this) = this.filter(|it| it.0.is_ready()) else {
            return place
                .rounded(radius)
                .bg(colors.ground)
                .border_1()
                .border_color(colors.border.opacity(0.4))
                .shadow_xl();
        };
        let glass = this.0.clone();
        let tint = tint(colors.ground);
        let show = move |bounds, (), _: &mut Window, _: &mut App| glass.place(bounds, radius, tint);
        place.child(canvas(|_, _, _| (), show).absolute().inset_0())
    }

    /// Takes away the ones that this frame did not use. Has to be drawn after everything deferred.
    pub fn sweep(all: [Option<&Self>; 2]) -> Deferred {
        let all = all.map(Option::<&Self>::cloned);
        let sweep = move |_, (), _: &mut Window, _: &mut App| {
            for sheet in all.iter().flatten() {
                sheet.0.sweep();
            }
        };
        deferred(canvas(|_, _, _| (), sweep).absolute().size_0()).with_priority(LAST)
    }
}

/// How much of the window's own ground is in the glass. In the dark it takes more, or white words get
/// lost where a white mail shines through.
fn tint(ground: Hsla) -> Hsla {
    ground.opacity(if ground.l < 0.5 { 0.5 } else { 0.15 })
}

/// Above the priority of everything else that is deferred.
const LAST: usize = 1000;

#[cfg(target_os = "macos")]
struct Glass {
    /// Made when it is first shown. The first one takes macOS a while, and the window should not wait.
    view: OnceCell<Retained<NSGlassEffectView>>,
    main: MainThreadMarker,
    /// GPUI draws the window in it, and it holds all the other views.
    content: Retained<NSView>,
    placed: Cell<bool>,
    tint: Cell<Hsla>,
}

#[cfg(target_os = "macos")]
impl Sheet {
    /// There is none before macOS 26.
    pub fn new(window: &Window) -> Option<Self> {
        use objc2::runtime::AnyClass;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let main = MainThreadMarker::new()?;
        AnyClass::get(c"NSGlassEffectView")?;
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: it is the live view that GPUI draws this window in, and this is the main thread.
        let content = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }?;
        Some(Self(Rc::new(Glass {
            view: OnceCell::new(),
            main,
            content,
            placed: Cell::default(),
            tint: Cell::default(),
        })))
    }
}

#[cfg(target_os = "macos")]
impl Drop for Glass {
    fn drop(&mut self) {
        if let Some(view) = self.view.get() {
            view.removeFromSuperview();
        }
    }
}

#[cfg(target_os = "macos")]
impl Glass {
    /// The view above the web page. Without it the glass would cover what lies on it.
    fn overlay(&self) -> Option<Retained<NSView>> {
        let mut views = self.content.subviews().to_vec().into_iter().rev();
        views.find(|view| view.class().name() == c"GPUIOverlayView")
    }

    fn is_ready(&self) -> bool {
        self.overlay().is_some()
    }

    /// GPUI sorts its own views again at times, and then this one is no longer where it was.
    fn is_below(&self, view: &NSView, overlay: &NSView) -> bool {
        let views = self.content.subviews().to_vec().into_iter().rev();
        let below = views.skip_while(|it| **it != *overlay);
        // Only another sheet may be between them.
        let mut sheets = below
            .skip(1)
            .take_while(|it| it.downcast_ref::<NSGlassEffectView>().is_some());
        sheets.any(|it| &*it == view)
    }

    fn place(&self, bounds: Bounds<Pixels>, radius: Pixels, tint: Hsla) {
        let Some(overlay) = self.overlay() else {
            return;
        };
        self.placed.set(true);
        let view = self.view.get_or_init(|| {
            let view = NSGlassEffectView::new(self.main);
            view.setHidden(true);
            view
        });
        if !self.is_below(view, &overlay) {
            let below = NSWindowOrderingMode::Below;
            self.content
                .addSubview_positioned_relativeTo(view, below, Some(&overlay));
        }
        let frame = in_view(&self.content, bounds);
        if view.frame() != frame {
            view.setFrame(frame);
        }
        let radius = f64::from(radius);
        if (view.cornerRadius() - radius).abs() > f64::EPSILON {
            view.setCornerRadius(radius);
        }
        if self.tint.replace(tint) != tint {
            let Rgba { r, g, b, a } = tint.to_rgb();
            let [r, g, b, a] = [r, g, b, a].map(f64::from);
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a);
            view.setTintColor(Some(&color));
        }
        if view.isHidden() {
            view.setHidden(false);
        }
    }

    fn sweep(&self) {
        let Some(view) = self.view.get() else {
            return;
        };
        if !self.placed.replace(false) && !view.isHidden() {
            view.setHidden(true);
        }
    }
}

#[cfg(not(target_os = "macos"))]
struct Glass;

#[cfg(not(target_os = "macos"))]
impl Sheet {
    pub fn new(_: &Window) -> Option<Self> {
        None
    }
}

#[cfg(not(target_os = "macos"))]
#[expect(clippy::unused_self, reason = "there is never one")]
impl Glass {
    fn is_ready(&self) -> bool {
        false
    }
    fn place(&self, _: Bounds<Pixels>, _: Pixels, _: Hsla) {}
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
