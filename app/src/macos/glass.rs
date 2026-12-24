//! What macOS itself draws in the window: Liquid Glass behind the sidebar and the buttons, and the
//! symbols that all of Apple's apps use. GPUI lays it out and draws the words on top.
//!
//! The way to do this is from `NativeGPUI`, <https://github.com/cafekery/nativegpui>, which needs another
//! version of GPUI. Copyright (c) 2026 Jace, MIT License, see `NATIVEGPUI-LICENSE` in this folder.

use std::rc::Rc;

use gpui_kit::*;

#[cfg(target_os = "macos")]
use {
    objc2::rc::Retained,
    objc2_app_kit::{NSBox, NSGlassEffectView, NSView},
    objc2_foundation::{NSPoint, NSRect, NSSize},
    std::cell::Cell,
};

use crate::theme::{Colors, px};

/// The room around the glass for its edge. Sheets beside each other have twice that between them.
const ROOM: f32 = 4.;

/// The opening ends on whole pixels, and would show a line of black where the holder ends before.
#[cfg(target_os = "macos")]
const OVERLAP: f64 = 1.;

/// How many groups of buttons there can be at once.
const GROUPS: usize = 6;

/// A sheet of glass. It is made once, and shown wherever it is needed in a frame.
///
/// GPUI can show a view of macOS under its own content, but not in a window that also has a web
/// page: there it only cuts the opening. So the opening is for an empty view, and the glass goes
/// under it by `Pane::place`.
struct Sheet {
    opening: NativeView,
    pane: Rc<Pane>,
}

/// All sheets of a window. Before macOS 26 there are none, and plain shapes take their place.
#[derive(Default)]
pub struct Glass {
    sidebar: Option<Sheet>,
    groups: Vec<Sheet>,
}

impl Glass {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            sidebar: Sheet::new(window, cx),
            groups: (0..GROUPS).filter_map(|_| Sheet::new(window, cx)).collect(),
        }
    }

    /// To lay under everything in the sidebar.
    pub fn sidebar(&self, radius: Pixels, colors: &Colors) -> Div {
        sheet(
            self.sidebar.as_ref(),
            radius,
            Some(colors.accent.opacity(0.1)),
            colors,
        )
    }

    /// To lay under a group of buttons. Each needs a number of its own.
    pub fn group(&self, at: usize, radius: Pixels, colors: &Colors) -> Div {
        sheet(self.groups.get(at), radius, None, colors)
    }

    /// Has to be the last thing in the window: takes away the glass that this frame did not use.
    pub fn sweep(&self) -> impl IntoElement + use<> {
        let sheets = self.sidebar.iter().chain(&self.groups);
        let panes: Vec<_> = sheets.map(|sheet| sheet.pane.clone()).collect();
        let sweep = move |_, (), _: &mut Window, _: &mut App| {
            for pane in &panes {
                pane.sweep();
            }
        };
        canvas(|_, _, _| (), sweep).absolute().size_0()
    }
}

fn sheet(sheet: Option<&Sheet>, radius: Pixels, tint: Option<Hsla>, colors: &Colors) -> Div {
    let place = div().absolute();
    let Some(sheet) = sheet else {
        return place
            .inset_0()
            .rounded(radius)
            .bg(colors.hover)
            .border_1()
            .border_color(colors.line);
    };
    sheet.pane.tell(f32::from(radius), tint, colors.ground);
    let pane = sheet.pane.clone();
    let show = move |bounds, (), _: &mut Window, _: &mut App| pane.place(bounds);
    place
        .inset(gpui_kit::px(-ROOM))
        .child(sheet.opening.clone())
        .child(canvas(|_, _, _| (), show).absolute().inset_0())
}

#[cfg(target_os = "macos")]
struct Pane {
    /// Holds the two others, and is as large as the opening.
    holder: Retained<NSView>,
    glass: Retained<NSGlassEffectView>,
    /// The color of the window under the glass, which would be black otherwise.
    under: Retained<NSBox>,
    /// The radius of its corners, its tint and that color, as macOS was last told.
    told: Cell<Option<(f32, Option<Hsla>, Hsla)>>,
    placed: Cell<bool>,
}

#[cfg(target_os = "macos")]
impl Sheet {
    fn new(window: &mut Window, cx: &mut App) -> Option<Self> {
        use std::ptr::NonNull;

        use objc2::{MainThreadMarker, MainThreadOnly as _, runtime::AnyClass};
        use objc2_app_kit::{
            NSAutoresizingMaskOptions, NSBoxType, NSTitlePosition, NSWindowOrderingMode,
        };

        let main = MainThreadMarker::new()?;
        AnyClass::get(c"NSGlassEffectView")?;
        let room = f64::from(ROOM) + OVERLAP;
        let side = 100.;
        let outer = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
        let inner = NSRect::new(
            NSPoint::new(room, room),
            NSSize::new(side - 2. * room, side - 2. * room),
        );
        let grows = NSAutoresizingMaskOptions::ViewWidthSizable
            | NSAutoresizingMaskOptions::ViewHeightSizable;
        let holder = NSView::initWithFrame(NSView::alloc(main), outer);
        holder.setWantsLayer(true);
        holder.setHidden(true);
        let under = NSBox::initWithFrame(NSBox::alloc(main), outer);
        under.setBoxType(NSBoxType::Custom);
        under.setTitlePosition(NSTitlePosition::NoTitle);
        under.setBorderWidth(0.);
        under.setAutoresizingMask(grows);
        holder.addSubview(&under);
        let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(main), inner);
        glass.setAutoresizingMask(grows);
        holder.addSubview(&glass);

        let empty = NSView::initWithFrame(NSView::alloc(main), outer);
        // SAFETY: it is a live NSView in no other window. From here on GPUI alone places it.
        let opening = unsafe { NativeView::new(NonNull::from(&*empty).cast(), window, cx) }.ok()?;
        // GPUI has put it in a view of its own, next to the one that it draws in and under that.
        // SAFETY: both are views of a window that is there, and this is the main thread.
        let neighbor = unsafe { empty.superview() }?;
        // SAFETY: as above.
        let content = unsafe { neighbor.superview() }?;
        content.addSubview_positioned_relativeTo(
            &holder,
            NSWindowOrderingMode::Below,
            Some(&neighbor),
        );
        Some(Self {
            opening,
            pane: Rc::new(Pane {
                holder,
                glass,
                under,
                told: Cell::default(),
                placed: Cell::default(),
            }),
        })
    }
}

#[cfg(target_os = "macos")]
impl Pane {
    fn tell(&self, radius: f32, tint: Option<Hsla>, ground: Hsla) {
        use objc2_app_kit::{
            NSAppearance, NSAppearanceCustomization as _, NSAppearanceNameAqua,
            NSAppearanceNameDarkAqua, NSColor,
        };

        let all = Some((radius, tint, ground));
        if self.told.replace(all) == all {
            return;
        }
        self.glass.setCornerRadius(radius.into());
        let color = |it: Hsla| {
            let Rgba { r, g, b, a } = it.to_rgb();
            NSColor::colorWithSRGBRed_green_blue_alpha(r.into(), g.into(), b.into(), a.into())
        };
        self.glass.setTintColor(tint.map(color).as_deref());
        self.under.setFillColor(&color(ground));
        // The user can choose another appearance for Lens than for the Mac.
        // SAFETY: the names are constants of AppKit.
        let name = unsafe {
            match ground.l < 0.5 {
                true => NSAppearanceNameDarkAqua,
                false => NSAppearanceNameAqua,
            }
        };
        self.holder
            .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
    }

    /// Shows it in this part of the window.
    fn place(&self, bounds: Bounds<Pixels>) {
        self.placed.set(true);
        // SAFETY: the window keeps the view that holds this one, and this is the main thread.
        let Some(content) = (unsafe { self.holder.superview() }) else {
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
        if self.holder.frame() != frame {
            self.holder.setFrame(frame);
        }
        if self.holder.isHidden() {
            self.holder.setHidden(false);
        }
    }

    fn sweep(&self) {
        if !self.placed.replace(false) && !self.holder.isHidden() {
            self.holder.setHidden(true);
        }
    }
}

#[cfg(not(target_os = "macos"))]
struct Pane;

#[cfg(not(target_os = "macos"))]
impl Sheet {
    fn new(_: &mut Window, _: &mut App) -> Option<Self> {
        None
    }
}

#[cfg(not(target_os = "macos"))]
#[expect(clippy::unused_self, reason = "there is never one")]
impl Pane {
    fn tell(&self, _: f32, _: Option<Hsla>, _: Hsla) {}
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
