//! The window around the message: the list of mail, the splits beside it, what stands above an open
//! message, the row with the keys, and what is said about the state of the mailbox.

use std::ops::Range;

use gpui_kit::component::{TitleBar, scroll::ScrollableElement as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::Status;

use crate::{
    Change, Mail,
    command::Command,
    compose::{self, draft_mark},
    keys,
    mailbox::{Mailbox, Message},
    places::name_of,
    settings,
    theme::{Colors, Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text},
};

/// A key that works here, and what it does.
pub type Hint = (&'static str, &'static str, Command);

/// What the window is about, apart from what is typed.
#[derive(Clone, PartialEq)]
enum Scene {
    Message,
    /// Nothing left in this split.
    Empty,
    FirstSync {
        done: usize,
        total: usize,
    },
    SignIn,
    WaitingForBrowser,
    /// No mail to show, and why.
    Stuck {
        title: &'static str,
        reason: SharedString,
    },
}

/// What stands above the list when there is no message to list, or not yet.
struct Panel {
    title: SharedString,
    note: SharedString,
    content: Div,
}

/// Placeholder rows under the mail that already arrived.
const STILL_COMING: usize = 6;

pub fn bold(content: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::BOLD).child(content.into())
}

pub fn label(name: &SharedString, colors: &Colors) -> Div {
    let color = colors.label(name);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .set(text::LABEL)
        .text_color(color)
        .child(
            div()
                .flex_none()
                .w(px(size::LABEL_BAR_W))
                .h(px(size::LABEL_BAR_H))
                .bg(color),
        )
        .child(div().max_w(px(120.)).truncate().child(name.clone()))
}

pub fn checkbox(checked: bool, border: Hsla, colors: &Colors) -> Div {
    div()
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size::RADIUS_CHECKBOX))
        .border_1()
        .border_color(border)
        .when(checked, |this| {
            this.bg(colors.accent)
                .child(glyph(Glyph::Check, 12., colors.on_accent))
        })
}

/// Said in words, because the row is gone from the inbox and this is only seen in a search.
fn muted(message: &Message, colors: &Colors) -> Option<Div> {
    message.muted.then(|| {
        div()
            .flex_none()
            .set(text::SMALL)
            .text_color(colors.muted)
            .child("Muted")
    })
}

/// As many labels as fit in a row, and how many more there are.
fn labels(message: &Message, layout: Layout, colors: &Colors) -> Vec<Div> {
    let most = if layout == Layout::Narrow { 1 } else { 2 };
    let mut labels: Vec<_> = message
        .labels
        .iter()
        .take(most)
        .map(|name| label(name, colors))
        .collect();
    let more = message.labels.len().saturating_sub(most);
    if more > 0 {
        labels.push(
            div()
                .flex_none()
                .set(text::SMALL)
                .text_color(colors.muted)
                .child(format!("+{more}")),
        );
    }
    labels
}

pub fn unread_dot(message: &Message, colors: &Colors) -> Option<Div> {
    message.unread.then(|| {
        div()
            .absolute()
            .size(px(size::UNREAD_DOT))
            .rounded_full()
            .bg(colors.accent)
    })
}

/// The subject and what follows it, cut off where the row ends.
fn subject_run(message: &Message, colors: &Colors) -> Div {
    let run = format!("{}   {}", message.subject, message.snippet);
    let subject = HighlightStyle {
        color: Some(colors.text),
        font_weight: message.unread.then_some(FontWeight::BOLD),
        ..Default::default()
    };
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_color(colors.muted)
        .child(StyledText::new(run).with_highlights([(0..message.subject.len(), subject)]))
}

/// Who wrote, and how many messages there are if more than one.
fn sender(message: &Message, colors: &Colors) -> Div {
    div()
        .flex()
        .gap(px(6.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(message.unread, |this| this.font_weight(FontWeight::BOLD))
                .child(message.people.clone()),
        )
        .when(message.is_conversation(), |this| {
            this.child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(message.parts.len().to_string()),
            )
        })
}

/// The mark of the row that the keys are about, at its left edge.
pub fn mark_current(colors: &Colors) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .h_full()
        .w(px(3.))
        .bg(colors.accent)
}

/// A click that presses a key.
fn press(key: &str) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let press = keys::pressed(key);
    move |_, window, cx| {
        if let Some(press) = press.clone() {
            // It comes back to the window, where the click is still at work.
            window.defer(cx, move |window, cx| {
                window.dispatch_keystroke(press, cx);
            });
        }
    }
}

fn key_and_name(key: &'static str, name: &'static str, look: Look) -> Div {
    let colors = look.colors;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .set(text::KEY_NAME)
        .text_color(colors.muted)
        .when(!key.is_empty(), |this| {
            this.child(bold(key).text_color(colors.accent))
        })
        .when(!name.is_empty(), |this| this.child(name))
}

/// A key and what it does. It looks like a button, because it is one.
fn hint_box(
    id: impl Into<ElementId>,
    key: &'static str,
    name: &'static str,
    look: Look,
) -> Stateful<Div> {
    let colors = look.colors;
    key_and_name(key, name, look)
        .id(id)
        .h(px(size::HINT_H))
        .px(px(if look.layout == Layout::Narrow {
            6.
        } else {
            8.
        }))
        .rounded(px(size::RADIUS_BUTTON))
        .border_1()
        .border_color(colors.text.opacity(0.16))
        .bg(colors.raised)
        .text_color(colors.text_soft)
        .role(Role::Button)
        .aria_label(if name.is_empty() { key } else { name })
        .cursor_pointer()
        .hover(move |style| {
            let style = style.text_color(colors.text).bg(colors.hover);
            style.border_color(colors.accent)
        })
        .active(move |style| style.bg(colors.line))
        // The title bar would otherwise take the press as the start of a window drag, and a field
        // would lose the keyboard.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

fn count(count: usize, colors: &Colors) -> Div {
    bold(count.to_string()).text_color(colors.text)
}

impl Mail {
    fn scene(&self) -> Scene {
        if self.search.is_some() && !self.list.is_empty() {
            return Scene::Message;
        } else if self.search.is_some() {
            return Scene::Empty;
        }
        if self.elsewhere.is_some() {
            return match self.list.is_empty() {
                true => Scene::Empty,
                false => Scene::Message,
            };
        }
        if self.list.has_nothing() {
            match &self.mailbox {
                Mailbox::Demo => {}
                Mailbox::Broken(reason) => {
                    return Scene::Stuck {
                        title: "Lens can't start",
                        reason: reason.clone(),
                    };
                }
                Mailbox::Live(live) => match &live.status {
                    Status::UpToDate => {}
                    Status::SignedOut { .. } => return Scene::SignIn,
                    Status::WaitingForBrowser => return Scene::WaitingForBrowser,
                    Status::Starting => return Scene::FirstSync { done: 0, total: 0 },
                    &Status::Syncing { done, total } => return Scene::FirstSync { done, total },
                    Status::Failed(reason) => {
                        return Scene::Stuck {
                            title: "Can't get your mail",
                            reason: format!("{reason}. Lens keeps trying.").into(),
                        };
                    }
                },
            }
        }
        if let Some(&Status::Syncing { done, total }) = self.mailbox.status()
            && self.first_sync
        {
            return Scene::FirstSync { done, total };
        }
        if self.list.is_empty() {
            Scene::Empty
        } else {
            Scene::Message
        }
    }

    /// The current message has a column of its own beside the list, also while a command covers them.
    pub fn columns(&self) -> bool {
        self.beside.is_some()
            && !self.first_sync
            && !self.types_search()
            && self.scene() == Scene::Message
    }

    /// The same, and nothing covers them.
    pub fn shows_columns(&self) -> bool {
        self.columns() && self.overlay.is_none() && !self.is_writing() && !self.shows_goals()
    }

    /// The current message can be seen, in the place of the list or beside it.
    pub fn shows_message(&self) -> bool {
        self.reading || self.columns()
    }

    /// Whoever clicks in the list means the list, if the message is only beside it.
    pub fn back_to_list_beside(&mut self) {
        if self.columns() {
            self.reading = false;
        }
    }

    pub fn unread(&self) -> Vec<usize> {
        let mut unread = vec![0; self.mailbox.splits().len()];
        for message in self.inbox() {
            if message.unread && !message.done {
                unread[message.split] += 1;
            }
        }
        unread
    }

    /// The other splits, starting with the one that Tab goes to.
    fn next_splits(&self) -> impl Iterator<Item = usize> {
        let (split, count) = (self.list.split(), self.mailbox.splits().len());
        (1..count).map(move |by| (split + by) % count)
    }

    /// What the keys do on this screen. Only what works.
    fn hints(&self, cx: &App) -> Vec<Hint> {
        if self.shows_goals() {
            return vec![("Esc", "Cancel", Command::Back)];
        }
        if self.types_search() {
            return self.search_hints(cx);
        }
        let scene = self.scene();
        let mut hints: Vec<Hint> = vec![];
        match scene {
            Scene::SignIn | Scene::WaitingForBrowser | Scene::Stuck { .. } => return hints,
            Scene::FirstSync { .. } if self.list.has_nothing() => return hints,
            Scene::FirstSync { .. } => {
                hints.push(("Enter", "Start", Command::Open));
                hints.push(("⌘K", "Commands", Command::More));
                return hints;
            }
            Scene::Empty => {
                if self.search.is_some() {
                    hints.push(("Esc", "Inbox", Command::Back));
                    hints.push(("/", "Search", Command::Search));
                    return hints;
                }
                if self.elsewhere.is_some() {
                    hints.push(("Esc", "Inbox", Command::Back));
                    hints.push(("G", "Go to", Command::Go));
                } else {
                    hints.push(("Tab", "Next split", Command::NextSplit));
                }
                if self.last.is_some() {
                    hints.push(("Z", "Undo", Command::Undo));
                }
                if self.mailbox.status().is_some() && !self.mailbox.signed_out() {
                    hints.push(("⌘R", "Refresh", Command::Sync));
                }
                return hints;
            }
            Scene::Message => {}
        }
        let selecting = self.acts_on_selection();
        let columns = self.columns();
        hints.push(if self.reading {
            let name = if columns { "List" } else { "Back" };
            ("Esc", name, Command::Back)
        } else if selecting {
            ("Esc", "Clear", Command::Back)
        } else {
            let name = if columns { "Message" } else { "Open" };
            ("Enter", name, Command::Open)
        });
        if self.is_away() && !self.reading && !selecting {
            hints.push(("Esc", "Inbox", Command::Back));
        }
        let current = self.current();
        let has_draft = current.is_some_and(|it| self.desk.has_draft(&it.key));
        if (self.reading || columns && !selecting || has_draft) && self.can_act() {
            let name = if has_draft { "Draft" } else { "Reply" };
            hints.push(("R", name, Command::Write(compose::Act::Reply)));
        }
        let conversation = self.reading && self.in_conversation();
        if self.can_act() {
            hints.extend([
                ("E", self.done_name(), Command::Done),
                ("S", "Star", Command::Star),
                ("L", "Label", Command::Label),
            ]);
            if !self.reading {
                let unread = match selecting {
                    true => self.selected_rows().any(|it| it.unread),
                    false => self.current().is_some_and(|it| it.unread),
                };
                let name = if unread { "Read" } else { "Unread" };
                hints.push(("U", name, Command::Unread));
            }
        }
        if !selecting && settings::get(cx).suggest.helper().is_some() {
            hints.push(("B", "Sum up", Command::Brief));
        }
        if conversation {
            hints.push(("Enter", "Fold", Command::TogglePart));
            hints.push(("O", "All", Command::Unfold));
        }
        if self.reading || !self.can_act() {
            hints.push(("K", "Previous", Command::Previous));
            hints.push(("J", "Next", Command::Next));
        }
        if !self.reading && self.mailbox.signed_out() {
            hints.push(("⌘I", "Sign in", Command::SignIn));
        }
        hints
    }

    // The title bar

    pub fn render_title_bar(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look.on_well();
        let Look { colors, layout } = look;
        let scene = self.scene();
        let fresh = matches!(
            scene,
            Scene::SignIn | Scene::WaitingForBrowser | Scene::Stuck { .. }
        );
        // macOS draws its buttons in the same size and place whatever the text does.
        let lights = gpui_kit::px(size::TRAFFIC_LIGHTS_W);
        let goes_back = self.goes_back();
        let left = match layout {
            Layout::Wide => div()
                .flex_1()
                .min_w_0()
                .when(!goes_back, |this| this.pl(px(size::RAIL_W + 24.) - lights))
                .children(self.render_notice(look, cx)),
            _ if fresh => div().flex_1(),
            _ => match self.render_place_title(look) {
                Some(title) => title,
                None => self.render_split_tabs(look, cx),
            },
        };
        // The names of the splits need the room more.
        let all = if layout == Layout::Wide {
            "commands"
        } else {
            ""
        };
        TitleBar::new()
            .h(gpui_kit::px(size::TITLE_BAR_H))
            .flex_none()
            .bg(colors.well)
            .border_color(colors.well)
            .pl(lights)
            .pr(layout.margin())
            .child(
                // The title bar's own box grows with its content. Laid over it, long words
                // are cut instead.
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .set(text::KEY_NAME)
                    .children(goes_back.then(|| Self::render_back(look)))
                    .child(left)
                    // Not while words are typed: these keys are letters then, or do nothing.
                    .when(
                        !fresh
                            && layout != Layout::Narrow
                            && !self.types_search()
                            && !self.is_writing(),
                        |this| {
                            this.child(self.render_hint(
                                "write",
                                ("C", "new", Command::Write(compose::Act::New)),
                                look,
                                cx,
                            ))
                            .child(self.render_hint(
                                "search",
                                ("/", "search", Command::Search),
                                look,
                                cx,
                            ))
                            .child(self.render_hint(
                                "commands",
                                ("⌘K", all, Command::More),
                                look,
                                cx,
                            ))
                        },
                    ),
            )
    }

    /// A key and its name on one line, as in the title bar.
    pub fn render_hint(
        &self,
        id: impl Into<ElementId>,
        (key, name, command): Hint,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        hint_box(id, key, name, look).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.run(command, window, cx);
        }))
    }

    /// Whether there is something to leave with Esc, other than a selection.
    fn goes_back(&self) -> bool {
        let covered = self.overlay.is_some() || self.is_writing();
        covered || self.is_away() || self.reading && !self.columns()
    }

    /// For the mouse. It does what Esc does, whatever that is at the moment.
    fn render_back(look: Look) -> Div {
        let Look { colors, layout } = look;
        let name = (layout != Layout::Narrow).then_some("Back");
        let button = hint_box("back", "", "", look)
            .items_center()
            .gap(px(6.))
            .text_color(colors.text)
            .child(glyph(Glyph::Back, size::ICON, colors.text))
            .children(name)
            .on_click(press("Esc"));
        let around = div().flex().flex_none().pl(px(12.));
        match layout {
            // What follows stays where it is without the button.
            Layout::Wide => around.w(px(size::RAIL_W + 4.) - gpui_kit::px(size::TRAFFIC_LIGHTS_W)),
            _ => around.mr(px(-8.)),
        }
        .child(button)
    }

    fn render_split_tabs(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let unread = self.unread();
        let narrow = layout == Layout::Narrow;
        let shown: Vec<usize> = if narrow {
            std::iter::once(self.list.split())
                .chain(self.next_splits().take(1))
                .collect()
        } else {
            (0..unread.len()).collect()
        };
        let next = self.next_splits().next();
        let names = self.mailbox.splits();
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .pl(px(if narrow { 14. } else { 20. }))
            .flex()
            .items_center()
            .gap(px(if narrow { 12. } else { 18. }))
            .children(shown.into_iter().map(|ix| {
                let active = ix == self.list.split();
                div()
                    .id(names[ix])
                    .flex()
                    .flex_none()
                    .gap(px(4.))
                    .py(px(8.))
                    .cursor_pointer()
                    .text_color(if active { colors.text } else { colors.muted })
                    .when(active, |this| this.font_weight(FontWeight::BOLD))
                    .hover(move |style| style.text_color(colors.text))
                    .child(names[ix])
                    .when(unread[ix] > 0, |this| {
                        this.child(count(unread[ix], &colors))
                    })
                    .when(
                        narrow && Some(ix) == next && !self.types_search() && !self.is_writing(),
                        |this| {
                            this.child(
                                bold("Tab")
                                    .pl(px(8.))
                                    .text_size(px(12.))
                                    .text_color(colors.accent),
                            )
                        },
                    )
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_compose(window, cx);
                        if !this.is_writing() {
                            this.show_split(ix, cx);
                        }
                    }))
            }))
    }

    /// Why this copy may be behind Gmail.
    fn render_notice(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let Look { colors, layout } = look;
        if self.inbox().is_empty() {
            return None;
        }
        let narrow = layout == Layout::Narrow;
        let (icon, title, details, sign_in) = match self.mailbox.status()? {
            Status::Failed(reason) => {
                let details = if narrow {
                    "Lens keeps trying."
                } else {
                    "Everything here still works. Changes reach Gmail later."
                };
                (Glyph::Offline, format!("{reason}."), details, None)
            }
            Status::SignedOut { .. } => {
                let details = if narrow {
                    ""
                } else {
                    "Everything here still works. Sign in to sync with Gmail."
                };
                (
                    Glyph::Lock,
                    "Signed out.".into(),
                    details,
                    Some("Sign in again"),
                )
            }
            Status::WaitingForBrowser => (
                Glyph::Lock,
                "Finish in your browser.".into(),
                if narrow {
                    ""
                } else {
                    "Google is asking whether Lens may use your mail."
                },
                Some("Open it again"),
            ),
            _ => return None,
        };
        Some(
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(8.))
                .set(text::META)
                .child(glyph(icon, size::ICON_SMALL, colors.text))
                // With large text the button matters more.
                .child(bold(title).when_else(
                    narrow,
                    |this| this.min_w_0().truncate(),
                    Styled::flex_none,
                ))
                .when(!details.is_empty(), |this| {
                    this.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.text_soft)
                            .child(details),
                    )
                })
                .children(sign_in.map(|name| {
                    self.render_button(name, "⌘I", size::BUTTON_H_TITLE_BAR, look, cx)
                        .when(!narrow, |this| this.ml(px(8.)))
                })),
        )
    }

    /// The accent button. All it is needed for is signing in.
    fn render_button(
        &self,
        name: &'static str,
        key: &'static str,
        height: f32,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        div()
            .id("sign-in")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(height))
            .px(px(14.))
            .rounded(px(size::RADIUS_BUTTON))
            .bg(colors.accent)
            .text_color(colors.on_accent)
            .set(text::BUTTON)
            .when(height < size::BUTTON_H, |this| this.text_size(px(13.)))
            .cursor_pointer()
            .hover(move |style| style.bg(colors.accent_hover))
            .child(name)
            .child(bold(key).text_size(px(12.)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::SignIn, window, cx)))
    }

    // Below the list

    /// Where the app speaks, when it has something to say: under everything else, so that nothing
    /// moves away from under the mouse. `tells` if the title bar has no room for the state.
    pub fn render_news(&self, tells: bool, look: Look, cx: &mut Context<Self>) -> Vec<Div> {
        let Look { colors, layout } = look;
        let slip = self.render_slip(look, cx);
        // A selection can wait here while an open message is changed, so it is always told.
        let slip = slip.map(|row| match self.acts_on_selection() {
            true => row.child(
                bold(format!("{} selected", self.list.selected()))
                    .flex_none()
                    .pl(px(16.))
                    .text_color(colors.accent),
            ),
            false => row,
        });
        let quiet = slip.is_none();
        let slip = slip.or_else(|| self.render_selected(look, cx));
        // A mail about to leave stays in sight, whatever else is done meanwhile.
        let leaving = self.desk.is_counting() && self.failure.is_none();
        let outgoing = (quiet || leaving).then(|| self.render_outgoing(look, cx));
        let outgoing = outgoing.flatten();
        // There is room for one row only.
        let slip = slip.filter(|_| outgoing.is_none() || layout != Layout::Narrow);
        let mut rows: Vec<_> = outgoing.into_iter().chain(slip).collect();
        if rows.is_empty() && tells {
            rows.extend(self.render_notice(look, cx).map(|notice| {
                notice
                    .flex_none()
                    .h(px(size::ROW_H))
                    .pl(px(24.))
                    .pr(layout.margin())
                    .border_t_1()
                    .border_color(colors.line)
            }));
        }
        rows
    }

    /// Confirms the last change, for a while.
    fn render_slip(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let Look { colors, layout } = look;
        if let Some(slip) = self.render_unsubscribe_slip(look) {
            return Some(slip);
        }
        self.slip.as_ref()?;
        if let Some(failure) = &self.failure {
            let row = div()
                .flex_none()
                .h(px(size::ROW_H))
                .pl(px(size::SENDER_LEFT))
                .pr(layout.margin())
                .flex()
                .items_center()
                .border_t_1()
                .border_color(colors.line)
                .text_color(colors.negative);
            let failure = bold(failure.clone()).flex_1().min_w_0().truncate();
            return Some(row.child(failure));
        }
        if let Some(news) = &self.desk.news {
            let undo = ("Z", "undo", Command::Undo);
            return Some(
                div()
                    .flex_none()
                    .h(px(size::ROW_H))
                    .pl(px(size::BOX_LEFT))
                    .pr(layout.margin())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_t_1()
                    .border_color(colors.line)
                    .text_color(colors.positive)
                    .child(glyph(Glyph::Check, size::ICON, colors.positive))
                    .child(bold(news.clone()).flex_1().min_w_0().truncate())
                    .when(self.can_take_back() && !self.is_writing(), |this| {
                        this.child(self.render_hint("undo-writing", undo, look, cx))
                    }),
            );
        }
        let Change {
            summary,
            about,
            sender,
            ..
        } = self.last.as_ref()?;
        let summary = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .text_color(colors.positive)
            .child(glyph(Glyph::Check, size::ICON, colors.positive))
            .child(bold(summary.clone()));
        let sender_width = match layout {
            Layout::Narrow => px(0.),
            _ => px(size::COLUMN_W - size::BOX_LEFT),
        };
        Some(
            div()
                .flex_none()
                .h(px(size::ROW_H))
                .pl(px(size::BOX_LEFT))
                .pr(layout.margin())
                .flex()
                .items_center()
                .border_t_1()
                .border_color(colors.line)
                .child(summary.min_w(sender_width).pr(px(12.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text_soft)
                        .child(about.clone()),
                )
                .when(layout != Layout::Narrow, |this| {
                    this.child(
                        div()
                            .flex_none()
                            .px(px(12.))
                            .text_color(colors.muted)
                            .child(sender.clone()),
                    )
                })
                .child(self.render_hint("undo", ("Z", "undo", Command::Undo), look, cx)),
        )
    }

    fn render_row(&self, row: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Look { colors, layout } = look;
        let Some(message) = self.list.row(row) else {
            return div().h(layout.row_height()).into_any_element();
        };
        let small = |width: f32| {
            div()
                .flex()
                .flex_none()
                .justify_end()
                .min_w(px(width))
                .set(text::SMALL)
                .text_color(colors.muted)
        };
        let star = message
            .starred
            .then(|| glyph(Glyph::Star, size::ICON_SMALL, colors.text));
        let selected = self.acts_on_selection() && self.list.is_selected(&message.key);
        let draft = self
            .desk
            .has_draft(&message.key)
            .then(|| draft_mark(&colors));
        // While mail still arrives for the first time, there is nothing to choose yet.
        let current = row == self.list.at() && !self.first_sync;
        let line = div()
            .id(("row", row))
            .relative()
            .w_full()
            .h(layout.row_height())
            .pr(layout.margin())
            .when(current, |this| this.bg(colors.raised))
            // Beside the list the message has it while the keys are about that.
            .when(current && !self.reading, |this| {
                this.child(mark_current(&colors))
            })
            .when(selected, |this| this.bg(colors.accent.opacity(0.14)))
            // Those keep their colour under the mouse.
            .when(!selected && !current && self.hovered == Some(row), |this| {
                this.bg(colors.hover)
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.hovered = Some(row);
                } else if this.hovered == Some(row) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            // After a key the row may still be under the mouse, which it does not enter again.
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.hovered != Some(row) {
                    this.hovered = Some(row);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.back_to_list_beside();
                if this.select_by_click(row, event.modifiers(), cx) {
                    return;
                }
                this.focus.focus(window, cx);
                this.close_overlay(window, cx);
                this.show_results(row, cx);
                this.click_row(row, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| this.show_menu(row, window, cx)),
            );
        if layout == Layout::Narrow {
            return line
                .pt(px(9.))
                .pl(px(size::SENDER_LEFT))
                .border_b_1()
                .border_color(colors.line)
                .children(self.render_mark(row, message, look, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().child(sender(message, &colors)))
                        .children(muted(message, &colors))
                        .children(labels(message, layout, &colors))
                        .children(draft)
                        .children(star)
                        .child(small(0.).child(message.time.clone())),
                )
                .child(div().flex().child(subject_run(message, &colors)))
                .into_any_element();
        }
        // While something is selected, "Done" on one row could mean that row or all of them.
        let hovered = self.hovered == Some(row) && self.can_act() && !self.acts_on_selection();
        let action = |name: &'static str, command: Command| {
            div()
                .id(name)
                // As high as the row and without gaps, because next to it a click opens the mail.
                .h(px(size::ROW_H))
                .px(px(9.))
                .flex()
                .items_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text)
                .cursor_pointer()
                .hover(move |style| style.text_color(colors.accent).bg(colors.line))
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.act_on(row, command, window, cx);
                }))
        };
        // They lie over the end of the row, so that nothing in it moves when the mouse comes.
        let behind = if current { colors.raised } else { colors.hover };
        let actions = hovered.then(|| {
            div()
                .absolute()
                .top_0()
                .right_0()
                .flex()
                .set(text::SMALL)
                .pr(layout.margin() - px(9.))
                .bg(behind)
                // The words under them fade out, and are not cut in the middle of a letter.
                .child(
                    div()
                        .absolute()
                        .right_full()
                        .w(px(32.))
                        .h_full()
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(behind.opacity(0.), 0.),
                            linear_color_stop(behind, 1.),
                        )),
                )
                .child(action(self.done_name(), Command::Done))
                .child(action("Star", Command::Star))
                .child(action("Label", Command::Label))
                .child(action("Trash", Command::Trash))
        });
        line.flex()
            .items_center()
            .gap(px(12.))
            .children(self.render_mark(row, message, look, cx))
            .child(
                div()
                    .flex_none()
                    .w(px(size::SENDER_W))
                    .pl(px(size::SENDER_LEFT))
                    .child(sender(message, &colors)),
            )
            .child(subject_run(message, &colors))
            .children(muted(message, &colors))
            .children(labels(message, layout, &colors))
            .children(draft)
            .children(star)
            .child(small(size::TIME_W).child(message.time.clone()))
            .children(actions)
            .into_any_element()
    }

    // Above the list or the message

    /// The fields of what is written or searched for, the open message, or why there is no mail.
    /// The list itself needs nothing above it.
    pub fn render_header(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let header = header_box(look);
        if let Some(content) = self.render_writing_line(look, cx) {
            return Some(header.child(content).into_any_element());
        }
        if self.shows_settings() || self.shows_goals() {
            return None;
        }
        let typed = self.render_command_line(look, cx);
        let typed = typed.or_else(|| self.render_search_line(look));
        if let Some(content) = typed.or_else(|| self.render_unsubscribe_line(look, cx)) {
            return Some(header.child(content).into_any_element());
        }
        let scene = self.scene();
        let Some(message) = self.current().filter(|_| scene == Scene::Message) else {
            let panel = self.panel(&scene, look, cx);
            let content = self.render_panel(panel, look);
            return Some(header.child(content).into_any_element());
        };
        if (!self.reading || self.columns()) && self.overlay.is_none() {
            return None;
        }
        Some(self.render_above_message(message, look, cx))
    }

    fn render_above_message(
        &self,
        message: &Message,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = self.list.at();
        let has_keys = self.reading && self.shows_columns();
        header_box(look)
            .relative()
            .when(has_keys, |this| this.child(mark_current(&look.colors)))
            .child(self.render_message_header(message, look))
            .on_scroll(cx.listener(|this, event, window, cx| this.wheel_page(event, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| this.show_menu(row, window, cx)),
            )
            .into_any_element()
    }

    /// The list, and beside it the current message, which has room for this layout.
    pub fn render_columns(
        &self,
        layout: Layout,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(message) = self.current() else {
            return vec![];
        };
        let colors = look.colors;
        let rows = Look {
            layout: Layout::Narrow,
            ..look
        };
        let list = div()
            .flex_none()
            .w(px(size::LIST_W))
            .h_full()
            .flex()
            .border_r_1()
            .border_color(colors.line)
            .child(self.render_list(&Scene::Message, rows, cx));
        let look = Look { layout, ..look };
        let page = div().flex_1().min_h_0().w_full().flex();
        let reader = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.well)
            .child(self.render_above_message(message, look, cx))
            .child(page.child(self.render_reader(look, cx)));
        vec![list.into_any_element(), reader.into_any_element()]
    }

    /// What the list shows.
    pub fn place(&self) -> SharedString {
        match (&self.search, self.elsewhere()) {
            (Some(_), _) => "Search".into(),
            (None, Some(place)) => name_of(place),
            (None, None) => self.mailbox.splits()[self.list.split()].into(),
        }
    }

    /// What the message is about, who wrote it and to whom, and what is attached.
    fn render_message_header(&self, message: &Message, look: Look) -> Div {
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        let meta = |content: SharedString| {
            div()
                .min_w_0()
                .set(text::META)
                .truncate()
                .text_color(colors.muted)
                .child(content)
        };
        let (about, when) = match message.is_conversation() {
            true => {
                let count = format!("{} messages", message.parts.len());
                let others = message.others();
                let about = match others.is_empty() {
                    true => count,
                    false => format!("{others}, {count}"),
                };
                (about.into(), message.time.clone())
            }
            false if narrow => (message.address.clone(), message.time.clone()),
            false => (message.address.clone(), message.full_time.clone()),
        };
        // Once it is open, who it went to and what is attached.
        let (recipients, files) = match self.shows_message() {
            true => self.details.clone(),
            false => Default::default(),
        };
        let clip = !files.is_empty() && !message.is_conversation();
        let details = !recipients.is_empty()
            || !files.is_empty()
            || !message.labels.is_empty()
            || message.starred
            || message.muted;
        let details = details.then(|| {
            div()
                .mt(px(4.))
                .h(px(20.))
                .flex()
                .items_center()
                .gap(px(16.))
                .overflow_hidden()
                .children((!recipients.is_empty()).then(|| meta(recipients)))
                .children((!files.is_empty()).then(|| {
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .when(clip, |this| {
                            this.child(glyph(Glyph::Clip, size::ICON_SMALL, colors.muted))
                        })
                        .child(meta(files))
                }))
                .children(muted(message, &colors))
                .children(message.labels.iter().map(|name| label(name, &colors)))
                .when(message.starred, |this| {
                    this.child(glyph(Glyph::Star, size::ICON_SMALL, colors.text))
                })
        });
        div()
            .w_full()
            .py(px(14.))
            .pl(px(24.))
            .pr(px(if narrow { 16. } else { 24. }))
            .child(
                div()
                    .set(if narrow {
                        text::SUBJECT_390
                    } else {
                        text::SUBJECT
                    })
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(message.subject.clone()),
            )
            .child(
                div()
                    .mt(px(4.))
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        bold(message.sender.clone())
                            .flex_none()
                            .max_w(relative(0.6))
                            .truncate(),
                    )
                    .child(meta(about).flex_1())
                    .child(meta(when).flex_none()),
            )
            .children(details)
    }

    fn panel(&self, scene: &Scene, look: Look, cx: &mut Context<Self>) -> Panel {
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        let big = |title: SharedString| {
            let style = if narrow {
                crate::tokens::TextStyle {
                    size: 22.,
                    line_height: 28.,
                    ..text::COMMAND
                }
            } else {
                text::COMMAND
            };
            div().set(style).font_weight(FontWeight::BOLD).child(title)
        };
        let soft = |content: SharedString| div().text_color(colors.text_soft).child(content);
        match scene {
            Scene::SignIn | Scene::WaitingForBrowser => {
                let waiting = *scene == Scene::WaitingForBrowser;
                let note = match self.mailbox.status() {
                    Some(Status::SignedOut { note: Some(note) }) => format!("{note}."),
                    _ if waiting => "Google is asking whether Lens may use your mail.".to_owned(),
                    _ => "Your browser opens for Google's own page, then brings you back here."
                        .to_owned(),
                };
                let button = self.render_button(
                    if waiting {
                        "Open the page again"
                    } else {
                        "Sign in with Google"
                    },
                    "Enter",
                    size::BUTTON_H,
                    look,
                    cx,
                );
                // It has the keyboard, so it shows the ring.
                let button = div()
                    .flex_none()
                    .p(px(2.))
                    .m(px(-4.))
                    .border_2()
                    .border_color(colors.accent)
                    .rounded(px(size::RADIUS_BUTTON + 4.))
                    .child(button);
                Panel {
                    title: "Lens".into(),
                    note: "for Gmail".into(),
                    content: div()
                        .child(big(if waiting {
                            "Finish in your browser".into()
                        } else {
                            "Sign in to bring your mail in".into()
                        }))
                        .child(
                            div()
                                .mt(px(14.))
                                .flex()
                                .when(narrow, |this| this.flex_col().items_start())
                                .when(!narrow, Styled::items_center)
                                .gap(px(if narrow { 12. } else { 18. }))
                                .child(button)
                                .child(
                                    div()
                                        .min_w_0()
                                        .set(text::META)
                                        .when(narrow, |this| this.line_height(px(18.)))
                                        .text_color(colors.muted)
                                        .child(note),
                                ),
                        ),
                }
            }
            &Scene::FirstSync { done, total } => {
                let known = total > 0;
                let part = if known {
                    done as f32 / total as f32
                } else {
                    0.
                };
                let here = if known {
                    format!("{done} of {total} messages are here")
                } else {
                    "Asking Gmail for your mail".into()
                };
                Panel {
                    title: "First sync".into(),
                    note: "Newest first".into(),
                    content: div()
                        .child(
                            div()
                                .set(if narrow {
                                    text::SUBJECT_390
                                } else {
                                    text::SUBJECT
                                })
                                .child(here),
                        )
                        .child(
                            div()
                                .mt(px(14.))
                                .w_full()
                                .max_w(px(672.))
                                .h(px(8.))
                                .rounded(px(size::RADIUS_BAR))
                                .bg(colors.line)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(part))
                                        .rounded(px(size::RADIUS_BAR))
                                        .bg(colors.accent),
                                ),
                        )
                        .child(
                            soft(if self.list.has_nothing() {
                                "The newest messages show up first.".into()
                            } else {
                                "You can start now. Older mail keeps arriving behind you.".into()
                            })
                            .mt(px(12.)),
                        ),
                }
            }
            Scene::Stuck { title, reason } => Panel {
                title: "Lens".into(),
                note: "for Gmail".into(),
                content: div()
                    .child(big((*title).into()))
                    .child(soft(reason.clone()).mt(px(8.)).line_clamp(2)),
            },
            Scene::Empty | Scene::Message if self.elsewhere().is_some() => {
                let (title, details) = self.empty_place().unwrap_or_default();
                Panel {
                    title: self.place(),
                    note: "".into(),
                    content: div()
                        .child(big(title.into()))
                        .child(soft(details.into()).mt(px(8.)).line_clamp(2)),
                }
            }
            Scene::Empty | Scene::Message => {
                let unread = self.unread();
                let name = self.place();
                let next = self
                    .next_splits()
                    .find(|&ix| unread[ix] > 0)
                    .map(|ix| (self.mailbox.splits()[ix], unread[ix]));
                Panel {
                    title: name.clone(),
                    note: "0 unread".into(),
                    content: div()
                        .child(big(format!("Nothing left in {name}").into()))
                        .child(
                            soft(match next {
                                Some((next, unread)) => {
                                    format!("{next} has {unread} unread.").into()
                                }
                                None => "The other splits have nothing unread.".into(),
                            })
                            .mt(px(8.)),
                        ),
                }
            }
        }
    }

    fn render_panel(&self, panel: Panel, look: Look) -> Div {
        let Look { colors, layout } = look;
        let title = div().set(text::SENDER).child(panel.title);
        let note = div()
            .set(text::META)
            .text_color(colors.muted)
            .child(panel.note);
        let line = div().w_full().py(px(20.)).pr(layout.margin());
        if layout == Layout::Narrow {
            let top = div().flex().items_baseline().justify_between();
            return line
                .pl(px(24.))
                .child(top.child(title).child(note))
                .child(panel.content.mt(px(6.)));
        }
        line.flex()
            .child(
                div()
                    .flex_none()
                    .w(px(size::COLUMN_W))
                    .pl(px(24.))
                    .pr(px(12.))
                    .child(title)
                    .child(note),
            )
            .child(panel.content.flex_1().min_w_0())
    }

    // The list, or what takes its place

    pub fn render_body(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        if let Some(editor) = self.render_writing(look, cx) {
            return editor;
        }
        if let Some(goals) = self.render_goals(look, cx) {
            return goals;
        }
        if let Some(results) = self.render_results(look, cx) {
            return results;
        }
        if let Some(results) = self.render_search_results(look, cx) {
            return results;
        }
        let scene = self.scene();
        match scene {
            Scene::SignIn | Scene::WaitingForBrowser => self.render_lesson(look).into_any_element(),
            Scene::Message if self.reading => self.render_reader(look, cx),
            Scene::Empty | Scene::Stuck { .. } => div().flex_1().into_any_element(),
            _ => self.render_list(&scene, look, cx),
        }
    }

    /// What was found so far, while the words are typed.
    pub fn render_result_list(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        self.render_list(&Scene::Message, look, cx)
    }

    fn render_list(&self, scene: &Scene, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let missing = match scene {
            Scene::Message => 0,
            _ => STILL_COMING,
        };
        let rows = self.list.len();
        // The last row says whether that is all.
        let end = usize::from(*scene == Scene::Message && self.end_says().is_some());
        let list = uniform_list(
            "list",
            rows + missing + end,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                if end > 0 {
                    // Also for whoever only scrolls.
                    this.near_row(range.end, false, cx);
                }
                range
                    .map(|row| {
                        if row < rows {
                            this.render_row(row, look, cx)
                        } else if end > 0 {
                            this.render_end(look)
                        } else {
                            placeholder_row(row, look)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroller)
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(list)
            .vertical_scrollbar(&self.scroller)
            .into_any_element()
    }

    /// The splits and the other places, beside the list in a wide window.
    pub fn render_rail(&self, look: Look, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let scene = self.scene();
        let fresh = matches!(
            scene,
            Scene::SignIn | Scene::WaitingForBrowser | Scene::Stuck { .. }
        );
        if look.layout != Layout::Wide || fresh {
            return None;
        }
        let open = self.reading && !self.columns() && self.overlay.is_none() && !self.is_writing();
        let colors = match open {
            true => look.colors.on_well(),
            false => look.colors,
        };
        let look = Look { colors, ..look };
        let unread = self.unread();
        let away = self.is_away();
        let entry = |id: ElementId, here: bool| {
            div()
                .id(id)
                .relative()
                .h(px(size::ROW_H))
                .px(px(20.))
                .flex()
                .items_center()
                .gap(px(8.))
                .font_weight(if here {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if here { colors.text } else { colors.muted })
                .when(here, |this| {
                    this.bg(colors.raised).child(mark_current(&colors))
                })
                .when(!here, |this| {
                    this.hover(move |style| style.text_color(colors.text).bg(colors.hover))
                })
        };
        let key = |name: &'static str| {
            let key = bold(name).text_size(px(12.)).text_color(colors.accent);
            key.flex_none().ml_auto()
        };
        let next = self.next_splits().next().filter(|_| !away);
        let names = self.mailbox.splits();
        let splits = (0..names.len()).map(|ix| {
            entry(names[ix].into(), ix == self.list.split() && !away)
                .child(div().min_w_0().truncate().child(names[ix]))
                .when(unread[ix] > 0, |this| {
                    this.child(count(unread[ix], &colors))
                })
                .when(Some(ix) == next && !self.is_writing(), |this| {
                    this.child(key("Tab"))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_overlay(window, cx);
                    if !this.is_writing() {
                        this.show_split(ix, cx);
                    }
                }))
        });
        let splits: Vec<_> = splits.collect();
        let place = self.elsewhere().map(|_| {
            entry("place".into(), self.search.is_none())
                .child(div().min_w_0().truncate().child(name_of_place(self)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_overlay(window, cx);
                    if this.search.is_some() && !this.is_writing() {
                        this.leave_search(cx);
                    }
                }))
        });
        let search = self
            .search
            .is_some()
            .then(|| entry("searching".into(), true).child(div().truncate().child("Search")));
        let places = self.mailbox.has_mail().then(|| {
            entry("places".into(), false)
                .child("Other places")
                .child(key("G"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_overlay(window, cx);
                    if !this.is_writing() {
                        this.run(Command::Go, window, cx);
                    }
                }))
        });
        let rail = div()
            .flex_none()
            .w(px(size::RAIL_W))
            .h_full()
            .flex()
            .flex_col()
            .justify_between()
            .overflow_hidden()
            .id("rail")
            .on_scroll(cx.listener(|this, event, window, cx| this.wheel(event, window, cx)))
            .border_r_1()
            .border_color(colors.line)
            .when(open, |this| this.bg(colors.well))
            .child(
                div()
                    .children(splits)
                    .children(place)
                    .children(search)
                    .children(places),
            )
            .child(
                div()
                    .pl(px(20.))
                    .pr(px(12.))
                    .pb(px(14.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(colors.muted)
                    .when(self.notifications_off, |this| {
                        this.child(
                            div()
                                .id("notifications")
                                .pb(px(10.))
                                .cursor_pointer()
                                .child("Notifications are off")
                                .child(bold("Turn on").text_color(colors.accent))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run(Command::Notifications, window, cx);
                                })),
                        )
                    })
                    .children(self.render_state(look))
                    .when(
                        !self.list.is_empty()
                            && !self.first_sync
                            && !self.types_search()
                            && self.mailbox.status().is_some(),
                        |this| this.child(self.count_says()),
                    ),
            );
        Some(rail)
    }

    /// How this copy compares to Gmail.
    fn render_state(&self, look: Look) -> Vec<Div> {
        let colors = look.colors;
        let Mailbox::Live(live) = &self.mailbox else {
            return vec![];
        };
        let strong = |icon: Glyph, title: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(colors.text)
                .child(glyph(icon, size::ICON_SMALL, colors.text))
                .child(bold(title))
        };
        let last = live
            .synced
            .as_ref()
            .map(|at| div().child(format!("Last synced {at}")));
        match &live.status {
            Status::Syncing { done, total } if done < total => {
                vec![strong(Glyph::Download, "Downloading")]
            }
            Status::Failed(_) => std::iter::once(strong(Glyph::Offline, "Offline"))
                .chain(last)
                .collect(),
            Status::SignedOut { .. } | Status::WaitingForBrowser => {
                std::iter::once(strong(Glyph::Lock, "Signed out"))
                    .chain(last)
                    .collect()
            }
            _ => match &live.synced {
                Some(at) => vec![div().child(format!("Synced {at}"))],
                None => vec![div().child("Checking for mail")],
            },
        }
    }

    /// The keys to know, for someone who has yet to sign in.
    fn render_lesson(&self, look: Look) -> Div {
        const KEYS: &[(&str, &str, &str)] = &[
            ("J  K", "Move", "Down and up the list."),
            ("Enter", "Open", "Esc takes you back to the same place."),
            ("Space", "Scroll", "⇧ Space goes back up."),
            ("Tab", "Next split", "Primary, Updates, Promotions, Social."),
            ("/", "Search", "Finds mail on this Mac and in Gmail."),
            ("⌘K", "Anything else", "Shows the key for every command."),
        ];
        let Look { colors, layout } = look;
        let (key_width, name_width, start) = match layout {
            Layout::Wide | Layout::Medium => (size::COLUMN_W, 130., 24.),
            Layout::Narrow => (90., 0., 24.),
        };
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(KEYS.iter().map(|&(key, name, does)| {
                        let name = div().font_weight(FontWeight::SEMIBOLD).child(name);
                        let does = div().text_color(colors.muted).child(does);
                        let row = div()
                            .h(layout.row_height())
                            .pr(layout.margin())
                            .flex()
                            .items_center()
                            .child(
                                bold(key)
                                    .flex_none()
                                    .w(px(key_width))
                                    .pl(px(start))
                                    .text_color(colors.accent),
                            );
                        if layout == Layout::Narrow {
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(name)
                                    .child(does.text_size(px(13.)).truncate()),
                            )
                        } else {
                            row.child(name.flex_none().w(px(name_width)))
                                .child(does.min_w_0().truncate())
                        }
                    })),
            )
    }

    /// The bottom row: the keys that work here at its right end, and at the left where a link leads
    /// or what became of a file.
    pub fn render_foot(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let look = look.on_well();
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        // The editor has buttons, and needs the room more.
        if self.is_writing() && narrow {
            return None;
        }
        let foot = div()
            .flex_none()
            .h(px(size::KEY_BAR_H))
            .overflow_hidden()
            .bg(colors.well)
            .border_t_1()
            .border_color(colors.line)
            .flex()
            .items_center()
            .gap(px(24.))
            .pl(px(match layout {
                Layout::Wide => 20.,
                Layout::Medium => 24.,
                Layout::Narrow => 16.,
            }))
            .pr(layout.margin());
        let is_open = self.shows_message() && self.overlay.is_none() && !self.is_writing();
        let says = self.render_says(look).filter(|_| is_open);
        if narrow && let Some(says) = says {
            return Some(foot.child(says));
        }
        let hints: Vec<AnyElement> = if let Some(hints) = self.overlay_hints(cx) {
            let hints = hints.iter();
            hints
                .map(|&(key, name)| {
                    // Two keys at once are nothing to click on, so they must not look like it.
                    if keys::pressed(key).is_none() {
                        return key_and_name(key, name, look).px(px(4.)).into_any_element();
                    }
                    let hint = hint_box(key, key, name, look);
                    hint.on_click(press(key)).into_any_element()
                })
                .collect()
        } else {
            let mut hints = self.hints(cx);
            if narrow {
                // No room, and there is a button for it.
                hints.retain(|hint| hint.0 != "⌘I");
                if (1..5).contains(&hints.len()) && !self.types_search() {
                    hints.push(("⌘K", "Commands", Command::More));
                }
            }
            hints
                .into_iter()
                .map(|hint| self.render_hint(hint.0, hint, look, cx).into_any_element())
                .collect()
        };
        if hints.is_empty() {
            return None;
        }
        // What finds no room, as with large text, goes to a second line that nobody sees.
        let row = div()
            .h(px(28.))
            .overflow_hidden()
            .flex()
            .flex_wrap()
            .content_start()
            .gap_x(px(6.))
            .gap_y(px(12.));
        if narrow {
            return Some(foot.child(row.flex_1().min_w_0().justify_between().children(hints)));
        }
        let count = !self.list.is_empty()
            && !self.types_search()
            && !self.first_sync
            && !self.is_writing()
            && self.overlay.is_none()
            && layout == Layout::Medium;
        let left = says.unwrap_or_else(|| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .set(text::META)
                .text_color(colors.muted)
                .when(count, |this| this.child(self.count_says()))
        });
        let row = row.min_w_0().justify_end().children(hints);
        Some(foot.child(left).child(row))
    }
}

/// What stands above the list or the message is on this.
fn header_box(look: Look) -> Stateful<Div> {
    div()
        .id("header")
        .flex_none()
        .w_full()
        .bg(look.colors.raised)
        .border_b_1()
        .border_color(look.colors.line)
}

/// The place that a search went on top of, or the one in the list.
fn name_of_place(mail: &Mail) -> SharedString {
    mail.elsewhere().map_or_default(name_of)
}

/// Stands in for mail that is still on its way.
fn placeholder_row(at: usize, look: Look) -> AnyElement {
    let Look { colors, layout } = look;
    let bar = |width: f32| {
        div()
            .h(px(10.))
            .w(relative(width))
            .rounded(px(size::RADIUS_BAR))
            .bg(colors.line)
    };
    let (short, long) = [(0.64, 0.62), (0.51, 0.73), (0.72, 0.52), (0.57, 0.67)][at % 4];
    let row = div().h(layout.row_height()).w_full().flex();
    match layout {
        Layout::Narrow => row
            .flex_col()
            .justify_center()
            .gap(px(12.))
            .pl(px(24.))
            .pr(layout.margin())
            .child(bar(short / 2.))
            .child(bar(long)),
        _ => row
            .items_center()
            .pr(layout.margin())
            .child(
                div()
                    .flex_none()
                    .w(px(size::COLUMN_W))
                    .pl(px(24.))
                    .child(bar(short)),
            )
            .child(div().flex_1().child(bar(long))),
    }
    .into_any_element()
}
