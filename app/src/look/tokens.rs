//! From the design handoff. Values not used yet belong to screens that are still to come.
//!
//! Lens design tokens. Colours are 0xRRGGBB; pass them to `gpui::rgb`.
//! Sizes are logical pixels; pass them to `gpui::px`.

/// Before the chosen accent is mixed in, see `accent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub ground: u32,
    /// Behind the cards of a conversation. Not in the handoff; asked for later.
    pub well: u32,
    /// Between things that are on it.
    pub well_line: u32,
    pub raised: u32,
    /// Where a picture of someone would be, with white letters on it.
    pub face: u32,
    pub hover: u32,
    pub line: u32,
    pub border: u32,
    pub text: u32,
    pub text_soft: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub on_accent: u32,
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
    ground: 0xffffff,
    well: 0xf1f1f4,
    well_line: 0xe2e2e5,
    raised: 0xffffff,
    face: 0x6c6c72,
    hover: 0xf0f0f2,
    line: 0xe2e2e5,
    border: 0x88888d,
    text: 0x1d1d1f,
    text_soft: 0x46464a,
    muted: 0x67676c,
    accent: 0x83590a,
    accent_hover: 0x6b4806,
    on_accent: 0xffffff,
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
    ground: 0x1e1e20,
    well: 0x161618,
    well_line: 0x39393c,
    raised: 0x1e1e20,
    face: 0x66666c,
    hover: 0x2c2c2f,
    line: 0x39393c,
    border: 0x7e7e83,
    text: 0xf2f2f4,
    text_soft: 0xc8c8cd,
    muted: 0xa1a1a7,
    accent: 0xd6b26a,
    accent_hover: 0xe3c587,
    on_accent: 0x151514,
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
    pub const TITLE_BAR_H: f32 = 52.0;
    /// What the app says at the bottom, floating over the mail.
    pub const SLIP_H: f32 = 44.;
    pub const SLIP_W: f32 = 600.;
    pub const SLIP_GAP: f32 = 16.;
    pub const ROW_H: f32 = 36.0;
    pub const ROW_H_NARROW: f32 = 76.0;
    pub const KEY_BAR_H: f32 = 38.0;
    pub const BUTTON_H: f32 = 32.0;
    pub const BUTTON_H_TITLE_BAR: f32 = 28.0;
    /// A key with its name, which is a button too.
    pub const HINT_H: f32 = 24.0;
    pub const RAIL_W: f32 = 220.0;
    /// The rows of the sidebar keep this far from its edges.
    pub const RAIL_GAP: f32 = 10.0;
    pub const RAIL_ROW_H: f32 = 30.0;
    /// The mark of the current row, and how far it keeps from the edges of the list.
    pub const RADIUS_ROW: f32 = 8.0;
    pub const ROW_GAP: f32 = 8.0;
    pub const AVATAR: f32 = 38.0;
    /// The list, when the open message is beside it.
    pub const LIST_W: f32 = 344.0;
    /// Where the box and the unread dot of a row are, with room on both sides, also from the mark.
    pub const BOX_LEFT: f32 = 17.0;
    /// Where the sender begins, after them.
    pub const SENDER_LEFT: f32 = 42.0;
    pub const SENDER_W: f32 = 188.0;
    /// Where the second column begins, as wide as the senders and the gap after them.
    pub const COLUMN_W: f32 = 200.0;
    pub const TIME_W: f32 = 44.0;
    pub const MESSAGE_MAX_W: f32 = 640.0;
    pub const RADIUS_BUTTON: f32 = 16.0;
    pub const RADIUS_CHECKBOX: f32 = 5.0;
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

    /// San Francisco. Every Mac has it, and it may not be bundled.
    pub const FAMILY: &str = ".AppleSystemUIFont";
    pub const COMMAND: TextStyle = TextStyle {
        size: 28.0,
        line_height: 36.0,
        weight: 600,
        tracking: -0.4,
    };
    /// What is typed in the panel over the window.
    pub const FIELD: TextStyle = TextStyle {
        size: 19.0,
        line_height: 26.0,
        weight: 400,
        tracking: 0.0,
    };
    pub const SPLIT: TextStyle = TextStyle {
        size: 22.0,
        line_height: 28.0,
        weight: 600,
        tracking: -0.3,
    };
    pub const SUBJECT: TextStyle = TextStyle {
        size: 21.0,
        line_height: 28.0,
        weight: 600,
        tracking: -0.3,
    };
    pub const SUBJECT_390: TextStyle = TextStyle {
        size: 18.0,
        line_height: 24.0,
        weight: 600,
        tracking: -0.2,
    };
    pub const SENDER: TextStyle = TextStyle {
        size: 16.0,
        line_height: 22.0,
        weight: 600,
        tracking: 0.0,
    };
    pub const BODY: TextStyle = TextStyle {
        size: 15.0,
        line_height: 24.0,
        weight: 400,
        tracking: 0.0,
    };
    pub const ROW: TextStyle = TextStyle {
        size: 13.5,
        line_height: 20.0,
        weight: 400,
        tracking: 0.0,
    };
    pub const BUTTON: TextStyle = TextStyle {
        size: 13.0,
        line_height: 20.0,
        weight: 500,
        tracking: 0.0,
    };
    pub const KEY: TextStyle = TextStyle {
        size: 13.0,
        line_height: 20.0,
        weight: 600,
        tracking: 0.0,
    };
    pub const KEY_NAME: TextStyle = TextStyle {
        size: 12.0,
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
    /// The name of the list, above it.
    pub const PLACE: TextStyle = TextStyle {
        size: 15.0,
        line_height: 19.0,
        weight: 600,
        tracking: 0.0,
    };
    /// Above a part of the sidebar.
    pub const SECTION: TextStyle = TextStyle {
        size: 11.0,
        line_height: 16.0,
        weight: 600,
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
    /// The page moves a little when another message comes.
    pub const MOVE: u64 = 120;
    pub const SLIP_VISIBLE: u64 = 8_000;
    /// How long G waits for its letter before it shows them all.
    pub const GOALS: u64 = 250;
    /// Whoever stays on a message this long gets its text.
    pub const STOP: u64 = 200;
    /// With the message beside the list, whoever stays on it this long has read it.
    pub const STAY: u64 = 1_000;
}
