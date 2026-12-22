//! The line as an input: every command with Cmd+K, every key with ?, and labels with L.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Act, Place, Status};

use crate::{
    Mail, compose,
    files::{self, Act as FileAct},
    keys,
    lens::{bold, checkbox, key_column},
    mailbox::{Attached, Message},
    places::{GOALS, Goal},
    selection::conversations,
    settings_view::Item,
    theme::{Colors, Layout, Look, Typeset as _, px},
    tokens::{size, text},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Command {
    Open,
    Back,
    Next,
    Previous,
    ScrollDown,
    ScrollUp,
    /// Shows all messages of a conversation in full, or only the newest.
    Unfold,
    /// Scrolls, and moves between the messages of a conversation.
    Down,
    Up,
    TogglePart,
    /// Shows the images of this message that are on the web.
    Images,
    /// Shows them in all messages from now on, or no longer.
    AlwaysImages,
    /// Puts letters on the links, to open one from the keyboard.
    Links,
    /// The attached files.
    Files,
    Done,
    Trash,
    Spam,
    Star,
    Unread,
    Label,
    /// Out of the inbox, with all replies to come. Or no longer.
    Mute,
    /// Lists what is muted.
    Muted,
    /// Tells the sender to stop.
    Unsubscribe,
    /// The conversation on the line, or no longer.
    Select,
    /// Moves, and selects on the way.
    SelectDown,
    SelectUp,
    SelectAll,
    /// Everything from this sender in this list.
    SelectSender,
    /// Waits for the letter of a place.
    Go,
    To(Goal),
    /// Every command, as Cmd+K shows.
    More,
    Search,
    Undo,
    Split(usize),
    NextSplit,
    PreviousSplit,
    Sync,
    SignIn,
    SignOut,
    Notifications,
    /// What works where, with every key.
    Keys,
    Settings,
    Log,
    /// Everything about mail that the user writes.
    Write(compose::Act),
}

impl Command {
    pub fn changes_mail(self) -> bool {
        matches!(
            self,
            Self::Done
                | Self::Trash
                | Self::Spam
                | Self::Star
                | Self::Unread
                | Self::Label
                | Self::Mute
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Commands,
    /// The same list, with what only works elsewhere.
    Keys,
    Labels,
    /// The labels again, to see their mail.
    Places,
    Files,
    /// Has no words to type. The line shows the setting instead.
    Settings,
}

pub struct Overlay {
    pub kind: Kind,
    pub input: Entity<InputState>,
    pub highlighted: usize,
    /// Signing out from the settings waits for a second yes.
    pub asked: bool,
    pub scroll: ScrollHandle,
    /// All there are, and the conversation they are for.
    labels: Vec<SharedString>,
    conversation: Option<SharedString>,
    /// They are for the selection instead.
    for_selection: bool,
    /// One was put on or taken off.
    labeled: bool,
    _typing: Subscription,
}

#[derive(Clone)]
pub enum Choice {
    Run(Command),
    /// A key that belongs to another place than the list of mail.
    Nothing,
    Setting(Item),
    ToggleLabel(SharedString),
    CreateLabel(SharedString),
    ShowLabel(SharedString),
    /// Looks at a file, by its place among those of the conversation.
    File(usize),
}

pub struct Entry {
    pub group: &'static str,
    pub name: String,
    pub shortcut: SharedString,
    pub checked: bool,
    /// Has something to say about whether it is checked.
    pub note: String,
    pub choice: Choice,
}

const COMMAND_KEYS: &[(&str, &str)] = &[
    ("Enter", "Run"),
    ("Up", "Previous"),
    ("Down", "Next"),
    ("Esc", "Close"),
];
const PLACE_KEYS: &[(&str, &str)] = &[
    ("Enter", "Show"),
    ("Up", "Previous"),
    ("Down", "Next"),
    ("Esc", "Close"),
];
const LABEL_KEYS: &[(&str, &str)] = &[
    ("Enter", "Toggle"),
    ("Up", "Previous"),
    ("Down", "Next"),
    ("Esc", "Close"),
];

impl Mail {
    /// The entries that match what is typed, and how many there are in all.
    fn entries(&self, overlay: &Overlay, cx: &App) -> (Vec<Entry>, usize) {
        let mut entries = match overlay.kind {
            Kind::Labels => self.label_entries(overlay),
            Kind::Commands => self.command_entries(false),
            Kind::Keys => keys::all(self.command_entries(true), &cx.key_bindings().borrow()),
            Kind::Places => overlay.labels.iter().map(place_entry).collect(),
            Kind::Files => self.file_entries(),
            Kind::Settings => self.setting_entries(cx),
        };
        let count = entries.len();
        let query = overlay.query(cx);
        let is_typed = |entry: &Entry| entry.name.to_lowercase() == query;
        let is_new = overlay.kind == Kind::Labels && !query.is_empty();
        let is_new = is_new && !entries.iter().any(is_typed);
        let by_key = overlay.kind == Kind::Keys;
        entries.retain(|entry| {
            // "go to sent" finds it too.
            let name = format!("{} {}", entry.group, entry.name);
            name.to_lowercase().contains(&query)
                || by_key && entry.shortcut.to_lowercase().starts_with(&query)
        });
        if is_new {
            let name = overlay.input.read(cx).value().trim().to_owned();
            entries.push(Entry {
                group: "",
                name: format!("Create “{name}”"),
                shortcut: "".into(),
                checked: false,
                note: String::new(),
                choice: Choice::CreateLabel(name.into()),
            });
        }
        (entries, count)
    }

    fn file_entries(&self) -> Vec<Entry> {
        let files = self.files.list().iter().enumerate();
        let entry = |(ix, attached): (usize, &Attached)| Entry {
            group: "",
            name: attached.file.name.clone(),
            shortcut: "".into(),
            checked: false,
            note: String::new(),
            choice: Choice::File(ix),
        };
        files.map(entry).collect()
    }

    /// The files that match what is typed.
    pub fn shown_files(&self, cx: &App) -> Vec<usize> {
        let overlay = self.overlay.as_ref().filter(|it| it.kind == Kind::Files);
        let entries = overlay.map(|overlay| self.entries(overlay, cx).0);
        let place = |entry: Entry| match entry.choice {
            Choice::File(ix) => Some(ix),
            _ => None,
        };
        entries.into_iter().flatten().filter_map(place).collect()
    }

    pub fn highlighted_file(&self, cx: &App) -> Option<usize> {
        let highlighted = self.overlay.as_ref()?.highlighted;
        self.shown_files(cx).get(highlighted).copied()
    }

    pub fn highlight(&mut self, position: usize) {
        if let Some(overlay) = &mut self.overlay {
            overlay.highlighted = position;
        }
    }

    /// Gives the keyboard back to what is typed in the overlay.
    pub fn focus_overlay(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(overlay) = &self.overlay {
            overlay
                .input
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn label_entries(&self, overlay: &Overlay) -> Vec<Entry> {
        let (applied, count) = self.applied_labels();
        let mut names = overlay.labels.clone();
        // One that was just made may not be on the list yet.
        let mut others: Vec<_> = applied.keys().filter(|it| !names.contains(it)).collect();
        others.sort();
        names.extend(others.into_iter().cloned());
        let entry = |label: SharedString| {
            let having = applied.get(&label).copied().unwrap_or_default();
            Entry {
                group: "",
                name: label.to_string(),
                shortcut: "".into(),
                checked: having > 0 && having == count,
                note: match having {
                    0 => String::new(),
                    having if having == count => "applied".into(),
                    having => format!("on {having} of {count}"),
                },
                choice: Choice::ToggleLabel(label),
            }
        };
        names.into_iter().map(entry).collect()
    }

    /// How many of the conversations that a label would go on have which already, and how many
    /// conversations that is.
    fn applied_labels(&self) -> (HashMap<SharedString, usize>, usize) {
        let targets: HashSet<_> = self.targets().into_iter().collect();
        let messages = self.messages.iter().filter(|it| targets.contains(&it.key));
        let mut applied = HashMap::new();
        for label in messages.flat_map(|it| &it.labels) {
            *applied.entry(label.clone()).or_default() += 1;
        }
        (applied, targets.len())
    }

    /// What can be done now, or with `all` everything that has a key. The list of keys is made from
    /// this too, so a command that is only offered at times needs `all ||` in its condition.
    fn command_entries(&self, all: bool) -> Vec<Entry> {
        let mut entries = vec![];
        let mut add = |group, name: &str, shortcut: &'static str, command: Command| {
            let can = self.can_act() || !command.changes_mail();
            if if all { !shortcut.is_empty() } else { can } {
                entries.push(Entry {
                    group,
                    name: name.into(),
                    shortcut: shortcut.into(),
                    checked: false,
                    note: String::new(),
                    choice: Choice::Run(command),
                });
            }
        };
        let writing = self.writing_commands(all);
        let (answers, rest): (Vec<_>, _) = writing
            .into_iter()
            .partition(|(group, ..)| *group == "This message");
        let current = self.current().map(|ix| &self.messages[ix]);
        if all || current.is_some() {
            let is = |what: &dyn Fn(&Message) -> bool| !all && current.is_some_and(what);
            let this = "This message";
            if all {
                add(this, "Open", "Enter", Command::Open);
            }
            if all || self.reading {
                add(this, "Back to the list", "Esc", Command::Back);
                add(this, "Scroll down", "Space", Command::ScrollDown);
                add(this, "Scroll up", "Shift Space", Command::ScrollUp);
                add(this, "Open a link", "V", Command::Links);
                if all || self.hides_images() {
                    add(this, "Download images", "I", Command::Images);
                }
                if all || is(&Message::is_conversation) {
                    let this = "This conversation";
                    add(this, "Next message", "Down", Command::Down);
                    add(this, "Previous message", "Up", Command::Up);
                    add(this, "Fold or unfold", "Enter", Command::TogglePart);
                    add(this, "Unfold all", "O", Command::Unfold);
                }
            } else {
                add(this, "Open", "Enter", Command::Open);
            }
            if all || !self.files.list().is_empty() {
                add(this, "Attached files", "D", Command::Files);
            }
            for (group, name, key, act) in &answers {
                add(group, name, key, Command::Write(*act));
            }
            if all || !self.reading && self.can_act() {
                let name = match is(&|it| self.selection.has(&it.key)) {
                    true => "Take out of the selection",
                    false => "Select",
                };
                add(this, name, "X", Command::Select);
            }
            // Of several, the ones to change are those without it.
            let targets: HashSet<_> = self.targets().into_iter().collect();
            let targets = self.messages.iter().filter(|it| targets.contains(&it.key));
            let (mut starred, mut unread, mut muted) = (true, false, true);
            for target in targets {
                starred &= target.starred;
                unread |= target.unread;
                muted &= target.muted;
            }
            if all || self.can_act() {
                add(this, "Unsubscribe", "Cmd U", Command::Unsubscribe);
            }
            let this = match !all && self.acts_on_selection() {
                true => "All selected",
                false => this,
            };
            let done = if all { "Done" } else { self.done_name() };
            add(this, done, "E", Command::Done);
            let star = match starred {
                _ if all => "Star, or remove the star",
                true => "Remove the star",
                false => "Star",
            };
            add(this, star, "S", Command::Star);
            let unread = match unread {
                _ if all => "Mark as unread, or as read",
                true => "Mark as read",
                false => "Mark as unread",
            };
            add(this, unread, "U", Command::Unread);
            add(this, "Label", "L", Command::Label);
            if all || self.elsewhere() != Some(&Place::Trash) {
                add(this, "Move to the trash", "#", Command::Trash);
            }
            if all || self.elsewhere() != Some(&Place::Spam) {
                add(this, "Mark as spam", "!", Command::Spam);
            }
            let mute = match !all && muted {
                true => "Unmute",
                false => "Mute: keep replies out of the inbox while Lens runs",
            };
            add(this, mute, "M", Command::Mute);
            if all || self.last.is_some() {
                add(this, "Undo the last change", "Z", Command::Undo);
            }
            if all || !self.reading && self.can_act() {
                let select = "Select";
                add(select, "All in this list", "Cmd A", Command::SelectAll);
                let sender = "All from this sender in this list";
                add(select, sender, "Shift X", Command::SelectSender);
                add(select, "And go down", "Shift J", Command::SelectDown);
                add(select, "And go up", "Shift K", Command::SelectUp);
            }
            add("Go to", "Next conversation", "J", Command::Next);
            add("Go to", "Previous conversation", "K", Command::Previous);
        }
        if self.can_take_back() {
            let key = if self.last.is_none() { "Z" } else { "" };
            let back = Command::Write(compose::Act::TakeBack);
            add("Write", "Undo sending or throwing away", key, back);
        }
        for (group, name, key, act) in &rest {
            add(group, name, key, Command::Write(*act));
        }
        add("Go to", "Search", "/", Command::Search);
        add("Go to", "Muted conversations", "", Command::Muted);
        add("Go to", "Next split", "Tab", Command::NextSplit);
        add(
            "Go to",
            "Previous split",
            "Shift Tab",
            Command::PreviousSplit,
        );
        if self.mailbox.has_mail() {
            for (_, keys, name, goal) in GOALS {
                add("Go to", name, keys, Command::To(*goal));
            }
        }
        for (ix, name) in self.mailbox.splits().iter().enumerate() {
            if ix != self.split || self.is_away() {
                add("Go to", name, "", Command::Split(ix));
            }
        }
        let images = match self.always_images {
            _ if all => "Always download images, or ask",
            true => "Ask before downloading images",
            false => "Always download images",
        };
        add("App", images, "Shift I", Command::AlwaysImages);
        match self.mailbox.status() {
            _ if all => {
                add("App", "Sign in with Google", "Cmd I", Command::SignIn);
                add("App", "Refresh mail", "Cmd R", Command::Sync);
            }
            None => {}
            Some(Status::SignedOut { .. } | Status::WaitingForBrowser) => {
                add("App", "Sign in with Google", "Cmd I", Command::SignIn)
            }
            Some(_) => {
                add("App", "Refresh mail", "Cmd R", Command::Sync);
                add(
                    "App",
                    "Sign out and delete the mail on this Mac",
                    "",
                    Command::SignOut,
                );
            }
        }
        if self.notifications_off {
            add("App", "Turn on notifications", "", Command::Notifications);
        }
        if all {
            add("App", "All commands", "Cmd K", Command::More);
        }
        add("App", "All keys", "?", Command::Keys);
        add("App", "Settings", "Cmd ,", Command::Settings);
        add("App", "Show the log", "", Command::Log);
        entries
    }

    pub fn open_overlay(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let none = self.current().is_none();
        if kind == Kind::Labels && none
            || kind == Kind::Files && (none || self.files.list().is_empty())
        {
            return;
        }
        let placeholder = match kind {
            Kind::Commands => "Type a command",
            Kind::Keys => "Find a key",
            Kind::Settings => "",
            Kind::Labels => "Type to find or create",
            Kind::Places => "Type to find a label",
            Kind::Files => "Type to filter",
        };
        if matches!(kind, Kind::Labels | Kind::Places) {
            self.mailbox.refresh_labels();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        match kind {
            Kind::Settings => self.focus.focus(window, cx),
            _ => input.update(cx, |input, cx| input.focus(window, cx)),
        }
        let typing = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(overlay) = &mut this.overlay {
                    overlay.highlighted = 0;
                    overlay.scroll.scroll_to_item(0);
                }
                cx.notify();
            }
        });
        self.overlay = Some(Overlay {
            kind,
            input,
            highlighted: 0,
            asked: false,
            scroll: ScrollHandle::new(),
            labels: self.mailbox.labels(),
            conversation: self.current().map(|ix| self.messages[ix].key.clone()),
            for_selection: self.acts_on_selection(),
            labeled: false,
            _typing: typing,
        });
        cx.notify();
    }

    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files.stop_asking();
        self.close_compose(window, cx);
        if let Some(overlay) = self.overlay.take() {
            // Several labels can go on, but after that the selection ends like with any change.
            if overlay.for_selection && overlay.labeled {
                self.selection.clear();
            }
            if !self.focus_search(window, cx) {
                self.focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    pub fn move_highlight(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(overlay) = &self.overlay else { return };
        let count = self.entries(overlay, cx).0.len();
        if let Some(overlay) = self.overlay.as_mut().filter(|_| count > 0) {
            let step = if forward { 1 } else { count - 1 };
            overlay.asked = false;
            overlay.highlighted = (overlay.highlighted + step) % count;
            overlay.scroll.scroll_to_item(overlay.highlighted);
        }
        cx.notify();
    }

    pub fn choose(&mut self, position: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = &self.overlay else { return };
        let position = position.unwrap_or(overlay.highlighted);
        let entries = self.entries(overlay, cx).0;
        let Some(choice) = entries.get(position).map(|entry| entry.choice.clone()) else {
            return;
        };
        match choice {
            Choice::Run(command) => {
                self.close_overlay(window, cx);
                self.run(command, window, cx)
            }
            Choice::Nothing => {}
            Choice::Setting(item) => self.next_value(item, true, window, cx),
            Choice::File(ix) => self.act_on_file(ix, FileAct::Look, window, cx),
            Choice::ShowLabel(name) => {
                self.close_overlay(window, cx);
                self.go_to(Place::Label(name.to_string()), cx)
            }
            // The conversation left while the labels were open, such as archived elsewhere.
            _ if overlay.for_selection != self.acts_on_selection()
                || !overlay.for_selection
                    && overlay.conversation
                        != self.current().map(|ix| self.messages[ix].key.clone()) =>
            {
                self.close_overlay(window, cx)
            }
            // Stays open, for messages that need more than one.
            Choice::ToggleLabel(name) => {
                let (applied, count) = self.applied_labels();
                let on = applied.get(&name) != Some(&count);
                let labeled = overlay.conversation.clone();
                self.set_label(name, on, cx);
                // It left the list of that label, and the next one has other labels.
                if labeled != self.current().map(|ix| self.messages[ix].key.clone()) {
                    self.close_overlay(window, cx);
                }
            }
            Choice::CreateLabel(name) => {
                let input = overlay.input.clone();
                self.set_label(name, true, cx);
                // Shows all labels again, with the new one among them.
                input.update(cx, |input, cx| input.set_value("", window, cx));
                if let Some(overlay) = &mut self.overlay {
                    overlay.highlighted = 0;
                }
            }
        }
    }

    fn set_label(&mut self, name: SharedString, on: bool, cx: &mut Context<Self>) {
        // The undo key needs room beside it, and Gmail allows long names.
        let short = match name.char_indices().nth(24) {
            Some((at, _)) => format!("{}…", name[..at].trim_end()),
            None => name.to_string(),
        };
        let summary = match on {
            true => format!("Labeled {short}"),
            false => format!("Removed {short}"),
        };
        let name = name.to_string();
        self.change(self.targets(), Act::Label { name, on }, summary.into(), cx);
        if let Some(overlay) = &mut self.overlay {
            overlay.labeled = true;
        }
        self.refresh_label_list();
    }

    /// The labels may have changed while they are shown.
    pub fn refresh_label_list(&mut self) {
        if let Some(overlay) = &mut self.overlay {
            overlay.labels = self.mailbox.labels();
        }
    }

    pub fn overlay_hints(&self, cx: &App) -> Option<&'static [(&'static str, &'static str)]> {
        if self.unsubscribing.is_asking() {
            return Some(&[("Y", "Yes"), ("Esc", "No")]);
        }
        Some(match self.overlay.as_ref()?.kind {
            Kind::Commands | Kind::Keys => COMMAND_KEYS,
            Kind::Settings => self.setting_keys(cx),
            Kind::Labels => LABEL_KEYS,
            Kind::Places => PLACE_KEYS,
            Kind::Files if self.files.is_asking() => &[("Y", "Open"), ("Esc", "Don't")],
            Kind::Files => files::KEYS,
        })
    }

    /// The line while a command is typed. Choosing labels leaves the message on it.
    pub fn render_command_line(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let overlay = self.overlay.as_ref()?;
        if overlay.kind == Kind::Settings {
            return self.render_setting(look, cx);
        }
        let (title, key, what, tip) = match overlay.kind {
            Kind::Commands => (
                "Command",
                "Cmd K",
                "commands",
                " Each one shows its key, so next time you can skip this.",
            ),
            Kind::Keys => ("Keys", "?", "keys", " Enter does what the key does."),
            _ => return None,
        };
        let Look { colors, layout } = look;
        let (entries, count) = self.entries(overlay, cx);
        // Whom a command is about, and which message or how many.
        let current = self.current().map(|ix| &self.messages[ix]);
        let about = current.map(|message| match self.acts_on_selection() {
            true => {
                let count = conversations(self.selection.len());
                (count.into(), SharedString::from("selected"))
            }
            false => (message.sender.clone(), message.subject.clone()),
        });
        let muted = |content: SharedString| {
            div()
                .set(text::META)
                .truncate()
                .text_color(colors.muted)
                .child(content)
        };
        let input = Input::new(&overlay.input)
            .appearance(false)
            .h(px(36.))
            .p_0()
            .set(text::COMMAND);
        let found = format!("{} of {count} {what}.", entries.len());
        let line = div().size_full().flex().pr(layout.margin());
        Some(match layout {
            Layout::Wide => line
                .pt(px(15.))
                .child(
                    div()
                        .flex_none()
                        .w(px(size::RAIL_W))
                        .pl(px(20.))
                        .child(div().set(text::SPLIT).child(title))
                        .child(muted(key.into())),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(size::SENDER_W))
                        .pl(px(20.))
                        .pr(px(16.))
                        .pt(px(4.))
                        .when_some(about, |this, (who, what)| {
                            this.child(muted("Acting on".into()))
                                .child(bold(who).truncate())
                                .child(muted(what))
                        }),
                )
                .child(
                    div().flex_1().min_w_0().pr(px(24.)).child(input).child(
                        div()
                            .mt(px(14.))
                            .text_color(colors.muted)
                            .truncate()
                            .child(format!("{found}{tip}")),
                    ),
                )
                .child(command_keys(look)),
            Layout::Medium => line
                .pt(px(13.))
                .child(
                    div()
                        .flex_none()
                        .w(px(184.))
                        .pl(px(24.))
                        .pr(px(12.))
                        .child(div().set(text::SENDER).child(title))
                        .when_some(about, |this, (who, _)| {
                            this.child(muted(format!("On {who}").into()))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr(px(16.))
                        .child(input)
                        .child(div().mt(px(14.)).text_color(colors.muted).child(found)),
                )
                .child(command_keys(look)),
            Layout::Narrow => line
                .flex_col()
                .pt(px(12.))
                .pl(px(24.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .child(div().set(text::SENDER).child(title))
                        .child(muted(key.into())),
                )
                .child(div().mt(px(8.)).child(input))
                .child(
                    div()
                        .mt(px(8.))
                        .text_color(colors.muted)
                        .when_some(about, |this, (who, _)| {
                            this.child(div().truncate().child(format!("Acting on {who}.")))
                        })
                        .child(found),
                ),
        })
    }

    /// What can be chosen, in place of the rows below the line.
    pub fn render_results(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overlay = self.overlay.as_ref()?;
        if overlay.kind == Kind::Files {
            return self.render_files(look, cx);
        }
        if overlay.kind == Kind::Settings {
            return Some(self.render_settings(look, cx));
        }
        let Look { colors, layout } = look;
        let (entries, count) = self.entries(overlay, cx);
        let query = overlay.query(cx);
        let empty = entries.is_empty();
        let mut group = "";
        let rows: Vec<_> = entries
            .into_iter()
            .enumerate()
            .map(|(ix, entry)| {
                let first = std::mem::replace(&mut group, entry.group) != entry.group;
                let row = div()
                    .id(("choice", ix))
                    .flex_none()
                    .h(px(size::ROW_H))
                    .pr(layout.margin())
                    .flex()
                    .items_center()
                    // Always there, so that nothing shifts when the highlight moves.
                    .border_2()
                    .border_color(transparent_black())
                    .hover(move |style| style.bg(colors.hover))
                    .when(ix == overlay.highlighted, |this| {
                        this.bg(colors.raised).border_color(colors.gold)
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.choose(Some(ix), window, cx)),
                    );
                let row = named(row, &entry, ix == overlay.highlighted);
                match overlay.kind {
                    Kind::Commands | Kind::Keys => command_row(row, &entry, first, &query, look),
                    _ => label_row(row, &entry, &query, &colors),
                }
            })
            .collect();
        let list = div()
            .id("choices")
            .role(Role::ListBox)
            .aria_label(match overlay.kind {
                Kind::Commands => "Commands",
                Kind::Keys => "Keys",
                _ => "Labels",
            })
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&overlay.scroll)
            .children(rows);
        let none = empty.then(|| {
            div()
                .h(px(size::ROW_H))
                .flex()
                .items_center()
                .pl(px(match (overlay.kind, layout) {
                    (Kind::Labels | Kind::Places, _) => 20.,
                    (_, Layout::Wide) => size::SENDER_W,
                    (_, Layout::Medium) => 184.,
                    (_, Layout::Narrow) => 24.,
                }))
                .text_color(colors.muted)
                .child(match count {
                    0 if overlay.kind == Kind::Places => "You have no labels",
                    _ => "Nothing matches",
                })
        });
        if matches!(overlay.kind, Kind::Commands | Kind::Keys) {
            return Some(if let Some(none) = none {
                none.flex_1().into_any_element()
            } else {
                list.into_any_element()
            });
        }
        let filter = div()
            .flex_none()
            .h(px(size::ROW_H))
            .mr(layout.margin())
            .ml(px(20.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(colors.border)
            .child(
                div().flex_1().min_w_0().pr(px(12.)).child(
                    Input::new(&overlay.input)
                        .appearance(false)
                        .h(px(24.))
                        .p_0()
                        .set(text::ROW),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .set(text::META)
                    .text_color(colors.muted)
                    .child(match (overlay.for_selection, count) {
                        // The only place for it on a narrow window.
                        (true, _) => format!("for {}", conversations(self.selection.len())),
                        (_, 1) => "1 label".into(),
                        _ => format!("{count} labels"),
                    }),
            );
        Some(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .when(layout != Layout::Narrow, |this| {
                    let wide = layout == Layout::Wide;
                    this.child(
                        div()
                            .flex_none()
                            .w(px(if wide { size::SENDER_W - 20. } else { 164. }))
                            .pl(px(if wide { 20. } else { 24. }))
                            .pr(px(12.))
                            .pt(px(10.))
                            .child(
                                bold(match overlay.for_selection {
                                    true => {
                                        format!("Label {}", conversations(self.selection.len()))
                                    }
                                    false if overlay.kind == Kind::Places => "Go to a label".into(),
                                    false => "Label this message".into(),
                                })
                                .text_color(colors.gold),
                            )
                            .child(
                                div()
                                    .mt(px(4.))
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .text_color(colors.muted)
                                    .child(match overlay.kind {
                                        Kind::Places => "Enter shows the mail with that label.",
                                        _ => "Enter adds the label, or takes it off.",
                                    }),
                            ),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(filter)
                        .children(none)
                        .child(list),
                )
                .into_any_element(),
        )
    }
}

impl Overlay {
    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_lowercase()
    }
}

fn command_keys(look: Look) -> Div {
    key_column(COMMAND_KEYS, look, |_, row| row.into_any_element())
}

/// For VoiceOver, which reads the row that the arrows are on.
fn named(row: Stateful<Div>, entry: &Entry, highlighted: bool) -> Stateful<Div> {
    let row = row
        .role(Role::ListBoxOption)
        .aria_label(match entry.shortcut.is_empty() {
            true => entry.name.clone(),
            false => format!("{}, {}", entry.name, entry.shortcut),
        })
        .aria_selected(highlighted);
    row.when(highlighted, |this| this.aria_active_descendant())
}

fn command_row(
    row: Stateful<Div>,
    entry: &Entry,
    first: bool,
    query: &str,
    look: Look,
) -> Stateful<Div> {
    let Look { colors, layout } = look;
    let name = matched(&entry.name, query, &colors);
    let shortcut = bold(entry.shortcut.clone())
        .set(text::KEY)
        .flex_none()
        .text_color(colors.gold);
    if layout == Layout::Narrow {
        return row
            .pl(px(22.))
            .gap(px(8.))
            // With large text the group gives way, and not the name.
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.7))
                    .truncate()
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .set(text::SMALL)
                    .text_color(colors.muted)
                    .child(entry.group),
            )
            .child(shortcut.min_w(px(76.)).text_right());
    }
    let (width, start) = if layout == Layout::Wide {
        (size::SENDER_W, 20.)
    } else {
        (184., 24.)
    };
    row.child(
        div()
            .flex_none()
            // Less the row's own border.
            .w(px(width - 2.))
            .pl(px(start - 2.))
            .text_color(colors.muted)
            .when(first, |this| this.child(entry.group)),
    )
    .child(div().flex_1().min_w_0().truncate().child(name))
    .child(shortcut)
}

fn place_entry(label: &SharedString) -> Entry {
    Entry {
        group: "",
        name: label.to_string(),
        shortcut: "".into(),
        note: String::new(),
        checked: false,
        choice: Choice::ShowLabel(label.clone()),
    }
}

fn label_row(row: Stateful<Div>, entry: &Entry, query: &str, colors: &Colors) -> Stateful<Div> {
    let name = match &entry.choice {
        // In the color it will have.
        Choice::CreateLabel(name) => name.as_ref(),
        _ => &entry.name,
    };
    let is_new = matches!(entry.choice, Choice::CreateLabel(_));
    let border = match (is_new, entry.checked) {
        (true, _) => transparent_black(),
        (_, true) => colors.gold,
        (_, false) => colors.border,
    };
    let checkbox = checkbox(entry.checked, border, colors);
    row.pl(px(18.))
        .gap(px(14.))
        .when(!matches!(entry.choice, Choice::ShowLabel(_)), |this| {
            this.child(checkbox)
        })
        .child(
            div()
                .flex_none()
                .w(px(size::LABEL_BAR_W))
                .h(px(size::LABEL_BAR_H))
                .bg(colors.label(name)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(entry.checked, |this| this.font_weight(FontWeight::BOLD))
                .child(matched(&entry.name, query, colors)),
        )
        .when(!entry.note.is_empty(), |this| {
            this.child(
                div()
                    .set(text::SMALL)
                    .text_color(colors.muted)
                    .child(entry.note.clone()),
            )
        })
}

/// The name with the typed letters marked in it.
fn matched(name: &str, query: &str, colors: &Colors) -> StyledText {
    let mark = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        underline: Some(UnderlineStyle {
            thickness: px(2.),
            color: Some(colors.gold),
            wavy: false,
        }),
        ..Default::default()
    };
    // Lowercase text can be longer or shorter, but the names here are plain English.
    let found = (!query.is_empty() && name.is_ascii())
        .then(|| name.to_ascii_lowercase().find(query))
        .flatten();
    let text = StyledText::new(name.to_owned());
    match found {
        Some(at) => text.with_highlights([(at..at + query.len(), mark)]),
        None => text,
    }
}
