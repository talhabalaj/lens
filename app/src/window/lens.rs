//! The window around the message: the list of mail, the splits beside it, what stands above an open
//! message, the row with the keys, and what is said about the state of the mailbox.

use std::ops::Range;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::Status;

use crate::{
    Change, Mail,
    command::Command,
    compose::draft_mark,
    glass::{Sheet, symbol},
    keys, loading,
    mailbox::{Mailbox, Message},
    places::name_of,
    theme::{Colors, Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text},
    toolbar::tip,
};

/// A key that works here, and what it does.
pub type Hint = (&'static str, &'static str, Command);

/// What the window is about, apart from what is typed.
#[derive(Clone, PartialEq)]
pub enum Scene {
    Message,
    /// Nothing left in this split.
    Empty,
    /// Nothing is here yet, but Gmail was asked.
    Getting,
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
/// More than fit in a window.
const FULL: usize = 60;

pub fn bold(content: impl Into<SharedString>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .child(content.into())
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
        font_weight: message.unread.then_some(FontWeight::SEMIBOLD),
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
                .when(message.unread, |this| {
                    this.font_weight(FontWeight::SEMIBOLD)
                })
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

/// Lies under a row and is a little smaller than it, as Apple's apps mark rows.
pub fn under(color: Hsla) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(size::ROW_GAP))
        .right(px(size::ROW_GAP))
        .rounded(px(size::RADIUS_ROW))
        .bg(color)
}

/// The mark of the row that the keys are about.
pub fn mark_current(colors: &Colors) -> Div {
    under(colors.accent.opacity(0.16))
}

/// The mark of the one under the mouse. Its row has to be a group with the name "row".
pub fn mark_hovered(colors: &Colors) -> Div {
    let color = colors.fill();
    under(transparent_black()).group_hover("row", move |style| style.bg(color))
}

/// The first letters of the first and the last word of a name.
pub fn initials(name: &str) -> String {
    let letters = name.split_whitespace().filter_map(|word| {
        let mut letters = word.chars().filter(|it| it.is_alphanumeric());
        letters.next()
    });
    let mut letters: Vec<char> = letters.collect();
    if letters.len() > 2 {
        letters.drain(1..letters.len() - 1);
    }
    letters.iter().flat_map(|it| it.to_uppercase()).collect()
}

/// The place of a picture. Lens asks nobody for one, because that would tell who writes here.
pub fn avatar(name: &str, side: f32, colors: &Colors) -> Div {
    div()
        .flex_none()
        .size(px(side))
        .rounded_full()
        .bg(colors.face)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(side * 0.4))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(white())
        .child(initials(name))
}

/// What an open message lies on.
pub fn behind(message: &Message, colors: &Colors) -> Hsla {
    match message.is_conversation() {
        true => colors.well,
        false => colors.raised,
    }
}

/// What covers an end of the list, which therefore begins or ends further in.
#[derive(Clone, Copy, Default)]
pub struct Covered {
    /// The toolbar.
    pub top: bool,
    /// What the app says.
    pub bottom: bool,
}

/// Puts a button at the end of a line. It keeps the same distance from three sides.
pub fn with_button(line: Div, button: Stateful<Div>) -> Div {
    line.pr(px((size::SLIP_H - size::HINT_H) / 2.))
        .child(button)
}

/// One line of what the app says at the bottom.
pub fn news_line() -> Div {
    div()
        .h(px(size::SLIP_H))
        .px(px(18.))
        .flex()
        .items_center()
        .gap(px(10.))
}

/// Does what this key does at the moment.
pub fn press_key(key: &'static str, window: &Window, cx: &mut App) {
    if let Ok(press) = Keystroke::parse(key) {
        window.defer(cx, move |window, cx| {
            window.dispatch_keystroke(press, cx);
        });
    }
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
        .gap(px(6.))
        .set(text::KEY_NAME)
        .text_color(colors.text_soft)
        .when(!name.is_empty(), |this| this.child(name))
        .when(!key.is_empty(), |this| {
            // After the name and fainter, as in the menus of the Mac.
            this.child(div().text_color(colors.muted).child(keys::sign(key)))
        })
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
            8.
        } else {
            10.
        }))
        .rounded_full()
        .bg(colors.fill())
        .role(Role::Button)
        .aria_label(if name.is_empty() { key } else { name })
        .cursor_pointer()
        .hover(move |style| style.text_color(colors.text).bg(colors.fill_hover()))
        .active(move |style| style.bg(colors.text.opacity(0.2)))
        // A field would lose the keyboard.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// A hint that presses its key, whatever that means at the moment.
pub fn key_hint(key: &'static str, name: &'static str, look: Look) -> AnyElement {
    // Two keys at once are nothing to click on, so they must not look like it.
    if keys::pressed(key).is_none() {
        return key_and_name(key, name, look).px(px(4.)).into_any_element();
    }
    let hint = hint_box(key, key, name, look);
    hint.on_click(press(key)).into_any_element()
}

impl Mail {
    /// The current one is a conversation, whose messages are on cards.
    pub fn shows_cards(&self) -> bool {
        self.current().is_some_and(Message::is_conversation)
    }

    /// What the open message lies on.
    pub fn behind_page(&self, colors: &Colors) -> Hsla {
        self.current()
            .map_or(colors.raised, |message| behind(message, colors))
    }

    pub fn scene(&self) -> Scene {
        if self.search.is_some() && !self.list.is_empty() {
            return Scene::Message;
        } else if self.search.is_some() {
            return Scene::Empty;
        }
        if self.elsewhere.is_some() {
            return match self.list.is_empty() {
                true if self.is_getting_place() => Scene::Getting,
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
            // Before anything is typed there are only examples of what can be.
            && !self.shows_examples()
            && self.scene() == Scene::Message
    }

    /// The same, and nothing covers them.
    pub fn shows_columns(&self) -> bool {
        self.columns()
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
    pub fn next_splits(&self) -> impl Iterator<Item = usize> {
        let (split, count) = (self.list.split(), self.mailbox.splits().len());
        (1..count).map(move |by| (split + by) % count)
    }

    /// A key and its name on one line.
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
                        .mr(px(-10.))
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
            .child(div().opacity(0.75).child(keys::sign(key)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::SignIn, window, cx)))
    }

    // Below the list

    /// Where the app speaks, when it has something to say: a capsule of glass that floats over the
    /// mail, with a line for each thing. The list and the page of a message end further up, so
    /// it never hides their end.
    pub fn render_news(&self, look: Look, cx: &mut Context<Self>) -> Option<Deferred> {
        let slip = self.render_slip(look, cx);
        // A mail about to leave stays in sight, whatever else is done meanwhile.
        let leaving = self.desk.is_counting() && self.failure.is_none();
        let outgoing = (slip.is_none() || leaving).then(|| self.render_outgoing(look, cx));
        let outgoing = outgoing.flatten();
        // There is room for one line only.
        let slip = slip.filter(|_| outgoing.is_none() || look.layout != Layout::Narrow);
        let mut lines: Vec<_> = outgoing.into_iter().chain(slip).collect();
        if lines.is_empty() {
            lines.push(news_line().child(self.render_notice(look, cx)?));
        }
        let glass = Sheet::show(self.slip_glass.as_ref(), size::SLIP_H / 2., &look.colors);
        let capsule = div()
            .id("slip")
            .relative()
            .occlude()
            .min_w_0()
            .max_w(px(size::SLIP_W))
            .child(glass)
            .child(div().relative().flex().flex_col().children(lines));
        // Only what is deferred is drawn above the page of a message.
        Some(deferred(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(size::SLIP_GAP))
                .px(px(size::SLIP_GAP))
                .flex()
                .justify_center()
                .child(capsule),
        ))
    }

    /// Confirms the last change, for a while.
    fn render_slip(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let colors = look.colors;
        if let Some(slip) = self.render_unsubscribe_slip(look) {
            return Some(slip);
        }
        self.slip.as_ref()?;
        let row = news_line();
        if let Some(failure) = &self.failure {
            let failure = bold(failure.clone()).min_w_0().truncate();
            return Some(row.text_color(colors.negative).child(failure));
        }
        let check = glyph(Glyph::Check, size::ICON, colors.positive);
        if let Some(news) = &self.desk.news {
            let undo = ("Z", "Undo", Command::Undo);
            return Some(
                row.text_color(colors.positive)
                    .child(check)
                    .child(bold(news.clone()).flex_1().min_w_0().truncate())
                    .when(self.can_take_back(), |this| {
                        with_button(this, self.render_hint("undo-writing", undo, look, cx))
                    }),
            );
        }
        let Change { summary, about, .. } = self.last.as_ref()?;
        let summary = bold(summary.clone()).text_color(colors.positive);
        let about = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(colors.text_soft)
            .child(about.clone());
        let undo = self.render_hint("undo", ("Z", "Undo", Command::Undo), look, cx);
        let row = row.child(check).child(summary.flex_none()).child(about);
        Some(with_button(row, undo))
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
        };
        let selected = self.acts_on_selection() && self.list.is_selected(&message.key);
        let draft = self.desk.has_draft(&message.key);
        // While mail still arrives for the first time, there is nothing to choose yet.
        let current = row == self.list.at() && !self.first_sync;
        let selecting = self.acts_on_selection();
        // Gray while the keys are about something else, such as the message beside the list.
        let strong = current && !selecting && !self.reading && !self.types_search();
        // Those keep their colour under the mouse.
        let hovers = !selected && !current && self.hovered == Some(row);
        let plain = colors;
        let colors = if strong { colors.on_accent() } else { colors };
        let small = |width: f32| small(width).text_color(colors.muted);
        let star = message
            .starred
            .then(|| glyph(Glyph::Star, size::ICON_SMALL, colors.accent));
        let draft = draft.then(|| draft_mark(&colors));
        let back = if strong {
            Some(plain.accent)
        } else if selected {
            Some(plain.accent.opacity(0.18))
        } else if current && !selecting {
            Some(plain.line)
        } else if hovers {
            Some(plain.hover)
        } else {
            None
        };
        let line = div()
            .id(("row", row))
            .relative()
            .w_full()
            .h(layout.row_height())
            .pr(layout.margin())
            .text_color(colors.text)
            .children(back.map(under))
            // What is current matters less than what is selected, but the keys still start here.
            .when(current && selecting, |this| {
                let ring = under(transparent_black());
                this.child(ring.border_2().border_color(plain.accent))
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
            let next_is_current = row + 1 == self.list.at();
            let line_below = back.is_none() && !next_is_current;
            return line
                .pt(px(9.))
                .pl(px(size::SENDER_LEFT))
                .when(line_below, |this| {
                    this.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(px(size::SENDER_LEFT))
                            .right(px(size::ROW_GAP))
                            .h(gpui_kit::px(1.))
                            .bg(colors.line),
                    )
                })
                .children(self.render_mark(row, message, Look { colors, ..look }, cx))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(sender(message, &colors)),
                        )
                        .children(muted(message, &colors))
                        .children(draft)
                        .children(star)
                        .child(small(0.).child(message.time.clone())),
                )
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(message.subject.clone()),
                        )
                        .children(labels(message, layout, &colors)),
                )
                .child(
                    div()
                        .relative()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .truncate()
                        .text_color(colors.muted)
                        .child(message.snippet.clone()),
                )
                .into_any_element();
        }
        // While something is selected, "Done" on one row could mean that row or all of them.
        let hovered = self.hovered == Some(row) && self.can_do(Command::Trash) && !selecting;
        let can_act = self.can_act();
        let action = |icon: &'static str, name: &'static str, key, command: Command| {
            div()
                .id(name)
                // As high as the row and without gaps, because next to it a click opens the mail.
                .h(px(size::ROW_H))
                .w(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded(px(size::RADIUS_ROW))
                .role(Role::Button)
                .aria_label(name)
                .hover(move |style| style.bg(colors.fill_hover()))
                .child(symbol(icon, 14., 20., colors.text))
                .tooltip(tip(
                    name,
                    key,
                    Look {
                        colors: plain,
                        ..look
                    },
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.act_on(row, command, window, cx);
                }))
        };
        // They lie over the end of the row, so that nothing in it moves when the mouse comes.
        let actions = back.filter(|_| hovered).map(|behind| {
            let star = if message.starred { "star.fill" } else { "star" };
            div()
                .absolute()
                .top_0()
                .right(px(size::ROW_GAP))
                .flex()
                .pr(px(4.))
                .bg(behind)
                .rounded_r(px(size::RADIUS_ROW))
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
                .when(can_act, |this| {
                    let (icon, name) = (self.done_icon(), self.done_name());
                    this.child(action(icon, name, "E", Command::Done))
                        .child(action(star, "Star", "S", Command::Star))
                        .child(action("tag", "Label", "L", Command::Label))
                })
                .child(action("trash", self.trash_name(), "Delete", Command::Trash))
        });
        line.flex()
            .items_center()
            .gap(px(12.))
            .children(self.render_mark(row, message, Look { colors, ..look }, cx))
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

    /// The field of what is searched for, the open message, or why there is no mail.
    /// The list itself needs nothing above it.
    pub fn render_header(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let header = header_box(look);
        let typed = {
            // Beside a message it is above the list only.
            let line = self.render_search_line(look, cx);
            line.filter(|_| !(self.beside.is_some() && self.shows_columns()))
        };
        if let Some(content) = typed.or_else(|| self.render_unsubscribe_line(look, cx)) {
            return Some(header.child(content).into_any_element());
        }
        let scene = self.scene();
        if scene == Scene::Getting {
            // The title and the rows to come say it all.
            return None;
        }
        let Some(message) = self.current().filter(|_| scene == Scene::Message) else {
            let panel = self.panel(&scene, look, cx);
            let content = self.render_panel(panel, look);
            return Some(header.child(content).into_any_element());
        };
        if !self.reading || self.columns() {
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
        header_box(look)
            .when(message.is_conversation(), |this| {
                // The cards of its messages follow, so there is no line.
                this.bg(look.colors.well).border_b_0()
            })
            .child(match message.is_conversation() {
                true => self.render_conversation_header(message, look),
                false => self.render_message_header(message, look),
            })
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
        splits: bool,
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
            .when(!self.covered.top, |this| this.pt(px(size::TITLE_BAR_H)))
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(colors.line)
            .children(splits.then(|| self.render_split_tabs(rows, cx)))
            .children(self.render_search_line(rows, cx))
            .child(div().flex_1().min_h_0().flex().child(self.render_list(
                &Scene::Message,
                rows,
                cx,
            )));
        let look = Look { layout, ..look };
        let page = div().flex_1().min_h_0().w_full().flex();
        let reader = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .pt(px(size::TITLE_BAR_H))
            .flex()
            .flex_col()
            .bg(behind(message, &colors))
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

    /// What the conversation is about. Each of its messages says on its card who wrote it.
    fn render_conversation_header(&self, message: &Message, look: Look) -> Div {
        let colors = look.colors;
        let count = format!("{} messages", message.parts.len());
        let since = match self.shows_message() {
            true => self.details.1.replacen("Since", "since", 1),
            false => String::new(),
        };
        let says = match since.is_empty() {
            true => count,
            false => format!("{count} {since}"),
        };
        let meta = div().set(text::META).text_color(colors.muted);
        div()
            .w_full()
            .pt(px(6.))
            .pb(px(6.))
            .px(px(28.))
            .child(
                div()
                    .set(text::SENDER)
                    .truncate()
                    .child(message.subject.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .overflow_hidden()
                    .child(meta.min_w_0().truncate().child(says))
                    .children(muted(message, &colors))
                    .children(message.labels.iter().map(|name| label(name, &colors)))
                    .when(message.starred, |this| {
                        this.child(glyph(Glyph::Star, size::ICON_SMALL, colors.accent))
                    }),
            )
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
        let about = message.address.clone();
        let when = match narrow {
            true => message.time.clone(),
            false => message.full_time.clone(),
        };
        // Once it is open, who it went to and what is attached.
        let (recipients, files) = match self.shows_message() {
            true => self.details.clone(),
            false => Default::default(),
        };
        let details = !recipients.is_empty()
            || !files.is_empty()
            || !message.labels.is_empty()
            || message.starred
            || message.muted;
        let details = details.then(|| {
            div()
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
                        .child(glyph(Glyph::Clip, size::ICON_SMALL, colors.muted))
                        .child(meta(files))
                }))
                .children(muted(message, &colors))
                .children(message.labels.iter().map(|name| label(name, &colors)))
                .when(message.starred, |this| {
                    this.child(glyph(Glyph::Star, size::ICON_SMALL, colors.text))
                })
        });
        let subject = div()
            .set(if narrow {
                text::SUBJECT_390
            } else {
                text::SUBJECT
            })
            .line_clamp(2)
            .text_ellipsis()
            .child(message.subject.clone());
        let who = div()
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
            .child(meta(when).flex_none());
        div()
            .w_full()
            .pt(px(8.))
            .pb(px(12.))
            .pl(px(24.))
            .pr(px(if narrow { 16. } else { 24. }))
            .child(subject)
            .child(
                div()
                    .mt(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(avatar(&message.sender, size::AVATAR, &colors))
                    .child(div().flex_1().min_w_0().child(who).children(details)),
            )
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
            div()
                .set(style)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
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
                        )
                        .when(!self.list.has_nothing(), |this| {
                            let start = ("Enter", "Start", Command::Open);
                            let start = self.render_hint("start", start, look, cx);
                            this.child(div().flex().mt(px(12.)).child(start))
                        }),
                }
            }
            Scene::Stuck { title, reason } => Panel {
                title: "Lens".into(),
                note: "for Gmail".into(),
                content: div()
                    .child(big((*title).into()))
                    .child(soft(reason.clone()).mt(px(8.)).line_clamp(2)),
            },
            Scene::Empty | Scene::Getting | Scene::Message if self.elsewhere().is_some() => {
                let (title, details) = self.empty_place().unwrap_or_default();
                Panel {
                    title: self.place(),
                    note: "".into(),
                    content: div()
                        .child(big(title.into()))
                        .child(soft(details.into()).mt(px(8.)).line_clamp(2)),
                }
            }
            Scene::Empty | Scene::Getting | Scene::Message => {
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
        if let Some(results) = self.render_search_results(look, cx) {
            return results;
        }
        let scene = self.scene();
        match scene {
            Scene::SignIn | Scene::WaitingForBrowser => self.render_lesson(look).into_any_element(),
            Scene::Message if self.reading => self.render_reader(look, cx),
            Scene::Empty | Scene::Stuck { .. } => div().flex_1().into_any_element(),
            // Where the list will be when it is here.
            Scene::Getting if self.beside.is_some() => {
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
                    .border_color(look.colors.line)
                    .child(self.render_list(&scene, rows, cx));
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .child(list)
                    .into_any_element()
            }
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
            Scene::Getting => FULL,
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
                            placeholder_row(row, look, cx)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroller)
        .size_full();
        let Covered { top, bottom } = self.covered;
        let ground = look.colors.ground;
        // Rows fade out toward the title, which is on them without any ground of its own.
        let fade = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(size::TITLE_BAR_H))
            .block_mouse_except_scroll()
            .bg(linear_gradient(
                180.,
                linear_color_stop(ground.opacity(0.97), 0.82),
                linear_color_stop(ground.opacity(0.), 1.),
            ));
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                list.when(top, |this| this.pt(px(size::TITLE_BAR_H)))
                    .when(bottom, |this| {
                        this.pb(px(size::SLIP_H + 2. * size::SLIP_GAP))
                    }),
            )
            .vertical_scrollbar(&self.scroller)
            .when(top, |this| this.child(fade))
            .into_any_element()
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

/// Stands in for mail that is still on its way, with everything where the row will have it.
fn placeholder_row(at: usize, look: Look, cx: &App) -> AnyElement {
    let Look { colors, layout } = look;
    let bar = |width: f32| loading::bar(10., at, &colors, cx).w(relative(width));
    let time = || loading::bar(8., at, &colors, cx).flex_none().w(px(30.));
    let (short, long) = [(0.64, 0.62), (0.51, 0.73), (0.72, 0.52), (0.57, 0.67)][at % 4];
    let row = div().h(layout.row_height()).w_full().flex();
    match layout {
        Layout::Narrow => row
            .flex_col()
            .justify_center()
            .gap(px(11.))
            .pl(px(size::SENDER_LEFT))
            .pr(layout.margin())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(bar(short * 0.7))
                    .child(time()),
            )
            .child(bar(long))
            .child(bar(long * 1.3)),
        _ => row
            .items_center()
            .pr(layout.margin())
            .child(
                div()
                    .flex_none()
                    .w(px(size::COLUMN_W))
                    .pl(px(size::SENDER_LEFT))
                    .child(bar(short)),
            )
            .child(div().flex_1().child(bar(long)))
            .child(time()),
    }
    .into_any_element()
}
