//! Turns the design's values into GPUI ones, in the appearance and size that the user chose.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui_kit::{
    App, FontWeight, Hsla, Pixels, Styled, Svg, WindowAppearance,
    component::{ActiveTheme as _, Theme, ThemeMode},
    rgb, svg,
};

use crate::{
    accent,
    settings::{self, Accent, Appearance},
    tokens::{TextStyle, size, text},
};

/// How much larger than designed everything is drawn, as the bits of a number.
static SCALE: AtomicU32 = AtomicU32::new(1f32.to_bits());

/// A length of the design. All views use this one and not GPUI's, so that they grow with the text.
pub fn px(length: f32) -> Pixels {
    gpui_kit::px(length * scale())
}

fn scale() -> f32 {
    f32::from_bits(SCALE.load(Ordering::Relaxed))
}

pub fn set_scale(cx: &App) {
    let scale = settings::get(cx).text.of_interface();
    SCALE.store(scale.to_bits(), Ordering::Relaxed);
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub ground: Hsla,
    pub well: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub line: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_soft: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub on_accent: Hsla,
    pub positive: Hsla,
    pub negative: Hsla,
    pub paper: Hsla,
    labels: [Hsla; 5],
}

impl Colors {
    /// For text on `well`. In the light theme the usual ones are too faint there.
    pub fn on_well(self) -> Self {
        if self.well.l < 0.5 {
            return self;
        }
        Self {
            muted: self.text_soft,
            accent: self.accent_hover,
            ..self
        }
    }

    /// Always the same color for the same label.
    pub fn label(&self, name: &str) -> Hsla {
        let hash = name
            .bytes()
            .fold(0usize, |hash, byte| hash * 31 % 65_521 + usize::from(byte));
        self.labels[hash % self.labels.len()]
    }
}

pub fn colors(cx: &App) -> Colors {
    let palette = accent::palette(cx.theme().is_dark());
    let color = |value: u32| Hsla::from(rgb(value));
    Colors {
        ground: color(palette.ground),
        well: color(palette.well),
        raised: color(palette.raised),
        hover: color(palette.hover),
        line: color(palette.line),
        border: color(palette.border),
        text: color(palette.text),
        text_soft: color(palette.text_soft),
        muted: color(palette.muted),
        accent: color(palette.accent),
        accent_hover: color(palette.accent_hover),
        on_accent: color(palette.on_accent),
        positive: color(palette.positive),
        negative: color(palette.negative),
        paper: color(palette.paper),
        labels: [
            palette.label_green,
            palette.label_amber,
            palette.label_blue,
            palette.label_teal,
            palette.label_pink,
        ]
        .map(color),
    }
}

/// To show what choosing it would do.
pub fn accent_of(accent: Accent, cx: &App) -> Hsla {
    rgb(accent::palette_of(accent, cx.theme().is_dark()).accent).into()
}

/// How the window is divided, which depends on its width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    /// Splits have a rail of their own.
    Wide,
    /// Splits are in the title bar.
    Medium,
    /// Rows take two lines.
    Narrow,
}

impl Layout {
    pub fn of(width: Pixels) -> Self {
        if width >= px(1000.) {
            Self::Wide
        } else if width >= px(640.) {
            Self::Medium
        } else {
            Self::Narrow
        }
    }

    pub fn row_height(self) -> Pixels {
        px(match self {
            Self::Narrow => size::ROW_H_NARROW,
            _ => size::ROW_H,
        })
    }

    /// The space between the content and the window's right edge.
    pub fn margin(self) -> Pixels {
        px(match self {
            Self::Wide => 24.,
            Self::Medium => 20.,
            Self::Narrow => 16.,
        })
    }
}

#[derive(Clone, Copy)]
pub struct Look {
    pub colors: Colors,
    pub layout: Layout,
}

impl Look {
    /// Beside the rail everything is as in a smaller window, which has none.
    pub fn beside_rail(self) -> Self {
        let layout = match self.layout {
            Layout::Wide => Layout::Medium,
            other => other,
        };
        Self { layout, ..self }
    }

    pub fn on_well(self) -> Self {
        let colors = self.colors.on_well();
        Self { colors, ..self }
    }
}

pub trait Typeset: Styled + Sized {
    fn set(self, style: TextStyle) -> Self {
        self.text_size(px(style.size))
            .line_height(px(style.line_height))
            .font_weight(FontWeight(style.weight.into()))
    }
}

impl<T: Styled> Typeset for T {}

#[derive(Clone, Copy)]
pub enum Glyph {
    Check,
    Star,
    Clip,
    Offline,
    Lock,
    Download,
    Back,
}

pub fn glyph(glyph: Glyph, side: f32, color: Hsla) -> Svg {
    macro_rules! drawing {
        ($fill:literal, $path:literal) => {
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill=""#,
                $fill,
                r#"" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" d=""#,
                $path,
                r#""/></svg>"#
            )
        };
    }
    let data = match glyph {
        Glyph::Check => drawing!("none", "M3 8.5l3.2 3.2L13 4.8"),
        Glyph::Star => drawing!(
            "black",
            "M8 2l1.8 3.8 4.2.6-3 2.9.7 4.1L8 11.4l-3.7 2 .7-4.1-3-2.9 4.2-.6z"
        ),
        Glyph::Clip => drawing!(
            "none",
            "M12.5 7.5l-5 5a2.8 2.8 0 0 1-4-4l5.5-5.5a1.9 1.9 0 0 1 2.7 2.7l-5.3 5.3a.9.9 0 0 1-1.3-1.3l4.6-4.6"
        ),
        Glyph::Offline => drawing!(
            "none",
            "M2 2l12 12M4.5 6.2A3.2 3.2 0 0 0 4.7 12.5H11M6.3 4.2a3.8 3.8 0 0 1 5.5 2.9A2.8 2.8 0 0 1 13.6 11.3"
        ),
        Glyph::Lock => drawing!("none", "M4 7.5h8v5.5H4zM5.5 7.5V5.5a2.5 2.5 0 0 1 5 0v2"),
        Glyph::Download => drawing!("none", "M8 2.5v8M4.8 7.5L8 10.7l3.2-3.2M3 13.5h10"),
        Glyph::Back => drawing!("none", "M13 8H3.5M7.5 3.8L3.3 8l4.2 4.2"),
    };
    svg()
        .data(data.as_bytes())
        .flex_none()
        .size(px(side))
        .text_color(color)
}

/// `None` follows the system.
fn chosen_dark(cx: &App) -> Option<bool> {
    match settings::get(cx).appearance {
        Appearance::System => None,
        Appearance::Light => Some(false),
        Appearance::Dark => Some(true),
    }
}

pub fn follow(appearance: WindowAppearance, cx: &mut App) {
    let system = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let dark = chosen_dark(cx).unwrap_or(system);
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    // The text input is the only part that takes its looks from the component library.
    accent::choose(settings::get(cx).accent);
    let palette = accent::palette(dark);
    let theme = Theme::global_mut(cx);
    theme.font_family = text::FAMILY.into();
    theme.foreground = rgb(palette.text).into();
    theme.background = rgb(palette.ground).into();
    theme.caret = rgb(palette.accent).into();
    theme.selection = Hsla::from(rgb(palette.accent)).opacity(0.35);
}

/// What the page sees in `prefers-color-scheme`.
pub fn webview_theme(cx: &App) -> wry::Theme {
    match chosen_dark(cx) {
        Some(true) => wry::Theme::Dark,
        Some(false) => wry::Theme::Light,
        None => wry::Theme::Auto,
    }
}
