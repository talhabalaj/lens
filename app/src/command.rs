//! The line as an input: every command with Cmd+K, and labels with L.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Act, Place, Status};

use crate::{
    Mail,
    files::{self, Act as FileAct},
    lens::{bold, key_column},
    mailbox::Attached,
    places::{GOALS, Goal},
    theme::{Colors, Glyph, Layout, Look, Typeset as _, glyph},
    tokens::{size, text},
};

#[derive(Clone, Copy)]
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
}

impl Command {
    pub fn changes_mail(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Trash | Self::Spam | Self::Star | Self::Unread | Self::Label
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Commands,
    Labels,
    /// The labels again, to see their mail.
    Places,
    Files,
}

pub struct Overlay {
    kind: Kind,
    pub input: Entity<InputState>,
    pub highlighted: usize,
    pub scroll: ScrollHandle,
    /// All there are, and the conversation they are for.
    labels: Vec<SharedString>,
    conversation: Option<SharedString>,
    _typing: Subscription,
}

#[derive(Clone)]
enum Choice {
    Run(Command),
    ToggleLabel(SharedString),
    CreateLabel(SharedString),
    ShowLabel(SharedString),
    /// Looks at a file, by its place among those of the conversation.
    File(usize),
}

struct Entry {
    group: &'static str,
    name: String,
    shortcut: &'static str,
    checked: bool,
    choice: Choice,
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
            Kind::Places => overlay.labels.iter().map(place_entry).collect(),
            Kind::Commands => self.command_entries(),
            Kind::Files => self.file_entries(),
        };
        let count = entries.len();
        let query = overlay.query(cx);
        let is_typed = |entry: &Entry| entry.name.to_lowercase() == query;
        let is_new = overlay.kind == Kind::Labels && !query.is_empty();
        let is_new = is_new && !entries.iter().any(is_typed);
        entries.retain(|entry| {
            // "go to sent" finds it too.
            let name = format!("{} {}", entry.group, entry.name);
            name.to_lowercase().contains(&query)
        });
        if is_new {
            let name = overlay.input.read(cx).value().trim().to_owned();
            entries.push(Entry {
                group: "",
                name: format!("Create “{name}”"),
                shortcut: "",
                checked: false,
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
            shortcut: "",
            checked: false,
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
        let message = self.current().map(|ix| &self.messages[ix]);
        let applied = message
            .map(|message| &message.labels[..])
            .unwrap_or_default();
        let mut names = overlay.labels.clone();
        // One that was just made may not be on the list yet.
        names.extend(
            applied
                .iter()
                .filter(|name| !names.contains(name))
                .cloned()
                .collect::<Vec<_>>(),
        );
        let entry = |label: SharedString| Entry {
            group: "",
            name: label.to_string(),
            shortcut: "",
            checked: applied.contains(&label),
            choice: Choice::ToggleLabel(label),
        };
        names.into_iter().map(entry).collect()
    }

    fn command_entries(&self) -> Vec<Entry> {
        let mut entries = vec![];
        let mut add = |group, name: &str, shortcut, command: Command| {
            if self.can_act() || !command.changes_mail() {
                entries.push(Entry {
                    group,
                    name: name.into(),
                    shortcut,
                    checked: false,
                    choice: Choice::Run(command),
                });
            }
        };
        if let Some(message) = self.current().map(|ix| &self.messages[ix]) {
            let this = "This message";
            if self.reading {
                add(this, "Back to the list", "Esc", Command::Back);
                add(this, "Scroll down", "Space", Command::ScrollDown);
                add(this, "Scroll up", "Shift Space", Command::ScrollUp);
                add(this, "Open a link", "V", Command::Links);
                if self.hides_images() {
                    add(this, "Download images", "I", Command::Images);
                }
                if message.is_conversation() {
                    let this = "This conversation";
                    add(this, "Next message", "Down", Command::Down);
                    add(this, "Previous message", "Up", Command::Up);
                    add(this, "Fold or unfold", "Enter", Command::TogglePart);
                    add(this, "Unfold all", "O", Command::Unfold);
                }
            } else {
                add(this, "Open", "Enter", Command::Open);
            }
            if !self.files.list().is_empty() {
                add(this, "Attached files", "D", Command::Files);
            }
            add(this, self.done_name(), "E", Command::Done);
            let star = if message.starred {
                "Remove the star"
            } else {
                "Star"
            };
            add(this, star, "S", Command::Star);
            let unread = if message.unread {
                "Mark as read"
            } else {
                "Mark as unread"
            };
            add(this, unread, "U", Command::Unread);
            add(this, "Label", "L", Command::Label);
            if self.elsewhere() != Some(&Place::Trash) {
                add(this, "Move to the trash", "#", Command::Trash);
            }
            if self.elsewhere() != Some(&Place::Spam) {
                add(this, "Mark as spam", "!", Command::Spam);
            }
            if self.last.is_some() {
                add(this, "Undo the last change", "Z", Command::Undo);
            }
            add("Go to", "Next conversation", "J", Command::Next);
            add("Go to", "Previous conversation", "K", Command::Previous);
        }
        add("Go to", "Search", "/", Command::Search);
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
            true => "Ask before downloading images",
            false => "Always download images",
        };
        add("App", images, "Shift I", Command::AlwaysImages);
        match self.mailbox.status() {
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
            Kind::Labels => "Type to find or create",
            Kind::Places => "Type to find a label",
            Kind::Files => "Type to filter",
        };
        if matches!(kind, Kind::Labels | Kind::Places) {
            self.mailbox.refresh_labels();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |input, cx| input.focus(window, cx));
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
            scroll: ScrollHandle::new(),
            labels: self.mailbox.labels(),
            conversation: self.current().map(|ix| self.messages[ix].key.clone()),
            _typing: typing,
        });
        cx.notify();
    }

    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files.stop_asking();
        if self.overlay.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub fn move_highlight(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(overlay) = &self.overlay else { return };
        let count = self.entries(overlay, cx).0.len();
        if let Some(overlay) = self.overlay.as_mut().filter(|_| count > 0) {
            let step = if forward { 1 } else { count - 1 };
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
            Choice::File(ix) => self.act_on_file(ix, FileAct::Look, window, cx),
            Choice::ShowLabel(name) => {
                self.close_overlay(window, cx);
                self.go_to(Place::Label(name.to_string()), cx)
            }
            // The conversation left while the labels were open, such as archived elsewhere.
            _ if overlay.conversation != self.current().map(|ix| self.messages[ix].key.clone()) => {
                self.close_overlay(window, cx)
            }
            // Stays open, for messages that need more than one.
            Choice::ToggleLabel(name) => {
                let message = self.current().map(|ix| &self.messages[ix]);
                let on = !message.is_some_and(|message| message.labels.contains(&name));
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
        self.change(self.selected, Act::Label { name, on }, summary.into(), cx);
        self.refresh_label_list();
    }

    /// The labels may have changed while they are shown.
    pub fn refresh_label_list(&mut self) {
        if let Some(overlay) = &mut self.overlay {
            overlay.labels = self.mailbox.labels();
        }
    }

    pub fn overlay_hints(&self) -> Option<&'static [(&'static str, &'static str)]> {
        Some(match self.overlay.as_ref()?.kind {
            Kind::Commands => COMMAND_KEYS,
            Kind::Labels => LABEL_KEYS,
            Kind::Places => PLACE_KEYS,
            Kind::Files if self.files.is_asking() => &[("Y", "Open"), ("Esc", "Don't")],
            Kind::Files => files::KEYS,
        })
    }

    /// The line while a command is typed. Choosing labels leaves the message on it.
    pub fn render_command_line(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let overlay = self.overlay.as_ref()?;
        if overlay.kind != Kind::Commands {
            return None;
        }
        let Look { colors, layout } = look;
        let (entries, count) = self.entries(overlay, cx);
        let current = self.current().map(|ix| &self.messages[ix]);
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
        let found = format!("{} of {count} commands.", entries.len());
        let line = div().size_full().flex().pr(layout.margin());
        Some(match layout {
            Layout::Wide => line
                .pt(px(15.))
                .child(
                    div()
                        .flex_none()
                        .w(px(size::RAIL_W))
                        .pl(px(20.))
                        .child(div().set(text::SPLIT).child("Command"))
                        .child(muted("Cmd K".into())),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(size::SENDER_W))
                        .pl(px(20.))
                        .pr(px(16.))
                        .pt(px(4.))
                        .when_some(current, |this, message| {
                            this.child(muted("Acting on".into()))
                                .child(bold(message.sender.clone()).truncate())
                                .child(muted(message.subject.clone()))
                        }),
                )
                .child(
                    div().flex_1().min_w_0().pr(px(24.)).child(input).child(
                        div()
                            .mt(px(14.))
                            .text_color(colors.muted)
                            .truncate()
                            .child(format!(
                                "{found} Each one shows its key, so next time you can skip this."
                            )),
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
                        .child(div().set(text::SENDER).child("Command"))
                        .when_some(current, |this, message| {
                            this.child(muted(format!("On {}", message.sender).into()))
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
                        .child(div().set(text::SENDER).child("Command"))
                        .child(muted("Cmd K".into())),
                )
                .child(div().mt(px(8.)).child(input))
                .child(
                    div()
                        .mt(px(8.))
                        .text_color(colors.muted)
                        .when_some(current, |this, message| {
                            this.child(
                                div()
                                    .truncate()
                                    .child(format!("Acting on {}.", message.sender)),
                            )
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
                match overlay.kind {
                    Kind::Commands => command_row(row, &entry, first, &query, look),
                    _ => label_row(row, &entry, &query, &colors),
                }
            })
            .collect();
        let list = div()
            .id("choices")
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
        if overlay.kind == Kind::Commands {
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
                    .child(match count {
                        1 => "1 label".into(),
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
                                bold(match overlay.kind {
                                    Kind::Places => "Go to a label",
                                    _ => "Label this message",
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

fn command_row(
    row: Stateful<Div>,
    entry: &Entry,
    first: bool,
    query: &str,
    look: Look,
) -> Stateful<Div> {
    let Look { colors, layout } = look;
    let name = matched(&entry.name, query, &colors);
    let shortcut = bold(entry.shortcut)
        .set(text::KEY)
        .flex_none()
        .text_color(colors.gold);
    if layout == Layout::Narrow {
        return row
            .pl(px(22.))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(
                div()
                    .flex_none()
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
        shortcut: "",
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
    let checkbox = div()
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size::RADIUS_CHECKBOX))
        .border_1()
        .border_color(match (is_new, entry.checked) {
            (true, _) => transparent_black(),
            (_, true) => colors.gold,
            (_, false) => colors.border,
        })
        .when(entry.checked, |this| {
            this.bg(colors.gold)
                .child(glyph(Glyph::Check, 12., colors.on_gold))
        });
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
        .when(entry.checked, |this| {
            this.child(
                div()
                    .set(text::SMALL)
                    .text_color(colors.muted)
                    .child("applied"),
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
