//! The sidebar of a wide window: the splits of the inbox, the other places, and how this copy of the
//! mail compares to Gmail.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Place, Status};

use crate::{
    Mail,
    command::Command,
    glass::{Sidebar, symbol},
    keys,
    lens::bold,
    mailbox::Mailbox,
    places::{GOALS, Goal, name_of},
    theme::{Glyph, Look, Typeset as _, glyph, px},
    tokens::{size, text},
};

pub fn icon_of_split(name: &str) -> &'static str {
    match name {
        "Updates" => "bell",
        "Promotions" => "megaphone",
        "Social" | "Team" => "person.2",
        "Newsletters" => "newspaper",
        "Other" => "tray.2",
        _ => "tray",
    }
}

fn icon_of(goal: Goal) -> &'static str {
    match goal {
        Goal::Inbox => "tray",
        Goal::Starred => "star",
        Goal::Sent => "paperplane",
        Goal::Drafts => "doc",
        Goal::All => "archivebox",
        Goal::Label => "tag",
        Goal::Spam => "xmark.bin",
        Goal::Trash => "trash",
    }
}

fn leads_to(goal: Goal, place: &Place) -> bool {
    matches!(
        (goal, place),
        (Goal::Starred, Place::Starred)
            | (Goal::Sent, Place::Sent)
            | (Goal::Drafts, Place::Drafts)
            | (Goal::All, Place::All)
            | (Goal::Spam, Place::Spam)
            | (Goal::Trash, Place::Trash)
            | (Goal::Label, Place::Label(_))
    )
}

impl Mail {
    /// What is under it, from the top of the window to the bottom.
    pub fn render_rail_ground(&self, look: Look, cx: &App) -> Option<Div> {
        self.has_rail(look.layout, cx).then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(px(size::RAIL_W))
                .child(Sidebar::show(self.sidebar.as_ref(), &look.colors))
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .bg(look.colors.accent.opacity(0.05))
                        .border_r_1()
                        .border_color(look.colors.line),
                )
        })
    }

    pub fn render_rail(&self, look: Look, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.has_rail(look.layout, cx) {
            return None;
        }
        let colors = look.colors;
        let unread = self.unread();
        let away = self.is_away();
        let entry = |id: ElementId, icon: &'static str, name: SharedString, here: bool| {
            div()
                .id(id)
                .flex_none()
                .h(px(size::RAIL_ROW_H))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(size::RADIUS_ROW))
                .text_size(px(13.))
                .text_color(colors.text)
                .when(here, |this| {
                    this.bg(colors.fill_hover())
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!here, |this| {
                    this.hover(move |style| style.bg(colors.fill()))
                })
                .child(symbol(icon, 14., 22., colors.accent))
                .child(div().flex_1().min_w_0().truncate().child(name))
        };
        let key = |name: &'static str| {
            let key = div().text_size(px(11.)).text_color(colors.muted);
            key.flex_none().child(keys::sign(name))
        };
        let section = |name: &'static str| {
            div()
                .flex_none()
                .px(px(8.))
                .pt(px(12.))
                .pb(px(3.))
                .set(text::SECTION)
                .text_color(colors.muted)
                .child(name)
        };
        let next = self.next_splits().next().filter(|_| !away);
        let names = self.mailbox.splits();
        let splits = (0..names.len()).map(|ix| {
            let here = ix == self.list.split() && !away;
            entry(
                names[ix].into(),
                icon_of_split(names[ix]),
                names[ix].into(),
                here,
            )
            .when(Some(ix) == next, |this| this.child(key("Tab")))
            .when(unread[ix] > 0, |this| {
                let count = div().flex_none().min_w(px(16.)).text_right();
                let count = count.text_size(px(12.)).text_color(colors.muted);
                this.child(count.child(unread[ix].to_string()))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_overlay(window, cx);
                this.show_split(ix, cx);
            }))
        });
        let splits: Vec<_> = splits.collect();
        let search = self
            .search
            .is_some()
            .then(|| entry("searching".into(), "magnifyingglass", "Search".into(), true));
        let places = GOALS.iter().filter(|it| it.3 != Goal::Inbox);
        let places = places.map(|&(_, keys, name, goal)| {
            let place = self.elsewhere().filter(|it| leads_to(goal, it));
            let here = place.is_some() && self.search.is_none();
            let name = match (goal, place) {
                (Goal::Label, Some(label)) => name_of(label),
                (Goal::Label, None) => "Labels".into(),
                _ => name.into(),
            };
            let is_open = place.is_some() && goal != Goal::Label;
            entry(keys.into(), icon_of(goal), name, here)
                .child(key(keys))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_overlay(window, cx);
                    // The place is still there, under what the search found.
                    if is_open && this.search.is_some() {
                        this.leave_search(cx);
                    } else if !is_open {
                        this.run(Command::To(goal), window, cx);
                    }
                }))
        });
        let places: Vec<_> = match self.mailbox.has_mail() {
            true => places.collect(),
            false => vec![],
        };
        let has_places = !places.is_empty();
        let list = div()
            .id("places")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.))
            .children(search)
            .child(section("Inbox").pt(px(4.)))
            .children(splits)
            .when(has_places, |this| this.child(section("Mailboxes")))
            .children(places);
        let foot = div()
            .flex_none()
            .px(px(8.))
            .pt(px(8.))
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(colors.muted)
            .when(self.notifications_off, |this| {
                this.child(
                    div()
                        .id("notifications")
                        .pb(px(8.))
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
            );
        Some(
            div()
                .id("rail")
                .flex_none()
                .w(px(size::RAIL_W))
                .h_full()
                .pt(px(size::TITLE_BAR_H))
                .px(px(size::RAIL_GAP))
                .pb(px(14.))
                .flex()
                .flex_col()
                .child(list)
                .child(foot),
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
                .gap(px(5.))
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
}
