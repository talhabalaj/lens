//! The window around the message: the line that the mail moves through, the rows above and below
//! it, the splits, and what is said about the state of the mailbox.

use std::ops::Range;

use gpui_kit::component::TitleBar;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::Status;

use crate::{
    Change, Mail,
    command::Command,
    compose::{self, draft_mark},
    links,
    mailbox::{Mailbox, Message},
    motion::Travel,
    places::name_of,
    theme::{Colors, Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text},
};

/// A key that works here, and what it does.
pub type Hint = (&'static str, &'static str, Command);

/// What the line shows when there is no command to type.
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

/// The parts of the line in every scene but a message.
struct Panel {
    title: SharedString,
    note: SharedString,
    head: SharedString,
    head_note: SharedString,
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
            this.bg(colors.gold)
                .child(glyph(Glyph::Check, 12., colors.on_gold))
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
    let most = if layout == Layout::Wide { 3 } else { 1 };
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
            .bg(colors.gold)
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

fn count(count: usize, colors: &Colors) -> Div {
    bold(count.to_string()).text_color(colors.text)
}

impl Mail {
    fn scene(&self) -> Scene {
        if self.search.is_some() && !self.visible.is_empty() {
            return Scene::Message;
        } else if self.search.is_some() {
            return Scene::Empty;
        }
        if self.elsewhere.is_some() {
            return match self.visible.is_empty() {
                true => Scene::Empty,
                false => Scene::Message,
            };
        }
        if self.messages.is_empty() {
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
        if self.visible.is_empty() {
            Scene::Empty
        } else {
            Scene::Message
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
        let (split, count) = (self.split, self.mailbox.splits().len());
        (1..count).map(move |by| (split + by) % count)
    }

    /// What the keys do on this screen. Only what works.
    fn hints(&self) -> Vec<Hint> {
        if self.shows_goals() {
            return vec![("Esc", "Cancel", Command::Back)];
        }
        if self.types_search() {
            return self.search_hints();
        }
        let scene = self.scene();
        let mut hints: Vec<Hint> = vec![];
        match scene {
            Scene::SignIn | Scene::WaitingForBrowser | Scene::Stuck { .. } => return hints,
            Scene::FirstSync { .. } if self.messages.is_empty() => return hints,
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
        hints.push(if self.reading {
            ("Esc", "Back", Command::Back)
        } else if selecting {
            ("Esc", "Clear", Command::Back)
        } else {
            ("Enter", "Open", Command::Open)
        });
        let current = self.current().map(|ix| &self.messages[ix].key);
        let has_draft = current.is_some_and(|key| self.desk.has_draft(key));
        if (self.reading || has_draft) && self.can_act() {
            let name = if has_draft { "Draft" } else { "Reply" };
            hints.push(("R", name, Command::Write(compose::Act::Reply)));
        }
        let conversation = self.reading && self.in_conversation();
        if conversation {
            hints.extend([
                ("Up Down", "Move", Command::Down),
                ("Enter", "Fold", Command::TogglePart),
                ("O", "All", Command::Unfold),
                if self.can_act() {
                    ("E", self.done_name(), Command::Done)
                } else {
                    ("J", "Next", Command::Next)
                },
            ]);
            return hints;
        }
        if self.can_act() {
            let unread = match selecting {
                true => self.visible.iter().any(|&ix| {
                    let message = &self.messages[ix];
                    message.unread && self.selection.has(&message.key)
                }),
                false => self.current().is_some_and(|ix| self.messages[ix].unread),
            };
            hints.extend([
                ("E", self.done_name(), Command::Done),
                ("S", "Star", Command::Star),
                ("L", "Label", Command::Label),
            ]);
            let name = if unread { "Read" } else { "Unread" };
            if !self.reading {
                hints.push(("U", name, Command::Unread));
            }
        } else {
            hints.push(("J", "Next", Command::Next));
            hints.push(("K", "Previous", Command::Previous));
            if self.reading {
                hints.push(("Space", "Scroll", Command::ScrollDown));
                hints.push(links::HINT);
            } else if self.mailbox.signed_out() {
                hints.push(("⌘I", "Sign in", Command::SignIn));
            }
        }
        hints
    }

    // The title bar

    pub fn render_title_bar(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let Look { colors, layout } = look;
        let scene = self.scene();
        let fresh = matches!(
            scene,
            Scene::SignIn | Scene::WaitingForBrowser | Scene::Stuck { .. }
        );
        // macOS draws its buttons in the same size and place whatever the text does.
        let lights = gpui_kit::px(size::TRAFFIC_LIGHTS_W);
        let left = match layout {
            _ if self.searched() => self.render_search_title(look),
            Layout::Wide => div()
                .flex_1()
                .min_w_0()
                .pl(px(size::RAIL_W + 20.) - lights)
                .children(self.render_notice(look, cx)),
            _ if fresh => div().flex_1(),
            _ => match self.render_place_title(look) {
                Some(title) => title,
                None => self.render_split_tabs(look, cx),
            },
        };
        TitleBar::new()
            .h(gpui_kit::px(size::TITLE_BAR_H))
            .flex_none()
            .bg(colors.ground)
            .border_color(colors.ground)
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
                    .gap(px(20.))
                    .set(text::KEY_NAME)
                    .child(left)
                    .when(
                        self.is_away() && !self.types_search() && !self.reading,
                        |this| {
                            this.child(self.render_hint(
                                "inbox",
                                ("Esc", "inbox", Command::Back),
                                look,
                                cx,
                            ))
                        },
                    )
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
                                ("⌘K", "commands", Command::More),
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
        let colors = look.colors;
        div()
            .id(id)
            .flex()
            .flex_none()
            .gap(px(4.))
            .set(text::KEY_NAME)
            .text_color(colors.muted)
            .hover(move |style| style.text_color(colors.text))
            .child(bold(key).text_color(colors.gold))
            .child(name)
            // The title bar would otherwise take the press as the start of a window drag.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| this.run(command, window, cx)))
    }

    fn render_split_tabs(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let unread = self.unread();
        let narrow = layout == Layout::Narrow;
        let shown: Vec<usize> = if narrow {
            std::iter::once(self.split)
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
                let active = ix == self.split;
                div()
                    .id(names[ix])
                    .flex()
                    .flex_none()
                    .gap(px(4.))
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
                                    .text_color(colors.gold),
                            )
                        },
                    )
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_compose(window, cx);
                        if !this.is_writing() {
                            this.show_split(ix, cx)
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
                    |this| this.flex_none(),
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

    /// The gold button. All it is needed for is signing in.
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
            .bg(colors.gold)
            .text_color(colors.on_gold)
            .set(text::BUTTON)
            .when(height < size::BUTTON_H, |this| this.text_size(px(13.)))
            .hover(move |style| style.bg(colors.gold_hover))
            .child(name)
            .child(bold(key).text_size(px(12.)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::SignIn, window, cx)))
    }

    // Above the line

    pub fn render_above(&mut self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let Look { colors, layout } = look;
        if self.scrolled
            && self.overlay.is_none()
            && !self.unsubscribing.is_busy()
            && !self.is_writing()
        {
            // Only what cannot wait.
            return self.render_outgoing(look, cx);
        }
        // The row next to the line is where the app speaks, when it has something to say.
        let slip = self.render_slip(look, cx);
        // A selection can wait here while an open message is changed, so it is always told.
        let slip = slip.map(|row| match self.acts_on_selection() {
            true => row.child(
                bold(format!("{} selected", self.selection.len()))
                    .flex_none()
                    .pl(px(16.))
                    .text_color(colors.gold),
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
        let (slip, second) = match slip {
            Some(slip) => (Some(slip), outgoing),
            None => (outgoing, None),
        };
        let slip = slip.or_else(|| {
            let notice = self.render_notice(look, cx);
            notice.filter(|_| layout != Layout::Wide).map(|notice| {
                notice
                    .h(px(size::ROW_H))
                    .pl(px(24.))
                    .pr(layout.margin())
                    .border_t_1()
                    .border_color(colors.line)
            })
        });
        // Mail between what the app says and the top of the window would only distract from it. The
        // line stays where it is.
        let shown = match self.scene() {
            Scene::Message if slip.is_none() => self.selected.min(layout.rows_above()),
            _ => 0,
        };
        let row_height = layout.row_height();
        let list_size = (row_height * shown, row_height);
        if std::mem::replace(&mut self.above_size, list_size) != list_size {
            self.above.scroll_to_item_strict(0, ScrollStrategy::Bottom);
        }
        Some(
            div()
                .flex_none()
                .h(row_height * layout.rows_above())
                .flex()
                .flex_col()
                .justify_end()
                .when(shown > 0, |this| {
                    this.child(
                        uniform_list(
                            "above",
                            self.selected,
                            cx.processor(move |this, range: Range<usize>, _, cx| {
                                // Counted from the line upwards.
                                range
                                    .filter_map(|up| this.selected.checked_sub(up + 1))
                                    .map(|row| this.render_row(row, look, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.above)
                        .y_flipped(true)
                        .flex_none()
                        .h(list_size.0)
                        .when(layout == Layout::Wide, |this| {
                            this.ml(px(size::RAIL_W - size::MARK_W))
                        }),
                    )
                })
                .children(second)
                .children(slip),
        )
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
                .pl(px(match layout {
                    Layout::Wide => size::RAIL_W + 20.,
                    _ => 24.,
                }))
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
            let start = if layout == Layout::Wide {
                size::RAIL_W + 20.
            } else {
                24.
            };
            return Some(
                div()
                    .flex_none()
                    .h(px(size::ROW_H))
                    .pl(px(start))
                    .pr(layout.margin())
                    .flex()
                    .items_center()
                    .gap(px(8.))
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
            .gap(px(8.))
            .text_color(colors.positive)
            .child(glyph(Glyph::Check, size::ICON, colors.positive))
            .child(bold(summary.clone()));
        let (start, sender_width) = match layout {
            Layout::Wide => (px(size::RAIL_W + 20.), px(size::SENDER_W - 20.)),
            Layout::Medium => (px(24.), px(size::SENDER_W_768 - 12.)),
            Layout::Narrow => (px(24.), px(0.)),
        };
        Some(
            div()
                .flex_none()
                .h(px(size::ROW_H))
                .pl(start)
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
        let Some(&ix) = self.visible.get(row) else {
            return div().h(layout.row_height()).into_any_element();
        };
        let message = &self.messages[ix];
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
        let selected = self.acts_on_selection() && self.selection.has(&message.key);
        let draft = self
            .desk
            .has_draft(&message.key)
            .then(|| draft_mark(&colors));
        let above = row < self.selected;
        let height = match layout {
            Layout::Narrow => size::ROW_H_NARROW,
            _ => size::ROW_H,
        };
        // The row that was on the line until now.
        let leaving = if row.abs_diff(self.selected) == 1 {
            self.travel.leaving(above)
        } else {
            0.
        };
        let line = div()
            .id(("row", row))
            .relative()
            .top(px(self.travel.row_offset(above, height)))
            .when(leaving > 0., |this| {
                this.bg(colors.hover.opacity(leaving))
                    .text_size(px(Travel::text_size(
                        text::ROW.size,
                        text::SENDER.size,
                        leaving,
                    )))
            })
            .w_full()
            .h(layout.row_height())
            .pr(layout.margin())
            .when(selected, |this| this.bg(colors.gold.opacity(0.14)))
            // A selected row keeps its colour under the mouse.
            .when(!selected, |this| {
                this.hover(move |style| style.bg(colors.hover))
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.hovered = Some(row);
                } else if this.hovered == Some(row) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if this.select_by_click(row, event.modifiers(), cx) {
                    return;
                }
                this.focus.focus(window, cx);
                this.close_overlay(window, cx);
                this.show_results(cx);
                this.move_to(row, cx);
                this.open_message(cx);
            }));
        let indent = self.indent(layout);
        if layout == Layout::Narrow {
            return line
                .pt(px(9.))
                .pl(px(24. + indent))
                .border_b_1()
                .border_color(colors.line)
                .children(self.render_mark(row, message, (8., 16.), look, cx))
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
        let (sender_width, start, dot_at, gap, time_width) = match layout {
            // The gap that follows is part of the column here, and not at the smaller width.
            Layout::Wide => (
                size::SENDER_W + size::MARK_W - 16.,
                row_start(layout),
                size::MARK_W,
                16.,
                size::TIME_W,
            ),
            _ => (size::SENDER_W_768, 24. + indent, 8., 12., size::TIME_W_768),
        };
        // While something is selected, "Done" on one row could mean that row or all of them.
        let hovered = self.hovered == Some(row) && self.can_act() && !self.acts_on_selection();
        let action = |name: &'static str, command: Command| {
            div()
                .id(name)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text)
                .hover(move |style| style.text_color(colors.gold))
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.act_on(row, command, window, cx);
                }))
        };
        let end = if hovered && layout == Layout::Wide {
            small(time_width)
                .gap(px(16.))
                .child(action(self.done_name(), Command::Done))
                .child(action("Star", Command::Star))
                .child(action("Label", Command::Label))
        } else {
            small(time_width).child(message.time.clone())
        };
        line.flex()
            .items_center()
            .gap(px(gap))
            .children(self.render_mark(row, message, (dot_at, 16.), look, cx))
            .child(
                div()
                    .flex_none()
                    .w(px(sender_width))
                    .pl(px(start))
                    .child(sender(message, &colors)),
            )
            .child(subject_run(message, &colors))
            .children(muted(message, &colors))
            .children(labels(message, layout, &colors))
            .children(draft)
            .children(star)
            .child(end)
            .into_any_element()
    }

    // The line

    pub fn render_line(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Look { colors, layout } = look;
        let small = self.scrolled
            && self.overlay.is_none()
            && !self.unsubscribing.is_busy()
            && !self.is_writing();
        let line = div()
            .flex_none()
            .w_full()
            .h(if small {
                px(size::LINE_H_SCROLLED)
            } else {
                self.writing_line_height(layout)
                    .unwrap_or(layout.line_height())
            })
            .overflow_hidden()
            .bg(colors.raised)
            .border_y_2()
            .border_color(colors.gold);
        if let Some(content) = self.render_writing_line(look, cx) {
            return line.child(content).into_any_element();
        }
        if let Some(content) = self.render_command_line(look, cx) {
            return line.child(content).into_any_element();
        }
        if let Some(content) = self.render_search_line(look, cx) {
            return line.child(content).into_any_element();
        }
        if let Some(content) = self.render_unsubscribe_line(look, cx) {
            return line.child(content).into_any_element();
        }
        let scene = self.scene();
        let Some(ix) = self.current().filter(|_| scene == Scene::Message) else {
            let panel = self.panel(&scene, look, cx);
            return line
                .child(self.render_panel(panel, look, cx))
                .into_any_element();
        };
        let message = &self.messages[ix];
        let content = if small {
            self.render_small_line(message, look, cx)
        } else if layout == Layout::Narrow {
            self.render_narrow_line(message, look, cx)
        } else {
            self.render_message_line(message, look, cx)
        };
        // With the mouse the line itself is the way in.
        let row = self.selected;
        line.id("line")
            .when(!self.reading, |this| {
                this.on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.hovered = over.then_some(row);
                    cx.notify();
                }))
                .on_click(cx.listener(
                    move |this, event: &ClickEvent, window, cx| {
                        if !this.select_by_click(row, event.modifiers(), cx) {
                            this.run(Command::Open, window, cx)
                        }
                    },
                ))
            })
            .child(content)
            .into_any_element()
    }

    /// What the list shows.
    pub fn place(&self) -> SharedString {
        match (&self.search, self.elsewhere()) {
            (Some(_), _) => "Search".into(),
            (None, Some(place)) => name_of(place),
            (None, None) => self.mailbox.splits()[self.split].into(),
        }
    }

    /// The split on the line, with how much is unread in it.
    fn render_split_cell(&self, look: Look) -> Div {
        if self.search.is_some() {
            return rail_cell("Search".into(), self.found(), &look.colors);
        }
        if self.elsewhere.is_some() {
            return rail_cell(self.place(), self.place_note(), &look.colors);
        }
        let unread = self.unread()[self.split];
        rail_cell(
            self.mailbox.splits()[self.split].into(),
            match unread {
                0 => "All read".into(),
                unread => format!("{unread} unread").into(),
            },
            &look.colors,
        )
    }

    fn render_message_line(&self, message: &Message, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let wide = layout == Layout::Wide;
        let meta = |content: SharedString| {
            div()
                .set(text::META)
                .truncate()
                .text_color(colors.muted)
                .child(content)
        };
        let shift = px(self.travel.offset(size::ROW_H));
        let dot_at = if wide { (0., 11.) } else { (8., 8.) };
        let who = div()
            .relative()
            .top(shift)
            .flex_none()
            .children(self.render_mark(self.selected, message, dot_at, look, cx))
            .child(
                div()
                    .set(text::SENDER)
                    .truncate()
                    .child(message.sender.clone()),
            )
            .map(|this| {
                if message.is_conversation() {
                    this.child(meta(message.others().into())).child(meta(
                        format!("{} messages, {}", message.parts.len(), message.time).into(),
                    ))
                } else {
                    this.child(meta(message.address.clone()))
                        .child(meta(message.full_time.clone()))
                }
            });
        let subject = div()
            .set(self.travel.growing(
                if wide {
                    text::SUBJECT
                } else {
                    text::SUBJECT_768
                },
                text::ROW,
            ))
            .child(message.subject.clone());
        let labels = div()
            .h(px(16.))
            .flex()
            .gap(px(16.))
            .overflow_hidden()
            .children(muted(message, &colors))
            .children(message.labels.iter().map(|name| label(name, &colors)))
            .when(message.starred, |this| {
                this.child(glyph(Glyph::Star, size::ICON_SMALL, colors.text))
            });
        if wide {
            return div()
                .size_full()
                .flex()
                .pt(px(15.))
                .pr(layout.margin())
                .child(self.render_split_cell(look))
                .child(
                    who.w(px(size::SENDER_W))
                        .pl(px(20.))
                        .pr(px(16.))
                        .pt(px(4.))
                        .children(None::<Div>),
                )
                .child(
                    div()
                        .relative()
                        .top(shift)
                        .flex_1()
                        .min_w_0()
                        .pr(px(24.))
                        .child(subject.truncate())
                        .child(
                            div()
                                .mt(px(6.))
                                .h(px(40.))
                                .child(self.render_preview(message, 2, look)),
                        )
                        .child(labels.mt(px(9.))),
                )
                .child(self.render_keys(look, cx));
        }
        div()
            .size_full()
            .flex()
            .pt(px(13.))
            .pr(layout.margin())
            .child(
                who.w(px(184.))
                    .pl(px(24. + self.indent(layout)))
                    .pr(px(12.))
                    .pt(px(1.)),
            )
            .child(
                div()
                    .relative()
                    .top(shift)
                    .flex_1()
                    .min_w_0()
                    .pr(px(16.))
                    .child(subject.line_clamp(2).text_ellipsis().max_h(px(48.)))
                    .child(
                        div()
                            .mt(px(4.))
                            .h(px(20.))
                            .child(self.render_preview(message, 1, look)),
                    )
                    .child(labels.mt(px(7.))),
            )
            .child(self.render_keys(look, cx))
    }

    /// What the message says. Once it is open, who it went to and what is attached.
    fn render_preview(&self, message: &Message, lines: usize, look: Look) -> Div {
        let colors = look.colors;
        let (recipients, files) = &self.details;
        let known = !recipients.is_empty() || !files.is_empty();
        if !self.reading || !known {
            return div()
                .text_color(colors.text_soft)
                .line_clamp(lines)
                .text_ellipsis()
                .child(message.snippet.clone());
        }
        let files = (!files.is_empty()).then(|| {
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .when(!message.is_conversation(), |this| {
                    this.child(glyph(Glyph::Clip, size::ICON_SMALL, colors.muted))
                })
                .child(div().min_w_0().truncate().child(files.clone()))
        });
        div()
            .flex()
            .when(lines > 1, |this| this.flex_col())
            .when(lines == 1, |this| this.gap(px(16.)))
            .text_color(colors.text_soft)
            .child(div().min_w_0().truncate().child(recipients.clone()))
            .children(files)
    }

    fn render_narrow_line(&self, message: &Message, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        div()
            .relative()
            .top(px(self.travel.offset(size::ROW_H_NARROW)))
            .size_full()
            .pt(px(12.))
            .pr(px(16.))
            .pl(px(24. + self.indent(look.layout)))
            .children(self.render_mark(self.selected, message, (8., 19.), look, cx))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .max_w(relative(0.6))
                            .flex_none()
                            .truncate()
                            .set(text::SENDER)
                            .child(message.sender.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .set(text::META)
                            .text_color(colors.muted)
                            .child(if message.is_conversation() {
                                let count = message.parts.len();
                                match message.others().as_str() {
                                    "" => format!("{count} messages").into(),
                                    others => format!("{others}, {count} messages").into(),
                                }
                            } else {
                                message.address.clone()
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(message.time.clone()),
                    ),
            )
            .child(
                div()
                    .mt(px(4.))
                    .set(self.travel.growing(text::SUBJECT_390, text::ROW))
                    .max_h(px(48.))
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(message.subject.clone()),
            )
            .child(
                div()
                    .mt(px(4.))
                    .max_h(px(40.))
                    .child(self.render_preview(message, 2, look)),
            )
            .child(
                div()
                    .mt(px(9.))
                    .flex()
                    .gap(px(16.))
                    .children(muted(message, &colors))
                    .children(
                        message
                            .labels
                            .iter()
                            .take(3)
                            .map(|name| label(name, &colors)),
                    )
                    .when(message.starred, |this| {
                        this.child(glyph(Glyph::Star, size::ICON_SMALL, colors.text))
                    }),
            )
    }

    /// Out of the way of a message that is being read.
    fn render_small_line(&self, message: &Message, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let bold = |content: SharedString| div().truncate().set(text::ROW_UNREAD).child(content);
        let line = div().size_full().flex().items_center().pr(layout.margin());
        let line = match layout {
            Layout::Wide => line
                .child(
                    bold(self.place())
                        .flex_none()
                        .w(px(size::RAIL_W))
                        .pl(px(20.)),
                )
                .child(
                    bold(message.sender.clone())
                        .flex_none()
                        .w(px(size::SENDER_W))
                        .pl(px(20.))
                        .pr(px(16.)),
                ),
            Layout::Medium => line.child(
                bold(message.sender.clone())
                    .flex_none()
                    .w(px(184.))
                    .pl(px(24.))
                    .pr(px(12.)),
            ),
            Layout::Narrow => line.pl(px(24.)),
        };
        line.child(bold(message.subject.clone()).flex_1().min_w_0())
            .when(layout != Layout::Narrow, |this| {
                this.child(div().flex().flex_none().pl(px(24.)).gap(px(16.)).children(
                    self.hints().into_iter().take(3).map(|hint| {
                        self.render_hint(hint.0, hint, look, cx)
                            .text_color(colors.text)
                    }),
                ))
            })
    }

    /// The keys that work here, at the end of the line.
    pub fn render_keys(&self, look: Look, cx: &mut Context<Self>) -> Div {
        key_column(&self.hints(), look, |hint, row| {
            let command = hint.2;
            row.id(hint.0)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.run(command, window, cx)
                }))
                .into_any_element()
        })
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
                    .border_color(colors.gold)
                    .rounded(px(size::RADIUS_BUTTON + 4.))
                    .child(button);
                Panel {
                    title: "Lens".into(),
                    note: "for Gmail".into(),
                    head: "Not signed in".into(),
                    head_note: "Works with one Gmail account".into(),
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
                                .when(!narrow, |this| this.items_center())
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
                    head: if known {
                        format!("{:.0}%", part * 100.).into()
                    } else {
                        "Starting".into()
                    },
                    head_note: "".into(),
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
                                        .bg(colors.gold),
                                ),
                        )
                        .child(
                            soft(if self.messages.is_empty() {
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
                head: "No mail yet".into(),
                head_note: "".into(),
                content: div()
                    .child(big((*title).into()))
                    .child(soft(reason.clone()).mt(px(8.)).line_clamp(2)),
            },
            Scene::Empty | Scene::Message if self.elsewhere().is_some() => {
                let (title, details) = self.empty_place().unwrap_or_default();
                Panel {
                    title: self.place(),
                    note: "".into(),
                    head: "".into(),
                    head_note: "".into(),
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
                    head: "Clear".into(),
                    head_note: "".into(),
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

    fn render_panel(&self, panel: Panel, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let note = |content: SharedString| {
            div()
                .set(text::META)
                .text_color(colors.muted)
                .child(content)
        };
        let clear = panel.head == "Clear";
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .set(text::SENDER)
            .when(clear, |this| {
                this.text_color(colors.positive).child(glyph(
                    Glyph::Check,
                    size::ICON,
                    colors.positive,
                ))
            })
            .child(panel.head);
        match layout {
            Layout::Wide => div()
                .size_full()
                .flex()
                .pt(px(15.))
                .pr(layout.margin())
                .child(rail_cell(panel.title, panel.note, &colors))
                .child(
                    div()
                        .flex_none()
                        .w(px(size::SENDER_W))
                        .pl(px(20.))
                        .pr(px(16.))
                        .pt(px(4.))
                        .child(head)
                        .child(note(panel.head_note)),
                )
                .child(panel.content.flex_1().min_w_0().pr(px(24.)))
                .child(self.render_keys(look, cx)),
            Layout::Medium => div()
                .size_full()
                .flex()
                .pt(px(13.))
                .pr(layout.margin())
                .child(
                    div()
                        .flex_none()
                        .w(px(184.))
                        .pl(px(24.))
                        .pr(px(12.))
                        .pt(px(1.))
                        .child(div().set(text::SENDER).child(panel.title))
                        .child(note(panel.note)),
                )
                .child(panel.content.flex_1().min_w_0().pr(px(16.)))
                .child(self.render_keys(look, cx)),
            Layout::Narrow => div()
                .size_full()
                .pt(px(12.))
                .pl(px(24.))
                .pr(layout.margin())
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .child(div().set(text::SENDER).child(panel.title))
                        .child(note(panel.note)),
                )
                .child(panel.content.mt(px(6.))),
        }
    }

    // Below the line

    pub fn render_below(&self, look: Look, window: Pixels, cx: &mut Context<Self>) -> Div {
        let layout = look.layout;
        let scene = self.scene();
        let below = div().flex_1().min_h_0().flex();
        if let Some(editor) = self.render_writing(look, cx) {
            return below
                .when(layout == Layout::Wide, |this| {
                    this.child(self.render_rail(look, cx))
                })
                .child(editor);
        }
        if let Some(goals) = self.render_goals(look, cx) {
            return below
                .when(layout == Layout::Wide, |this| {
                    this.child(self.render_rail(look, cx))
                })
                .child(goals);
        }
        if let Some(results) = self.render_results(look, cx) {
            return below
                .when(layout == Layout::Wide, |this| {
                    this.child(self.render_rail(look, cx))
                })
                .child(results);
        }
        if let Some(results) = self.render_search_results(look, cx) {
            return below
                .when(layout == Layout::Wide, |this| {
                    this.child(self.render_rail(look, cx))
                })
                .child(results);
        }
        if matches!(scene, Scene::SignIn | Scene::WaitingForBrowser) {
            return below.child(self.render_lesson(look));
        }
        if matches!(scene, Scene::Stuck { .. }) {
            return below;
        }
        if scene == Scene::Message && self.opening.is_some() {
            return self.render_parting(look, window, cx);
        }
        let open = scene == Scene::Message && self.reading;
        let below = below.when(open, |this| this.bg(look.colors.well));
        let content = match scene {
            Scene::Message if open => self.render_reader(look, cx),
            Scene::Empty => div().flex_1().into_any_element(),
            _ => self.render_list(&scene, look, cx),
        };
        below
            .when(layout == Layout::Wide, |this| {
                this.child(self.render_rail(look, cx))
            })
            .child(content)
    }

    /// The list on its way down, and the message in the space that it leaves. The message has its
    /// full height all along and is only covered, so that the page needs no new layout.
    fn render_parting(&self, look: Look, window: Pixels, cx: &mut Context<Self>) -> Div {
        let layout = look.layout;
        let around = gpui_kit::px(size::TITLE_BAR_H)
            + layout.row_height() * layout.rows_above()
            + layout.line_height();
        // The next message ends up as the bottom row, except where that has the keys.
        let foot = px(size::KEY_BAR_H);
        let space = window - around - foot;
        let next = if layout == Layout::Narrow {
            px(0.)
        } else {
            foot
        };
        let wide = layout == Layout::Wide;
        let layer = || div().absolute().left_0().w_full();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                layer()
                    .top(space * self.parted)
                    .h_full()
                    .flex()
                    .when(wide, |this| this.pl(px(size::RAIL_W)))
                    .child(self.render_list(&Scene::Message, look, cx)),
            )
            .child(
                layer()
                    .top_0()
                    .h(space * self.parted)
                    .overflow_hidden()
                    .bg(look.colors.well)
                    .child(
                        layer()
                            .top_0()
                            .h(space)
                            .flex()
                            .when(wide, |this| this.pl(px(size::RAIL_W)))
                            .child(self.render_reader(look, cx)),
                    ),
            )
            .when(wide, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h(space + next * (1. - self.parted))
                        .child(self.render_rail(look, cx)),
                )
            })
    }

    /// All of it is below the line, which is still the input.
    pub fn render_result_list(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        self.render_list(&Scene::Message, look, cx)
    }

    fn render_list(&self, scene: &Scene, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let (start, missing) = match scene {
            _ if self.types_search() => (0, 0),
            Scene::Message => (self.selected + 1, 0),
            _ => (0, STILL_COMING),
        };
        let rows = self.visible.len().saturating_sub(start);
        // The last row says whether that is all.
        let end = usize::from(*scene == Scene::Message && self.end_says().is_some());
        uniform_list(
            "below",
            rows + missing + end,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                if end > 0 {
                    // Also for whoever only scrolls.
                    this.near_row(start + range.end, false, cx);
                }
                range
                    .map(|down| {
                        if down < rows {
                            this.render_row(start + down, look, cx)
                        } else if end > 0 {
                            this.render_end(look)
                        } else {
                            placeholder_row(down, look)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.below)
        .when(look.layout == Layout::Wide, |this| {
            this.ml(px(-size::MARK_W))
        })
        .flex_1()
        .min_w_0()
        .h_full()
        .into_any_element()
    }

    fn render_rail(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = if self.reading && self.overlay.is_none() && !self.is_writing() {
            look.colors.on_well()
        } else {
            look.colors
        };
        let look = Look { colors, ..look };
        let unread = self.unread();
        let names = self.mailbox.splits();
        // The line has the active split, except when it shows progress.
        let on_line = !matches!(self.scene(), Scene::FirstSync { .. }) && !self.is_away();
        let splits: Vec<usize> = if on_line {
            self.next_splits().collect()
        } else {
            (0..names.len()).collect()
        };
        let muted = |content: SharedString| div().child(content);
        div()
            .flex_none()
            .w(px(size::RAIL_W))
            .h_full()
            .flex()
            .flex_col()
            .justify_between()
            .overflow_hidden()
            .child(
                div()
                    .children(splits.into_iter().enumerate().map(|(at, ix)| {
                        div()
                            .id(names[ix])
                            .h(px(size::ROW_H))
                            .pl(px(20.))
                            .pr(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.muted)
                            .hover(move |style| style.text_color(colors.text))
                            .child(div().min_w_0().truncate().child(names[ix]))
                            .when(unread[ix] > 0, |this| {
                                this.child(count(unread[ix], &colors))
                            })
                            .when(at == 0 && on_line && !self.is_writing(), |this| {
                                let key = bold("Tab").text_size(px(12.)).text_color(colors.gold);
                                this.child(key.flex_none().ml_auto())
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close_overlay(window, cx);
                                if !this.is_writing() {
                                    this.show_split(ix, cx)
                                }
                            }))
                    }))
                    .when(self.mailbox.has_mail(), |this| {
                        this.child(
                            div()
                                .id("places")
                                .h(px(size::ROW_H))
                                .px(px(20.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(colors.muted)
                                .hover(move |style| style.text_color(colors.text))
                                .child("Other places")
                                .child(bold("G").text_size(px(12.)).text_color(colors.gold))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_overlay(window, cx);
                                    if !this.is_writing() {
                                        this.run(Command::Go, window, cx)
                                    }
                                })),
                        )
                    }),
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
                                .child("Notifications are off")
                                .child(bold("Turn on").text_color(colors.gold))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run(Command::Notifications, window, cx)
                                })),
                        )
                    })
                    .children(self.render_state(look))
                    .when(
                        !self.visible.is_empty()
                            && (on_line || self.is_away() && !self.types_search())
                            && self.mailbox.status().is_some(),
                        |this| this.child(muted(self.count_says())),
                    ),
            )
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
            (
                "J  K",
                "Move",
                "The mail moves. This line stays where it is.",
            ),
            ("Enter", "Open", "Esc takes you back to the same place."),
            ("Space", "Scroll", "⇧ Space goes back up."),
            ("Tab", "Next split", "Primary, Updates, Promotions, Social."),
            ("/", "Search", "Finds mail on this Mac and in Gmail."),
            ("⌘K", "Anything else", "Shows the key for every command."),
        ];
        let Look { colors, layout } = look;
        let (key_width, name_width, start) = match layout {
            Layout::Wide => (size::SENDER_W, 160., 20.),
            Layout::Medium => (184., 130., 24.),
            Layout::Narrow => (90., 0., 24.),
        };
        div()
            .size_full()
            .flex()
            .when(layout == Layout::Wide, |this| {
                this.child(
                    div()
                        .flex_none()
                        .w(px(size::RAIL_W))
                        .pl(px(20.))
                        .pr(px(40.))
                        .pt(px(10.))
                        .text_color(colors.muted)
                        .child("The keys that do the work"),
                )
            })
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
                                    .text_color(colors.gold),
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

    /// The bottom row: the keys on a narrow window, or what comes after the open message.
    pub fn render_foot(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        if self.is_writing() {
            return None;
        }
        let Look { colors, layout } = look;
        let foot = div()
            .flex_none()
            .h(px(size::KEY_BAR_H))
            .overflow_hidden()
            .border_t_1()
            .border_color(colors.line)
            .flex()
            .items_center()
            .pr(layout.margin());
        let is_open = self.reading && self.opening.is_none() && self.overlay.is_none();
        if is_open && let Some(says) = self.render_says(look) {
            let start = if layout == Layout::Wide { 20. } else { 24. };
            return Some(foot.pl(px(start)).child(says));
        }
        if layout == Layout::Narrow {
            // What finds no room, as with large text, goes to a second line that nobody sees.
            let row = div()
                .w_full()
                .h(px(20.))
                .overflow_hidden()
                .flex()
                .flex_wrap()
                .content_start()
                .justify_between()
                .gap_x(px(10.))
                .gap_y(px(8.));
            let bar = |hints: Vec<AnyElement>| foot.pl(px(24.)).child(row.children(hints));
            if let Some(hints) = self.overlay_hints(cx) {
                return Some(bar(hints
                    .iter()
                    .map(|&(key, name)| {
                        div()
                            .flex()
                            .gap(px(4.))
                            .set(text::KEY_NAME)
                            .text_color(colors.muted)
                            .child(bold(key).text_color(colors.gold))
                            .child(name.to_lowercase())
                            .into_any_element()
                    })
                    .collect()));
            }
            let mut hints = self.hints();
            // No room, and there are other ways: a button to sign in, the wheel to scroll, and links
            // to click.
            hints.retain(|hint| !matches!(hint.0, "⌘I" | "Space" | "V"));
            if hints.is_empty() {
                return None;
            }
            if hints.len() < 5 && !self.types_search() && !hints.iter().any(|hint| hint.0 == "⌘K")
            {
                hints.push(("⌘K", "Commands", Command::More));
            }
            return Some(bar(hints
                .into_iter()
                .map(|(key, name, command)| {
                    self.render_hint(key, (key, "", command), look, cx)
                        .child(name.to_lowercase())
                        .into_any_element()
                })
                .collect()));
        }
        if !self.reading
            || self.opening.is_some()
            || self.overlay.is_some()
            || self.shows_goals()
            || self.scene() != Scene::Message
        {
            return None;
        }
        let wide = layout == Layout::Wide;
        let next = self.visible.get(self.selected + 1);
        let next = next.map(|&ix| &self.messages[ix]);
        Some(
            foot.child(
                div()
                    .flex_none()
                    .w(px(if wide { size::RAIL_W } else { 76. }))
                    .pl(px(if wide { 20. } else { 24. }))
                    .when(next.is_some(), |this| {
                        this.child(self.render_hint("next", ("J", "next", Command::Next), look, cx))
                    }),
            )
            .child(match next {
                None => div()
                    .pl(px(if wide { 20. } else { 0. }))
                    .text_color(colors.muted)
                    .child(match self.end_says().filter(|_| self.is_partial()) {
                        Some(says) => says,
                        None => format!("This is the last message in {}", self.place()),
                    }),
                Some(message) => div()
                    .relative()
                    .top(px(self.travel.offset(size::KEY_BAR_H)))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(size::SENDER_W))
                            .when(wide, |this| this.w(px(size::SENDER_W)).pl(px(20.)))
                            .pr(px(16.))
                            .child(sender(message, &colors)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if wide { colors.text } else { colors.muted })
                            .child(message.subject.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .pl(px(16.))
                            .set(text::SMALL)
                            .text_color(colors.muted)
                            .child(message.time.clone()),
                    ),
            }),
        )
    }
}

fn rail_cell(title: SharedString, note: SharedString, colors: &Colors) -> Div {
    div()
        .flex_none()
        .w(px(size::RAIL_W))
        .pl(px(20.))
        .pr(px(8.))
        .child(div().set(text::SPLIT).truncate().child(title))
        .child(div().set(text::META).text_color(colors.muted).child(note))
}

/// Keys and their names under each other, with the keys lined up along their right edge.
pub fn key_column<T>(hints: &[T], look: Look, mut finish: impl FnMut(&T, Div) -> AnyElement) -> Div
where
    T: KeyName,
{
    let colors = look.colors;
    let long = hints
        .iter()
        .any(|hint| hint.key().len() > 5 || hint.key().contains(' '));
    let (width, key_width) = match look.layout {
        _ if hints.is_empty() => (0., 0.),
        _ if long => (size::KEY_COLUMN_W_LONG, 64.),
        Layout::Wide => (size::KEY_COLUMN_W, 40.),
        _ => (size::KEY_COLUMN_W_768, 40.),
    };
    let rows: Vec<_> = hints
        .iter()
        .map(|hint| {
            let row = div()
                .flex()
                .gap(px(10.))
                .whitespace_nowrap()
                .child(
                    bold(hint.key())
                        .flex_none()
                        .w(px(key_width))
                        .text_right()
                        .text_color(colors.gold),
                )
                .child(hint.name());
            finish(hint, row)
        })
        .collect();
    div()
        .flex_none()
        .w(px(width))
        .mt(px(-6.))
        .set(text::KEY_NAME)
        .children(rows)
}

pub trait KeyName {
    fn key(&self) -> &'static str;
    fn name(&self) -> &'static str;
}

impl KeyName for Hint {
    fn key(&self) -> &'static str {
        self.0
    }
    fn name(&self) -> &'static str {
        self.1
    }
}

impl KeyName for (&'static str, &'static str) {
    fn key(&self) -> &'static str {
        self.0
    }
    fn name(&self) -> &'static str {
        self.1
    }
}

/// Stands in for mail that is still on its way.
/// Where the text of a row begins.
pub fn row_start(layout: Layout) -> f32 {
    match layout {
        Layout::Wide => 20. + size::MARK_W,
        _ => 24.,
    }
}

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
                    .w(px(if layout == Layout::Wide {
                        size::SENDER_W + size::MARK_W
                    } else {
                        184.
                    }))
                    .pl(px(row_start(layout)))
                    .child(bar(short)),
            )
            .child(div().flex_1().child(bar(long))),
    }
    .into_any_element()
}
