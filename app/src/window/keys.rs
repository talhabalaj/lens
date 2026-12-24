//! The list of all keys. It is made from the list of commands and from the key bindings themselves,
//! so a key that works is always on it.

use gpui_kit::{KeyContext, Keymap, Keystroke, OperatingSystem, SharedString};

use crate::{
    brief,
    command::{Choice, Entry},
    files,
};

/// Keys without a command of their own.
const OTHERS: &[(&str, &str, &str)] = &[
    (
        "Go to",
        "First conversation, or the top of the message",
        "Home",
    ),
    (
        "Go to",
        "Last conversation, or the end of the message",
        "End",
    ),
    ("This message", "Select, in the list", "Space"),
    ("App", "Close the window", "⌘W"),
    ("App", "Quit", "⌘Q"),
    ("App", "Hide Lens", "⌘H"),
    ("App", "Hide the other apps", "⌥⌘H"),
    ("App", "Minimize the window", "⌘M"),
    ("App", "Full screen", "⌃⌘F"),
];
/// Keys that work while something else has the keyboard.
const ELSEWHERE: &[(&str, &str, &str)] = &[
    ("While searching", "Open the first result", "Enter"),
    ("While searching", "Go to the results", "Down"),
    (
        "While searching",
        "Ask Claude or Codex what you mean",
        "Tab",
    ),
    ("While searching", "Leave the search", "Esc"),
    ("While writing", "Use the suggested reply", "Tab"),
    ("While writing", "Another suggestion", "Down"),
    ("While writing", "Send", "⌘ Enter"),
    ("While writing", "Attach a file", "⌘U"),
    ("While writing", "Remove the last file", "⇧⌘U"),
    ("While writing", "Show Cc and Bcc", "⇧⌘B"),
    ("While writing", "Switch the sender", "⇧⌘F"),
    ("While writing", "Throw the draft away", "⇧⌘ Delete"),
    ("While writing", "Save the draft and close", "Esc"),
    ("In settings", "Next setting", "Down"),
    ("In settings", "Previous setting", "Up"),
    ("In settings", "Next value", "Right"),
    ("In settings", "Previous value", "Left"),
    ("In settings", "Change, or press the button", "Enter"),
];
const FILES: &str = "Attached files";
const BRIEF: &str = "In a summary";

/// Adds to the commands what else has a key.
pub fn all(commands: Vec<Entry>, keymap: &Keymap) -> Vec<Entry> {
    let entry = |group, name: &str, shortcut: SharedString| Entry {
        group,
        name: name.into(),
        shortcut,
        checked: false,
        note: String::new(),
        choice: Choice::Nothing,
    };
    let mut entries = commands;
    for &(group, name, key) in OTHERS {
        entries.push(entry(group, name, key.into()));
    }
    for (key, name) in unlisted(&entries, keymap) {
        entries.push(entry("App", &name, key));
    }
    for &(key, name) in files::KEYS {
        entries.push(entry(FILES, name, key.into()));
    }
    entries.push(entry(FILES, "Save in another folder", "⇧⌘S".into()));
    for &(key, name) in brief::KEYS {
        entries.push(entry(BRIEF, name, key.into()));
    }
    for &(group, name, key) in ELSEWHERE {
        entries.push(entry(group, name, key.into()));
    }
    // Each group in one piece, in the order in which they began.
    let mut groups: Vec<&str> = vec![];
    for entry in &entries {
        if !groups.contains(&entry.group) {
            groups.push(entry.group);
        }
    }
    entries.sort_by_key(|entry| groups.iter().position(|it| *it == entry.group));
    entries
}

/// Keys that work in the list of mail and that nobody described, by the name of what they do. So a new
/// one shows up here even if it was forgotten above.
fn unlisted(entries: &[Entry], keymap: &Keymap) -> Vec<(SharedString, String)> {
    let mut place = KeyContext::default();
    place.add("Mail");
    let place = [place];
    let mut found: Vec<(SharedString, String)> = vec![];
    for binding in keymap.bindings() {
        let action = binding.action().name();
        let is_ours = ["mail::", "menu_bar::"]
            .iter()
            .any(|it| action.starts_with(it));
        let works = binding.predicate().is_none_or(|it| it.eval(&place));
        if !is_ours || !works {
            continue;
        }
        let keys = binding.keystrokes().iter().map(|key| shown(key.inner()));
        let keys: SharedString = keys.collect::<Vec<_>>().join(" then ").into();
        let known =
            entries.iter().any(|it| it.shortcut == keys) || found.iter().any(|it| it.0 == keys);
        if !known {
            found.push((keys, words(action)));
        }
    }
    found
}

/// A key the way the window writes it, such as "⇧⌘S".
fn shown(key: &Keystroke) -> String {
    let with = &key.modifiers;
    let mut shown = String::new();
    // In the order of Apple's menus.
    for (is_held, sign) in [
        (with.control, '⌃'),
        (with.alt, '⌥'),
        (with.shift, '⇧'),
        (with.platform, '⌘'),
    ] {
        if is_held {
            shown.push(sign);
        }
    }
    // A sign and a word would run together.
    if !shown.is_empty() && key.key.chars().count() > 1 {
        shown.push(' ');
    }
    match key.key.as_str() {
        "escape" => shown.push_str("Esc"),
        name => {
            let mut letters = name.chars();
            shown.extend(letters.next().map(|it| it.to_ascii_uppercase()));
            shown.extend(letters);
        }
    }
    shown
}

/// The same as Apple's menus show it, with a sign in place of a name.
pub fn sign(written: &str) -> SharedString {
    if let Some((one, other)) = written.split_once(' ')
        && other.chars().count() > 1
    {
        return format!("{} {}", sign(one), sign(other)).into();
    }
    let start = written.trim_end_matches(|it: char| it.is_alphanumeric());
    let name = written.strip_prefix(start).unwrap_or_default();
    let sign = match name {
        "Enter" => "↩",
        "Tab" => "⇥",
        "Delete" => "⌫",
        "Esc" => "esc",
        "Space" => "space",
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        _ => return written.to_owned().into(),
    };
    format!("{}{sign}", start.trim_end()).into()
}

/// The key that `shown` writes like this, to press it for a click. `None` for two at once.
pub fn pressed(written: &str) -> Option<Keystroke> {
    let mut key = String::new();
    let mut rest = written;
    while let Some(sign) = rest.chars().next() {
        key += match sign {
            '⌃' => "ctrl-",
            '⌥' => "alt-",
            '⇧' => "shift-",
            '⌘' => "cmd-",
            _ => break,
        };
        rest = rest.strip_prefix(sign).unwrap_or_default();
    }
    key += &match rest.trim_start() {
        "Esc" => "escape".to_owned(),
        "Delete" => "backspace".to_owned(),
        name if name.contains(' ') => return None,
        name => name.to_lowercase(),
    };
    Keystroke::parse_with_os(&key, OperatingSystem::Mac).ok()
}

/// "`mail::SelectNext`" as "Select next".
fn words(action: &str) -> String {
    let name = action.rsplit("::").next().unwrap_or(action);
    let mut words = String::new();
    for letter in name.chars() {
        if letter.is_uppercase() && !words.is_empty() {
            words.push(' ');
            words.push(letter.to_ascii_lowercase());
        } else {
            words.push(letter);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use gpui_kit::{KeyBinding, Keymap, Keystroke};

    use super::{all, pressed, shown};
    use crate::{
        OverlayNext, Quit, SelectNext, Star,
        command::{Choice, Command, Entry},
    };

    fn entry(group: &'static str, name: &str, key: &str) -> Entry {
        Entry {
            group,
            name: name.into(),
            shortcut: key.to_owned().into(),
            checked: false,
            note: String::new(),
            choice: Choice::Run(Command::Star),
        }
    }

    #[test]
    fn a_forgotten_key_is_on_the_list() {
        let keymap = Keymap::new(vec![
            KeyBinding::new("s", Star, Some("Mail")),
            KeyBinding::new("j", SelectNext, Some("Mail")),
            KeyBinding::new("g i", SelectNext, Some("Mail")),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("x", OverlayNext, Some("MailOverlay > Input")),
        ]);
        let commands = vec![
            entry("This message", "Star", "S"),
            entry("Go to", "Search", "/"),
            entry("This message", "Undo", "Z"),
        ];
        let entries = all(commands, &keymap);
        let with = |key: &str| -> Vec<_> {
            let found = entries.iter().filter(|it| it.shortcut == *key);
            found.map(|it| it.name.as_str()).collect()
        };
        assert_eq!(with("S"), ["Star"]);
        assert_eq!(with("J"), ["Select next"]);
        assert_eq!(with("G then I"), ["Select next"]);
        assert_eq!(with("⌘Q"), ["Quit"]);
        // It means something in another place only.
        assert!(with("X").is_empty());
        // No group begins twice.
        let mut groups: Vec<_> = entries.iter().map(|it| it.group).collect();
        groups.dedup();
        let count = groups.len();
        groups.sort_unstable();
        groups.dedup();
        assert_eq!(groups.len(), count);
    }

    #[test]
    fn keys_are_written_as_in_the_window() {
        for (key, wanted) in [
            ("shift-i", "⇧I"),
            ("cmd-shift-s", "⇧⌘S"),
            ("escape", "Esc"),
            ("shift-space", "⇧ Space"),
            ("cmd-,", "⌘,"),
            ("#", "#"),
        ] {
            let key = Keystroke::parse(key).unwrap();
            assert_eq!(shown(&key), wanted);
            assert_eq!(pressed(wanted), Some(key));
        }
        assert_eq!(pressed("Up Down"), None);
        assert_eq!(
            pressed("⇧⌘ Delete"),
            Keystroke::parse("cmd-shift-backspace").ok()
        );
    }
}
