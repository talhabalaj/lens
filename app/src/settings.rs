//! What the user chose. It is kept in a file of its own, next to the mail and not in it, because it is
//! about this Mac and the person at it: signing out deletes the mail and leaves this alone.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use gpui_kit::{App, Global};
use mail_core::Helper;
use serde_json::{Map, Value, json};

/// Something with a few values to choose from.
pub trait Choice: Copy + PartialEq + 'static {
    /// Each value, how the file calls it, and how the window does.
    const ALL: &'static [(Self, &'static str, &'static str)];

    fn place(self) -> usize {
        let mut all = Self::ALL.iter();
        all.position(|it| it.0 == self).expect("all are there")
    }

    fn id(self) -> &'static str {
        Self::ALL[self.place()].1
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().find(|it| it.1 == id).map(|it| it.0)
    }

    fn names() -> Vec<&'static str> {
        Self::ALL.iter().map(|it| it.2).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Appearance {
    System,
    Light,
    Dark,
}

impl Appearance {
    /// What macOS has to be told, unless it is the one of the Mac.
    pub fn dark(self) -> Option<bool> {
        match self {
            Self::System => None,
            Self::Light => Some(false),
            Self::Dark => Some(true),
        }
    }
}

impl Choice for Appearance {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::System, "system", "System"),
        (Self::Light, "light", "Light"),
        (Self::Dark, "dark", "Dark"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextSize {
    Small,
    Standard,
    Large,
    Largest,
}

impl Choice for TextSize {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::Small, "small", "Small"),
        (Self::Standard, "standard", "Standard"),
        (Self::Large, "large", "Large"),
        (Self::Largest, "largest", "Largest"),
    ];
}

impl TextSize {
    /// How much larger than designed the window is drawn.
    pub fn of_interface(self) -> f32 {
        match self {
            Self::Small => 0.9,
            Self::Standard => 1.,
            Self::Large => 1.15,
            Self::Largest => 1.3,
        }
    }

    /// The same for messages. A page can scroll, so there is more room to grow.
    pub fn of_messages(self) -> f32 {
        match self {
            Self::Small => 0.9,
            Self::Standard => 1.,
            Self::Large => 1.25,
            Self::Largest => 1.5,
        }
    }
}

/// The color of what is current or can be pressed, see the module `accent`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Accent {
    Gold,
    Rose,
    Purple,
    Blue,
    Green,
    Graphite,
}

impl Choice for Accent {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::Gold, "gold", "Gold"),
        (Self::Rose, "rose", "Rose"),
        (Self::Purple, "purple", "Purple"),
        (Self::Blue, "blue", "Blue"),
        (Self::Green, "green", "Green"),
        (Self::Graphite, "graphite", "Graphite"),
    ];
}

/// Where an open message goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Columns {
    /// In the place of the list.
    One,
    /// Beside it, if the window is wide enough.
    Three,
}

impl Choice for Columns {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::One, "one", "One at a time"),
        (Self::Three, "three", "Three columns"),
    ];
}

/// Which new mail to announce.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Notices {
    Off,
    Primary,
    All,
}

impl Choice for Notices {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::Off, "off", "Off"),
        (Self::Primary, "primary", "Primary only"),
        (Self::All, "all", "All"),
    ];
}

/// Who suggests replies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Suggest {
    Off,
    Claude,
    Codex,
}

impl Choice for Suggest {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::Off, "off", "Off"),
        (Self::Claude, "claude", "Claude"),
        (Self::Codex, "codex", "Codex"),
    ];
}

impl Suggest {
    pub fn helper(self) -> Option<Helper> {
        match self {
            Self::Off => None,
            Self::Claude => Some(Helper::Claude),
            Self::Codex => Some(Helper::Codex),
        }
    }
}

/// How long a helper thinks. Both know these names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Choice for Effort {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::Low, "low", "Low"),
        (Self::Medium, "medium", "Medium"),
        (Self::High, "high", "High"),
    ];
}

/// How to run Claude or Codex. What is `None` was not chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct HelperChoice {
    pub program: Option<String>,
    pub login: Option<String>,
    pub model: Option<String>,
    pub effort: Effort,
}

impl Default for HelperChoice {
    fn default() -> Self {
        Self {
            program: None,
            login: None,
            model: None,
            effort: Effort::Low,
        }
    }
}

impl HelperChoice {
    fn read(found: Option<Value>) -> Self {
        let found = found.unwrap_or_default();
        let text = |name: &str| found[name].as_str().map(str::to_owned);
        Self {
            program: text("program"),
            login: text("login"),
            model: text("model"),
            effort: text("effort")
                .and_then(|it| Effort::from_id(&it))
                .unwrap_or(Effort::Low),
        }
    }

    fn write(&self) -> Value {
        json!({
            "program": self.program,
            "login": self.login,
            "model": self.model,
            "effort": self.effort.id(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub appearance: Appearance,
    pub accent: Accent,
    pub columns: Columns,
    /// The sidebar is there, if the window is wide enough.
    pub sidebar: bool,
    pub text: TextSize,
    pub message_text: TextSize,
    /// Whether images from the web show without asking. `None` if nobody chose since this file
    /// exists; the choice was with the mail before.
    pub images: Option<bool>,
    pub notices: Notices,
    pub badge: bool,
    pub suggest: Suggest,
    pub claude: HelperChoice,
    pub codex: HelperChoice,
    /// What a newer version wrote, so that going back and forth loses nothing.
    others: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            accent: Accent::Gold,
            columns: Columns::Three,
            sidebar: true,
            text: TextSize::Standard,
            message_text: TextSize::Standard,
            images: None,
            notices: Notices::All,
            badge: true,
            suggest: Suggest::Off,
            claude: HelperChoice::default(),
            codex: HelperChoice::default(),
            others: Map::new(),
        }
    }
}

impl Settings {
    /// Anything that makes no sense is as good as not there.
    fn read(text: &str) -> Self {
        let Ok(Value::Object(mut found)) = serde_json::from_str(text) else {
            return Self::default();
        };
        fn choice<T: Choice>(found: &mut Map<String, Value>, name: &str, usual: T) -> T {
            let value = found.remove(name);
            let id = value.as_ref().and_then(Value::as_str);
            id.and_then(T::from_id).unwrap_or(usual)
        }
        let usual = Self::default();
        Self {
            appearance: choice(&mut found, "appearance", usual.appearance),
            accent: choice(&mut found, "accent", usual.accent),
            columns: choice(&mut found, "columns", usual.columns),
            sidebar: found
                .remove("sidebar")
                .and_then(|it| it.as_bool())
                .unwrap_or(usual.sidebar),
            text: choice(&mut found, "text_size", usual.text),
            message_text: choice(&mut found, "message_text_size", usual.message_text),
            images: found.remove("web_images").and_then(|it| it.as_bool()),
            notices: choice(&mut found, "notifications", usual.notices),
            badge: found
                .remove("dock_badge")
                .and_then(|it| it.as_bool())
                .unwrap_or(usual.badge),
            suggest: choice(&mut found, "suggest_replies", usual.suggest),
            claude: HelperChoice::read(found.remove("claude")),
            codex: HelperChoice::read(found.remove("codex")),
            others: found,
        }
    }

    fn write(&self) -> String {
        let mut all = self.others.clone();
        all.insert("appearance".into(), self.appearance.id().into());
        all.insert("accent".into(), self.accent.id().into());
        all.insert("columns".into(), self.columns.id().into());
        all.insert("sidebar".into(), self.sidebar.into());
        all.insert("text_size".into(), self.text.id().into());
        all.insert("message_text_size".into(), self.message_text.id().into());
        if let Some(images) = self.images {
            all.insert("web_images".into(), images.into());
        }
        all.insert("notifications".into(), self.notices.id().into());
        all.insert("dock_badge".into(), self.badge.into());
        all.insert("suggest_replies".into(), self.suggest.id().into());
        all.insert("claude".into(), self.claude.write());
        all.insert("codex".into(), self.codex.write());
        format!("{:#}\n", json!(all))
    }

    /// As they are in the file, for `report`.
    #[cfg(feature = "driver")]
    pub fn written(&self) -> Value {
        serde_json::from_str(&self.write()).unwrap_or_default()
    }

    pub fn helper(&self, helper: Helper) -> &HelperChoice {
        match helper {
            Helper::Claude => &self.claude,
            Helper::Codex => &self.codex,
        }
    }

    pub fn helper_mut(&mut self, helper: Helper) -> &mut HelperChoice {
        match helper {
            Helper::Claude => &mut self.claude,
            Helper::Codex => &mut self.codex,
        }
    }

    fn load(file: &Path) -> Self {
        Self::read(&std::fs::read_to_string(file).unwrap_or_default())
    }

    /// Through another file, so that a full disk does not cost the old settings.
    fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = file.with_extension("new");
        let mut writer = std::fs::File::create(&new)?;
        writer.write_all(self.write().as_bytes())?;
        writer.sync_all()?;
        std::fs::rename(new, file)
    }
}

struct Kept(Settings);

impl Global for Kept {}

fn file() -> PathBuf {
    folder().join("settings.json")
}

/// Reads them. `MAIL_APPEARANCE=light` or `dark` counts more than the file, until somebody chooses.
pub fn start(cx: &mut App) {
    let mut settings = Settings::load(&file());
    let forced = std::env::var("MAIL_APPEARANCE").ok();
    if let Some(forced) = forced.and_then(|it| Appearance::from_id(&it)) {
        settings.appearance = forced;
    }
    cx.set_global(Kept(settings));
}

pub fn get(cx: &App) -> &Settings {
    &cx.global::<Kept>().0
}

pub fn change(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let settings = &mut cx.global_mut::<Kept>().0;
    change(settings);
    // If this fails the choice lasts until the app closes.
    if settings.save(&file()).is_err() {
        crate::log::note("The settings could not be saved");
    }
}

/// Where the mail is, and with it the settings and the log. Tests have a folder of their own: the one
/// of `MAIL_FAKE_DATABASE`, or a new one for the sample mail.
pub fn folder() -> PathBuf {
    if cfg!(debug_assertions)
        && let Some(database) = std::env::var_os("MAIL_FAKE_DATABASE")
        && let Some(folder) = Path::new(&database).parent()
    {
        return folder.into();
    }
    if crate::mailbox::is_demo() {
        return std::env::temp_dir().join(format!("lens-demo-{}", std::process::id()));
    }
    let folder = if cfg!(target_os = "macos") {
        "Library/Application Support/mail-client"
    } else {
        ".local/share/mail-client"
    };
    std::env::home_dir().unwrap_or_default().join(folder)
}

#[cfg(test)]
mod tests {
    use super::{
        Accent, Appearance, Choice, Columns, Effort, HelperChoice, Notices, Settings, Suggest,
        TextSize,
    };

    #[test]
    fn come_back_as_they_were() {
        let folder = std::env::temp_dir().join(format!("lens-settings-{}", std::process::id()));
        let file = folder.join("deeper/settings.json");
        assert_eq!(Settings::load(&file), Settings::default());
        let chosen = Settings {
            appearance: Appearance::Dark,
            accent: Accent::Blue,
            columns: Columns::Three,
            sidebar: false,
            text: TextSize::Largest,
            message_text: TextSize::Small,
            images: Some(false),
            notices: Notices::Primary,
            badge: false,
            suggest: Suggest::Codex,
            codex: HelperChoice {
                login: Some("/x/.codex-home".into()),
                effort: Effort::High,
                ..HelperChoice::default()
            },
            ..Settings::default()
        };
        chosen.save(&file).unwrap();
        assert_eq!(Settings::load(&file), chosen);
        // Only the file itself is left.
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn nonsense_costs_only_itself() {
        for broken in ["", "{", "[]", "null", "\u{0}"] {
            assert_eq!(Settings::read(broken), Settings::default());
        }
        let read = Settings::read(
            r#"{"appearance": "sepia", "text_size": 12, "dock_badge": "no", "web_images": 1,
                "suggest_replies": true, "claude": [], "codex": {"login": 1, "model": "one"},
                "notifications": "off", "signature": "Bo"}"#,
        );
        assert_eq!(read.appearance, Appearance::System);
        assert_eq!(read.text, TextSize::Standard);
        assert_eq!((read.badge, read.images), (true, None));
        assert_eq!(read.notices, Notices::Off);
        assert_eq!((read.suggest, &read.codex.login), (Suggest::Off, &None));
        assert_eq!(read.codex.model.as_deref(), Some("one"));
        // From a version that knows more.
        assert!(read.write().contains(r#""signature": "Bo""#));
    }

    #[test]
    fn every_value_has_its_own_names() {
        fn check<T: Choice>() {
            for (at, (value, id, _)) in T::ALL.iter().enumerate() {
                assert_eq!(value.place(), at);
                assert!(T::from_id(id) == Some(*value));
            }
        }
        check::<Appearance>();
        check::<Accent>();
        check::<Columns>();
        check::<TextSize>();
        check::<Notices>();
        check::<Suggest>();
        check::<Effort>();
    }
}
