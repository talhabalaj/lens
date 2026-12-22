//! From the design handoff. Values not used yet belong to screens that are still to come.
//!
//! Lens design tokens. Colours are 0xRRGGBB; pass them to `gpui::rgb`.
//! Sizes are logical pixels; pass them to `gpui::px`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub ground: u32,
    /// Behind an open message. Not in the handoff; asked for later.
    pub well: u32,
    pub raised: u32,
    pub hover: u32,
    pub line: u32,
    pub border: u32,
    pub text: u32,
    pub text_soft: u32,
    pub muted: u32,
    pub gold: u32,
    pub gold_hover: u32,
    pub gold_pressed: u32,
    pub on_gold: u32,
    pub positive: u32,
    pub negative: u32,
    pub paper: u32,
    pub label_green: u32,
    pub label_amber: u32,
    pub label_blue: u32,
    pub label_teal: u32,
    pub label_pink: u32,
}

pub const LIGHT: Palette = Palette {
    ground: 0xeeeeec,
    well: 0xcfcec9,
    raised: 0xffffff,
    hover: 0xe1e0dd,
    line: 0xd8d7d3,
    border: 0x85817a,
    text: 0x1c1b19,
    text_soft: 0x45423d,
    muted: 0x5f5c56,
    gold: 0x83590a,
    gold_hover: 0x6b4806,
    gold_pressed: 0x543803,
    on_gold: 0xffffff,
    positive: 0x23654a,
    negative: 0xa03a1f,
    paper: 0xffffff,
    label_green: 0x1f6f43,
    label_amber: 0x7f5300,
    label_blue: 0x1d56b8,
    label_teal: 0x0f6a75,
    label_pink: 0xa02670,
};

pub const DARK: Palette = Palette {
    ground: 0x151514,
    well: 0x090908,
    raised: 0x1e1e1c,
    hover: 0x272724,
    line: 0x30302d,
    border: 0x76726b,
    text: 0xebe8e2,
    text_soft: 0xc4c0b8,
    muted: 0x9f9b93,
    gold: 0xd6b26a,
    gold_hover: 0xe3c587,
    gold_pressed: 0xbf9a50,
    on_gold: 0x151514,
    positive: 0x8fc9b0,
    negative: 0xe0927a,
    paper: 0xffffff,
    label_green: 0x7fcf9d,
    label_amber: 0xe5b567,
    label_blue: 0x8ab4ff,
    label_teal: 0x74cdd8,
    label_pink: 0xf09ac6,
};

pub mod size {
    pub const TITLE_BAR_H: f32 = 44.0;
    pub const ABOVE_ROWS_H: f32 = 80.0;
    pub const LINE_H: f32 = 140.0;
    pub const LINE_H_SCROLLED: f32 = 44.0;
    pub const LINE_H_NARROW: f32 = 182.0;
    pub const ROW_H: f32 = 40.0;
    pub const ROW_H_NARROW: f32 = 60.0;
    pub const KEY_BAR_H: f32 = 40.0;
    pub const BUTTON_H: f32 = 34.0;
    pub const BUTTON_H_TITLE_BAR: f32 = 28.0;
    pub const EDITOR_FOOTER_H: f32 = 58.0;
    pub const RAIL_W: f32 = 184.0;
    /// How far the rows of the list reach into the rail, to have room for a mark before the sender.
    pub const MARK_W: f32 = 16.0;
    pub const SENDER_W: f32 = 208.0;
    pub const SENDER_W_768: f32 = 172.0;
    pub const KEY_COLUMN_W: f32 = 112.0;
    pub const KEY_COLUMN_W_LONG: f32 = 144.0;
    pub const KEY_COLUMN_W_768: f32 = 100.0;
    pub const TIME_W: f32 = 48.0;
    pub const TIME_W_768: f32 = 44.0;
    pub const MESSAGE_MAX_W: f32 = 640.0;
    pub const TRAFFIC_LIGHTS_W: f32 = 80.0;
    pub const GOLD_RULE: f32 = 2.0;
    pub const FOCUS_RING: f32 = 2.0;
    pub const HAIRLINE: f32 = 1.0;
    pub const RADIUS_BUTTON: f32 = 4.0;
    pub const RADIUS_CHECKBOX: f32 = 3.0;
    pub const RADIUS_BAR: f32 = 2.0;
    pub const ICON: f32 = 16.0;
    pub const ICON_SMALL: f32 = 14.0;
    pub const UNREAD_DOT: f32 = 8.0;
    pub const LABEL_BAR_W: f32 = 3.0;
    pub const LABEL_BAR_H: f32 = 13.0;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
    pub tracking: f32,
}

pub mod text {
    use super::TextStyle;

    /// San Francisco with round ends. Every Mac has it, and it may not be bundled.
    pub const FAMILY: &str = ".AppleSystemUIFontRounded";
    pub const COMMAND: TextStyle = TextStyle {
        size: 28.0,
        line_height: 36.0,
        weight: 600,
        tracking: -0.4,
    };
    pub const SPLIT: TextStyle = TextStyle {
        size: 22.0,
        line_height: 28.0,
        weight: 700,
        tracking: -0.3,
    };
    pub const SUBJECT: TextStyle = TextStyle {
        size: 21.0,
        line_height: 28.0,
        weight: 700,
        tracking: -0.3,
    };
    pub const SUBJECT_768: TextStyle = TextStyle {
        size: 19.0,
        line_height: 24.0,
        weight: 700,
        tracking: -0.2,
    };
    pub const SUBJECT_390: TextStyle = TextStyle {
        size: 18.0,
        line_height: 24.0,
        weight: 700,
        tracking: -0.2,
    };
    pub const SENDER: TextStyle = TextStyle {
        size: 16.0,
        line_height: 22.0,
        weight: 700,
        tracking: 0.0,
    };
    pub const BODY: TextStyle = TextStyle {
        size: 15.0,
        line_height: 24.0,
        weight: 400,
        tracking: 0.0,
    };
    pub const ROW: TextStyle = TextStyle {
        size: 14.0,
        line_height: 20.0,
        weight: 400,
        tracking: 0.0,
    };
    pub const ROW_UNREAD: TextStyle = TextStyle {
        size: 14.0,
        line_height: 20.0,
        weight: 700,
        tracking: 0.0,
    };
    pub const BUTTON: TextStyle = TextStyle {
        size: 14.0,
        line_height: 20.0,
        weight: 600,
        tracking: 0.0,
    };
    pub const KEY: TextStyle = TextStyle {
        size: 13.0,
        line_height: 20.0,
        weight: 700,
        tracking: 0.0,
    };
    pub const KEY_NAME: TextStyle = TextStyle {
        size: 13.0,
        line_height: 20.0,
        weight: 500,
        tracking: 0.0,
    };
    pub const META: TextStyle = TextStyle {
        size: 13.0,
        line_height: 20.0,
        weight: 400,
        tracking: 0.0,
    };
    pub const SMALL: TextStyle = TextStyle {
        size: 12.0,
        line_height: 16.0,
        weight: 400,
        tracking: 0.0,
    };
    pub const LABEL: TextStyle = TextStyle {
        size: 12.0,
        line_height: 16.0,
        weight: 600,
        tracking: 0.0,
    };
}

/// Milliseconds.
pub mod time {
    /// Another message takes the line. The handoff had no motion here; it was asked for later.
    pub const MOVE: u64 = 120;
    /// The list parts to show a message, and joins again.
    pub const OPEN: u64 = 180;
    pub const CLOSE: u64 = 140;
    pub const SLIP: u64 = 80;
    pub const LINE_SHRINK: u64 = 100;
    pub const PROGRESS: u64 = 120;
    pub const SLIP_VISIBLE: u64 = 8_000;
    /// How long G waits for its letter before it shows them all.
    pub const GOALS: u64 = 250;
    /// Whoever stays on a message this long gets its text.
    pub const STOP: u64 = 200;
}
