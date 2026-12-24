//! The color that the user chose for what is current or can be pressed. A little of it is in every
//! other color of the window too, so that it all belongs together.

use std::sync::atomic::{AtomicU8, Ordering};

use gpui_kit::{Hsla, Rgba, rgb};

use crate::{
    settings::{Accent, Choice as _},
    tokens::{DARK, LIGHT, Palette},
};

/// The place of the chosen one. Pages are made on other threads, which cannot ask the settings.
static CHOSEN: AtomicU8 = AtomicU8::new(0);

pub fn choose(accent: Accent) {
    let place = u8::try_from(accent.place()).unwrap_or_default();
    CHOSEN.store(place, Ordering::Relaxed);
}

fn chosen() -> Accent {
    let place = usize::from(CHOSEN.load(Ordering::Relaxed));
    Accent::ALL[place % Accent::ALL.len()].0
}

/// The colors of the window as they are now.
pub fn palette(dark: bool) -> Palette {
    palette_of(chosen(), dark)
}

/// The accent, and what it is on `well` or under the mouse, first on light and then on dark.
fn accents(accent: Accent) -> [(u32, u32); 2] {
    match accent {
        Accent::Gold => [(0x83590a, 0x6b4806), (0xd6b26a, 0xe3c587)],
        Accent::Rose => [(0xa8285f, 0x861d4a), (0xf09ab8, 0xf6b4ca)],
        Accent::Purple => [(0x6b3fb0, 0x553093), (0xc2a5ff, 0xd3bdff)],
        Accent::Blue => [(0x1d56b8, 0x17458f), (0x8ab4ff, 0xa9c8ff)],
        Accent::Green => [(0x1f6a41, 0x175533), (0x7fcf9d, 0x9bdcb3)],
        Accent::Graphite => [(0x4a4a4e, 0x38383b), (0xc6c6cb, 0xdadade)],
    }
}

pub fn palette_of(accent: Accent, dark: bool) -> Palette {
    let plain = if dark { DARK } else { LIGHT };
    let (color, hover) = accents(accent)[usize::from(dark)];
    // Gray has no hue to give.
    let much = if accent == Accent::Graphite { 0. } else { 1. };
    let hue = match accent {
        // Their own look green when they are this dark or faint.
        Accent::Gold => 34. / 360.,
        Accent::Blue => 226. / 360.,
        _ => Hsla::from(rgb(color)).h,
    };
    let surface = |plain| tinted(plain, hue, much * if dark { 0.036 } else { 0.042 });
    let text = |plain| tinted(plain, hue, much * 0.03);
    Palette {
        ground: surface(plain.ground),
        well: surface(plain.well),
        well_line: surface(plain.well_line),
        raised: surface(plain.raised),
        hover: surface(plain.hover),
        line: surface(plain.line),
        border: surface(plain.border),
        text: text(plain.text),
        text_soft: text(plain.text_soft),
        muted: text(plain.muted),
        accent: color,
        accent_hover: hover,
        on_accent: text(plain.on_accent),
        ..plain
    }
}

/// The same lightness in another hue. `chroma` is how far apart red, green and blue are at most, so
/// it looks the same on light and dark. White has no room for any and stays white.
fn tinted(plain: u32, hue: f32, chroma: f32) -> u32 {
    let lightness = Hsla::from(rgb(plain)).l;
    let room = 1. - (2. * lightness - 1.).abs();
    let saturation = if room > 0. { chroma / room } else { 0. };
    let color = Hsla {
        h: hue,
        s: saturation.min(0.5),
        l: lightness,
        a: 1.,
    };
    number(color.to_rgb())
}

fn number(color: Rgba) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "colors go from 0 to 1"
    )]
    let byte = |value: f32| (value * 255.).round() as u32;
    byte(color.r) << 16 | byte(color.g) << 8 | byte(color.b)
}

#[cfg(test)]
mod tests {
    use super::{Accent, Palette, palette_of};
    use crate::settings::Choice as _;

    /// How WCAG measures it, from 1 to 21.
    fn contrast(one: u32, other: u32) -> f64 {
        let light = |color: u32| {
            let part = |shift: u32| {
                let value = f64::from(color >> shift & 0xff) / 255.;
                match value <= 0.04045 {
                    true => value / 12.92,
                    false => ((value + 0.055) / 1.055).powf(2.4),
                }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        let (one, other) = (light(one) + 0.05, light(other) + 0.05);
        one.max(other) / one.min(other)
    }

    #[test]
    fn every_accent_can_be_read_everywhere() {
        for &(accent, name, _) in Accent::ALL {
            for dark in [false, true] {
                let it = palette_of(accent, dark);
                let on_well = match dark {
                    true => [it.muted, it.accent],
                    // As `Colors::on_well` has it.
                    false => [it.text_soft, it.accent_hover],
                };
                let mut pairs = vec![
                    ("on accent", it.on_accent, it.accent),
                    ("on accent under the mouse", it.on_accent, it.accent_hover),
                ];
                for ground in [it.ground, it.raised, it.hover] {
                    pairs.extend([
                        ("text", it.text, ground),
                        ("soft", it.text_soft, ground),
                        ("muted", it.muted, ground),
                        ("accent", it.accent, ground),
                    ]);
                }
                pairs.extend(on_well.map(|color| ("on well", color, it.well)));
                for (what, color, ground) in pairs {
                    let found = contrast(color, ground);
                    assert!(
                        found >= 4.5,
                        "{name}, dark: {dark}, {what} {color:06x} on {ground:06x}: {found:.2}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_little_of_the_accent_is_in_all_but_white() {
        let spread = |color: u32| {
            let parts = [color >> 16 & 0xff, color >> 8 & 0xff, color & 0xff];
            parts.iter().max().unwrap() - parts.iter().min().unwrap()
        };
        for &(accent, name, _) in Accent::ALL {
            for dark in [false, true] {
                let Palette {
                    ground,
                    well,
                    hover,
                    line,
                    ..
                } = palette_of(accent, dark);
                for color in [ground, well, hover, line] {
                    if color == 0x00ff_ffff {
                        continue;
                    }
                    match accent {
                        Accent::Graphite => assert!(spread(color) <= 1, "{color:06x}"),
                        _ => assert!((4..=13).contains(&spread(color)), "{name} {color:06x}"),
                    }
                }
            }
        }
    }
}
