//! What is chosen by typing: every command with ⌘K, every key with ?, and labels with L.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Act, Place, Status};

use crate::{
    Mail, compose,
    files::{self, Act as FileAct},
    keys,
    lens::{checkbox, mark_hovered, under},
    mailbox::{Attached, Message},
    places::{GOALS, Goal},
    theme::{Colors, Look, Typeset as _, px},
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
    /// What it is about and what is in it, from the helper that the user chose.
    Brief,
    /// What the words in the search mean, from the same.
    AskSearch,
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
    /// The current conversation, or no longer.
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
    /// Every command, as ⌘K shows.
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
    Sidebar,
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

    /// Whether it is about the mail that is current or selected.
    pub fn is_about_mail(self) -> bool {
        use compose::Act;
        self.changes_mail()
            || matches!(
                self,
                Self::Open
                    | Self::Unfold
                    | Self::TogglePart
                    | Self::Images
                    | Self::Links
                    | Self::Files
                    | Self::Brief
                    | Self::Unsubscribe
                    | Self::Select
                    | Self::SelectSender
                    | Self::Write(Act::Reply | Act::ReplyAll | Act::Forward)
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
    /// Has no words to type.
    Brief,
}

pub struct Overlay {
    pub kind: Kind,
    pub input: Entity<InputState>,
    /// `None` when there is nothing to highlight, or when that entry is not there any more.
    mark: Option<Mark>,
    pub scroll: ScrollHandle,
    /// All there are.
    labels: Vec<SharedString>,
    about: About,
    /// They are for the selection, and not for the current conversation.
    pub for_selection: bool,
    /// One was put on or taken off.
    labeled: bool,
    _typing: Subscription,
}

/// What the commands were about when the list opened: the current conversation, and those that a
/// command changes. New mail can put others in their place while the user reads the list.
#[derive(PartialEq)]
struct About {
    current: Option<SharedString>,
    targets: Vec<SharedString>,
}

/// An entry as the user saw it. Its place would not do, because the list can change between the
/// look at it and the key.
#[derive(Clone, PartialEq)]
pub struct Mark {
    group: &'static str,
    name: String,
    shortcut: SharedString,
    choice: Choice,
}

#[derive(Clone, PartialEq)]
pub enum Choice {
    Run(Command),
    /// A key that belongs to another place than the list of mail.
    Nothing,
    ToggleLabel(SharedString),
    CreateLabel(SharedString),
    ShowLabel(SharedString),
    /// Uses something that a summary found.
    Fact(usize),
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

impl Entry {
    fn mark(&self) -> Mark {
        Mark {
            group: self.group,
            name: self.name.clone(),
            shortcut: self.shortcut.clone(),
            choice: self.choice.clone(),
        }
    }
}

/// Where the highlight goes from here in a list this long. From nowhere it goes to an end.
fn step(from: Option<usize>, forward: bool, count: usize) -> usize {
    match from {
        None if forward => 0,
        None => count - 1,
        Some(at) => (at + if forward { 1 } else { count - 1 }) % count,
    }
}

impl Mail {
    /// The entries that match what is typed, and how many there are in all.
    fn entries(&self, overlay: &Overlay, cx: &App) -> (Vec<Entry>, usize) {
        let mut entries = match overlay.kind {
            Kind::Labels => self.label_entries(overlay),
            Kind::Commands => self.command_entries(false),
            Kind::Keys => keys::all(self.command_entries(true), &cx.key_bindings().borrow()),
            Kind::Places => overlay.labels.iter().map(place_entry).collect(),
            Kind::Files => self.file_entries(),
            Kind::Brief => self.fact_entries(),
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

    /// What Enter would choose now, if it is still there.
    pub fn highlighted(&self, cx: &App) -> Option<Choice> {
        let overlay = self.overlay.as_ref()?;
        let is_it = |entry: &Entry| overlay.is_marked(entry);
        let entries = self.entries(overlay, cx).0;
        entries.into_iter().find(is_it).map(|entry| entry.choice)
    }

    pub fn highlighted_file(&self, cx: &App) -> Option<usize> {
        match self.highlighted(cx)? {
            Choice::File(ix) => Some(ix),
            _ => None,
        }
    }

    /// Everything on the list as it is, for `report`.
    #[cfg(feature = "driver")]
    pub fn entry_names(&self, cx: &App) -> Vec<String> {
        let entries = self.overlay.as_ref().map(|it| self.entries(it, cx).0);
        entries.into_iter().flatten().map(|it| it.name).collect()
    }

    /// Highlights the entry at this place, if there is one.
    pub fn highlight(&mut self, position: usize, cx: &App) {
        let Some(overlay) = &self.overlay else { return };
        let mark = self.entries(overlay, cx).0.get(position).map(Entry::mark);
        if let Some(overlay) = &mut self.overlay {
            overlay.mark = mark;
        }
    }

    /// Something may have come into a list that was empty until now.
    pub fn highlight_something(&mut self, cx: &App) {
        if self.overlay.as_ref().is_some_and(|it| it.mark.is_none()) {
            self.highlight(0, cx);
        }
    }

    fn about(&self) -> About {
        About {
            current: self.current().map(|it| it.key.clone()),
            targets: self.targets(),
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
        let messages = self
            .list
            .all()
            .iter()
            .filter(|it| targets.contains(&it.key));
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
            let can = self.can_do(command) || !command.changes_mail();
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
        let current = self.current();
        if all || current.is_some() {
            let is = |what: &dyn Fn(&Message) -> bool| !all && current.is_some_and(what);
            let this = "This message";
            if all {
                add(this, "Open", "Enter", Command::Open);
            }
            if all || self.reading {
                add(this, "Back to the list", "Esc", Command::Back);
                add(this, "Scroll down", "Space", Command::ScrollDown);
                add(this, "Scroll up", "⇧ Space", Command::ScrollUp);
            } else {
                add(this, "Open", "Enter", Command::Open);
            }
            if all || self.shows_message() {
                add(this, "Open a link", "V", Command::Links);
                if all || self.hides_images() {
                    add(this, "Download images", "I", Command::Images);
                }
            }
            if all || self.reading && is(&Message::is_conversation) {
                let this = "This conversation";
                add(this, "Next message", "Down", Command::Down);
                add(this, "Previous message", "Up", Command::Up);
                add(this, "Fold or unfold", "Enter", Command::TogglePart);
                add(this, "Unfold all", "O", Command::Unfold);
            }
            if all || !self.files.list().is_empty() {
                add(this, "Attached files", "D", Command::Files);
            }
            add(this, "Sum up, and find dates", "B", Command::Brief);
            for (group, name, key, act) in &answers {
                add(group, name, key, Command::Write(*act));
            }
            if all || !self.reading && self.mailbox.can_change() {
                let name = match is(&|it| self.list.is_selected(&it.key)) {
                    true => "Take out of the selection",
                    false => "Select",
                };
                add(this, name, "X", Command::Select);
            }
            // Of several, the ones to change are those without it.
            let targets: HashSet<_> = self.targets().into_iter().collect();
            let targets = self
                .list
                .all()
                .iter()
                .filter(|it| targets.contains(&it.key));
            let (mut starred, mut unread, mut muted) = (true, false, true);
            for target in targets {
                starred &= target.starred;
                unread |= target.unread;
                muted &= target.muted;
            }
            if all || self.can_act() {
                add(this, "Unsubscribe", "⌘U", Command::Unsubscribe);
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
                let trash = if all {
                    "Move to the trash"
                } else {
                    self.trash_name()
                };
                add(this, trash, "Delete", Command::Trash);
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
            if all || !self.reading && self.mailbox.can_change() {
                let select = "Select";
                add(select, "All in this list", "⌘A", Command::SelectAll);
                let sender = "All from this sender in this list";
                add(select, sender, "⇧X", Command::SelectSender);
                add(select, "And go down", "⇧J", Command::SelectDown);
                add(select, "And go up", "⇧K", Command::SelectUp);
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
        add("Go to", "Previous split", "⇧ Tab", Command::PreviousSplit);
        if self.mailbox.has_mail() {
            for (_, keys, name, goal) in GOALS {
                add("Go to", name, keys, Command::To(*goal));
            }
        }
        for (ix, name) in self.mailbox.splits().iter().enumerate() {
            if ix != self.list.split() || self.is_away() {
                add("Go to", name, "", Command::Split(ix));
            }
        }
        let images = match self.always_images {
            _ if all => "Always download images, or ask",
            true => "Ask before downloading images",
            false => "Always download images",
        };
        add("App", images, "⇧I", Command::AlwaysImages);
        match self.mailbox.status() {
            _ if all => {
                add("App", "Sign in with Google", "⌘I", Command::SignIn);
                add("App", "Refresh mail", "⌘R", Command::Sync);
            }
            None => {}
            Some(Status::SignedOut { .. } | Status::WaitingForBrowser) => {
                add("App", "Sign in with Google", "⌘I", Command::SignIn);
            }
            Some(_) => {
                add("App", "Refresh mail", "⌘R", Command::Sync);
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
            add("App", "All commands", "⌘K", Command::More);
        }
        add("App", "All keys", "?", Command::Keys);
        add("App", "Settings", "⌘,", Command::Settings);
        add("App", "Show or hide the sidebar", "⌃⌘S", Command::Sidebar);
        add("App", "Show the log", "", Command::Log);
        entries
    }

    pub fn open_overlay(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let none = self.current().is_none();
        if none && matches!(kind, Kind::Labels | Kind::Files) {
            return;
        }
        if kind == Kind::Files && self.files.list().is_empty() {
            return self.refuse("Nothing is attached here", cx);
        }
        let placeholder = match kind {
            Kind::Commands => "Type a command",
            Kind::Keys => "Find a key",
            Kind::Brief => "",
            Kind::Labels => "Type to find or create",
            Kind::Places => "Type to find a label",
            Kind::Files => "Type to filter",
        };
        if matches!(kind, Kind::Labels | Kind::Places) {
            self.mailbox.refresh_labels();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        match kind {
            Kind::Brief => self.focus.focus(window, cx),
            _ => input.update(cx, |input, cx| input.focus(window, cx)),
        }
        let typing = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.highlight(0, cx);
                if let Some(overlay) = &this.overlay {
                    overlay.scroll.scroll_to_item(0);
                }
                cx.notify();
            }
        });
        self.overlay = Some(Overlay {
            kind,
            input,
            mark: None,
            scroll: ScrollHandle::new(),
            labels: self.mailbox.labels(),
            about: self.about(),
            for_selection: self.acts_on_selection(),
            labeled: false,
            _typing: typing,
        });
        self.highlight(0, cx);
        cx.notify();
    }

    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files.stop_asking();
        self.stop_brief();
        if let Some(overlay) = self.overlay.take() {
            // Several labels can go on, but after that the selection ends like with any change.
            if overlay.for_selection && overlay.labeled {
                self.list.clear_selection();
            }
            if !self.focus_search(window, cx) {
                self.focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    pub fn move_highlight(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(overlay) = &self.overlay else { return };
        let entries = self.entries(overlay, cx).0;
        if entries.is_empty() {
            return;
        }
        let from = entries.iter().position(|entry| overlay.is_marked(entry));
        let to = step(from, forward, entries.len());
        // Above the facts there is the summary, which should show again at the top.
        let above = usize::from(overlay.kind == Kind::Brief && to > 0);
        overlay.scroll.scroll_to_item(to + above);
        self.highlight(to, cx);
        cx.notify();
    }

    /// Chooses what was clicked, or what is highlighted.
    pub fn choose(&mut self, clicked: Option<Mark>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = &self.overlay else { return };
        let Some(mark) = clicked.or_else(|| overlay.mark.clone()) else {
            return self.highlight(0, cx);
        };
        let entries = self.entries(overlay, cx).0;
        if !entries.iter().any(|entry| entry.mark() == mark) {
            // It is gone, and nobody has chosen what is in its place.
            self.highlight(0, cx);
            return cx.notify();
        }
        let choice = mark.choice;
        let is_about_mail = match &choice {
            Choice::Run(command) => command.is_about_mail(),
            Choice::ToggleLabel(_) | Choice::CreateLabel(_) | Choice::File(_) => true,
            Choice::Nothing | Choice::ShowLabel(_) | Choice::Fact(_) => false,
        };
        // The conversation left while the list was open, such as archived elsewhere.
        if is_about_mail && overlay.about != self.about() {
            self.close_overlay(window, cx);
            return self.refuse("The list changed meanwhile, so nothing was done", cx);
        }
        match choice {
            Choice::Run(command) => {
                self.close_overlay(window, cx);
                self.run(command, window, cx);
            }
            Choice::Nothing => {}
            Choice::File(ix) => self.act_on_file(ix, FileAct::Look, window, cx),
            Choice::Fact(ix) => self.use_fact(ix, cx),
            Choice::ShowLabel(name) => {
                self.close_overlay(window, cx);
                self.go_to(Place::Label(name.to_string()), cx);
            }
            // Stays open, for messages that need more than one.
            Choice::ToggleLabel(name) => {
                let (applied, count) = self.applied_labels();
                let on = applied.get(&name) != Some(&count);
                self.set_label(name, on, cx);
                // It left the list of that label, and the next one has other labels.
                let about = self.about();
                if self.overlay.as_ref().is_some_and(|it| it.about != about) {
                    self.close_overlay(window, cx);
                }
            }
            Choice::CreateLabel(name) => {
                let input = overlay.input.clone();
                self.set_label(name, true, cx);
                // Shows all labels again, with the new one among them.
                input.update(cx, |input, cx| input.set_value("", window, cx));
                self.highlight(0, cx);
            }
        }
    }

    fn set_label(&mut self, name: SharedString, on: bool, cx: &mut Context<Self>) {
        // The undo key needs room beside it, and Gmail allows long names.
        let mut short: String = name.chars().take(24).collect();
        if short.len() < name.len() {
            short = format!("{}…", short.trim_end());
        }
        let summary = match on {
            true => format!("Labeled {short}"),
            false => format!("Removed {short}"),
        };
        let name = name.to_string();
        self.change(self.targets(), Act::Label { name, on }, summary.into(), cx);
        if let Some(overlay) = &mut self.overlay {
            overlay.labeled = true;
        }
        self.refresh_label_list(cx);
    }

    /// The labels may have changed while they are shown.
    pub fn refresh_label_list(&mut self, cx: &App) {
        if let Some(overlay) = &mut self.overlay {
            overlay.labels = self.mailbox.labels();
            self.highlight_something(cx);
        }
    }

    /// The keys that nobody would guess. Arrows, Enter and Esc do what they do everywhere.
    pub fn overlay_hints(&self) -> Option<&'static [(&'static str, &'static str)]> {
        match self.overlay.as_ref()?.kind {
            Kind::Files if self.files.is_asking() => Some(&[("Y", "Open"), ("Esc", "Don't")]),
            Kind::Files => Some(files::KEYS),
            Kind::Brief => Some(self.brief_keys()),
            Kind::Commands | Kind::Keys | Kind::Labels | Kind::Places => None,
        }
    }

    /// What can be chosen, below the field.
    pub fn render_results(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overlay = self.overlay.as_ref()?;
        if overlay.kind == Kind::Files {
            return self.render_files(look, cx);
        }
        if overlay.kind == Kind::Brief {
            return self.render_brief(look, cx);
        }
        let Look { colors, layout } = look;
        let (entries, count) = self.entries(overlay, cx);
        let query = overlay.query(cx);
        let empty = entries.is_empty();
        let rows: Vec<_> = entries
            .into_iter()
            .enumerate()
            .map(|(ix, entry)| {
                let (highlighted, mark) = (overlay.is_marked(&entry), entry.mark());
                let row = div()
                    .id(("choice", ix))
                    .flex_none()
                    .h(px(size::ROW_H))
                    .pr(layout.margin())
                    .flex()
                    .items_center()
                    .relative()
                    .group("row")
                    .child(match highlighted {
                        true => under(colors.accent),
                        false => mark_hovered(&colors),
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose(Some(mark.clone()), window, cx);
                    }));
                let row = named(row, &entry, highlighted);
                let colors = match highlighted {
                    true => colors.on_accent(),
                    false => colors,
                };
                let row = row.text_color(colors.text);
                match overlay.kind {
                    Kind::Commands | Kind::Keys => command_row(row, &entry, &query, &colors),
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
        if !empty {
            return Some(list.into_any_element());
        }
        let nothing = div()
            .h(px(size::ROW_H))
            .flex()
            .items_center()
            .px(px(20.))
            .text_color(colors.muted)
            .child(match count {
                0 if overlay.kind == Kind::Places => "You have no labels",
                _ => "Nothing matches",
            });
        Some(nothing.into_any_element())
    }
}

impl Overlay {
    fn is_marked(&self, entry: &Entry) -> bool {
        self.mark.as_ref().is_some_and(|mark| *mark == entry.mark())
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_lowercase()
    }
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
    row.when(
        highlighted,
        StatefulInteractiveElement::aria_active_descendant,
    )
}

fn command_row(row: Stateful<Div>, entry: &Entry, query: &str, colors: &Colors) -> Stateful<Div> {
    let shortcut = div()
        .set(text::KEY_NAME)
        .flex_none()
        .min_w(px(64.))
        .text_right()
        .text_color(colors.muted)
        .child(keys::sign(&entry.shortcut));
    row.pl(px(20.))
        .pr(px(18.))
        .gap(px(8.))
        // With large text the group gives way, and not the name.
        .child(
            div()
                .flex_none()
                .max_w(relative(0.7))
                .truncate()
                .child(matched(&entry.name, query, colors)),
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
        (_, true) => colors.accent,
        (_, false) => colors.border,
    };
    let checkbox = checkbox(entry.checked, border, colors);
    row.pl(px(20.))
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
                .when(entry.checked, |this| this.font_weight(FontWeight::SEMIBOLD))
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
        font_weight: Some(FontWeight::SEMIBOLD),
        underline: Some(UnderlineStyle {
            thickness: px(2.),
            color: Some(colors.accent),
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

#[cfg(test)]
mod tests {
    use super::{Choice, Command, Entry, step};

    #[test]
    fn the_highlight_goes_round_and_comes_from_nowhere_to_an_end() {
        assert_eq!(step(None, true, 3), 0);
        assert_eq!(step(None, false, 3), 2);
        assert_eq!(step(Some(2), true, 3), 0);
        assert_eq!(step(Some(0), false, 3), 2);
        assert_eq!(step(Some(0), true, 1), 0);
    }

    #[test]
    fn an_entry_that_says_something_else_now_is_another_one() {
        let entry = |name: &str, command| Entry {
            group: "This message",
            name: name.into(),
            shortcut: "S".into(),
            checked: false,
            note: String::new(),
            choice: Choice::Run(command),
        };
        let star = entry("Star", Command::Star).mark();
        assert!(star == entry("Star", Command::Star).mark());
        // Somebody put the star on meanwhile, so Enter would take it off.
        assert!(star != entry("Remove the star", Command::Star).mark());
        assert!(star != entry("Star", Command::Trash).mark());
    }
}
