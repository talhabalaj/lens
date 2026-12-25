//! The open message, and the bottom row while it has something to say.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    Mail,
    command::Command,
    lens::{avatar, behind, bold},
    loading,
    mailbox::Message,
    theme::{Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text},
};

const SIGN_IN_AGAIN: &str = "Sign in again to get the rest of this message.";

/// How far the page moves when another message takes its place.
const NUDGE: f32 = 20.;

impl Mail {
    pub fn render_reader(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(message) = self.current() else {
            return div().flex_1().into_any_element();
        };
        let layout = look.layout;
        let sheet = div()
            .relative()
            .top(px(self.travel * NUDGE))
            .flex_1()
            .min_w_0()
            .h_full()
            .when(self.has_wide_edges(layout), |this| this.mx(px(24.)));
        let sheet = if message.has_body() {
            sheet
                .flex()
                .flex_col()
                .when(self.hides_images(), |this| {
                    this.child(self.render_images_bar(look, cx))
                })
                .when(!self.files.list().is_empty(), |this| {
                    this.child(self.render_files_bar(look, cx))
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .children(self.webview.clone())
                        .children(self.render_says(look)),
                )
                .children(self.render_draft_bar(look, cx))
        } else {
            sheet
                .bg(behind(message, &look.colors))
                .child(self.render_waiting(message, look, cx))
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .child(sheet)
            .into_any_element()
    }

    /// Cards have edges of their own.
    fn has_wide_edges(&self, layout: Layout) -> bool {
        layout == Layout::Medium && !self.columns() && !self.shows_cards()
    }

    /// Until the message itself is here.
    fn render_waiting(&self, message: &Message, look: Look, cx: &App) -> Div {
        let Look { colors, layout } = look;
        let signed_out = self.mailbox.signed_out();
        let shown = match self.waiting {
            Some((_, since)) => loading::shown_since(since, cx),
            None => 1.,
        };
        if message.is_conversation() {
            return self.render_waiting_cards(message, shown, look);
        }
        let line = |at: usize, width: f32, above: f32| {
            let bar = loading::bar(11., at, &colors, cx);
            bar.mt(px(above)).w(relative(width))
        };
        let lines = div()
            .mt(px(22.))
            .opacity(shown)
            .child(line(0, 1., 0.))
            .child(line(1, 0.94, 14.))
            .child(line(2, 0.97, 14.))
            .child(line(3, 0.58, 14.))
            .child(line(4, 0.9, 34.))
            .child(line(5, 0.98, 14.))
            .child(line(6, 0.42, 14.));
        div()
            .size_full()
            .overflow_hidden()
            .px(px(if layout == Layout::Narrow { 24. } else { 40. }))
            .py(px(28.))
            .child(
                div()
                    .max_w(px(size::MESSAGE_MAX_W))
                    .set(text::BODY)
                    .text_color(colors.text_soft)
                    .child(message.snippet.clone())
                    .child(match signed_out {
                        true => div()
                            .mt(px(16.))
                            .text_color(colors.muted)
                            .child(SIGN_IN_AGAIN),
                        false => lines,
                    }),
            )
    }

    /// The cards of a conversation, as far as the list knows them.
    fn render_waiting_cards(&self, message: &Message, shown: f32, look: Look) -> Div {
        let colors = look.colors;
        let cards = message.parts[message.unfold_from()..].iter().map(|part| {
            let who = div()
                .flex_1()
                .min_w_0()
                .child(bold(part.sender.clone()).truncate())
                .child(
                    div()
                        .set(text::META)
                        .truncate()
                        .child(message.subject.clone()),
                );
            let body = match self.mailbox.signed_out() {
                true => div().text_color(colors.muted).child(SIGN_IN_AGAIN),
                false => loading::loading("Loading…", &colors).opacity(shown),
            };
            div()
                .flex_none()
                .rounded(px(10.))
                .bg(colors.raised)
                .child(
                    div()
                        .mx(px(20.))
                        .pt(px(16.))
                        .pb(px(14.))
                        .flex()
                        .gap(px(11.))
                        .child(avatar(&part.sender, 32., &colors))
                        .child(who),
                )
                .child(div().ml(px(20.)).h(px(1.)).bg(colors.line))
                .child(body.flex().items_center().justify_center().h(px(110.)))
        });
        div()
            .size_full()
            .overflow_hidden()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(cards)
    }

    /// A line in the corner of the page, as in Safari, while something is going on: where the link under the mouse leads,
    /// what the letters wait for, or what became of a file. It is drawn above
    /// the page, so that no message can write there.
    fn render_says(&self, look: Look) -> Option<Deferred> {
        let says = self.says(look)?;
        let colors = look.colors;
        Some(deferred(
            div()
                .absolute()
                .bottom(px(8.))
                .left(px(8.))
                .max_w(relative(0.94))
                .px(px(10.))
                .py(px(4.))
                .rounded(px(8.))
                .bg(colors.ground)
                .border_1()
                .border_color(colors.line)
                .shadow_md()
                .child(says),
        ))
    }

    fn says(&self, look: Look) -> Option<Div> {
        let colors = look.colors;
        let row = div().min_w_0().flex().gap(px(16.)).set(text::META);
        if let Some(says) = self.letters_say() {
            return Some(row.child(says));
        }
        if let Some(link) = self.links.hovered() {
            let (address, host) = link.shown();
            let strong = HighlightStyle {
                color: Some(colors.text),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            };
            let address = StyledText::new(address).with_highlights([(host, strong)]);
            return Some(
                row.text_color(colors.text_soft)
                    .child(div().min_w_0().truncate().child(address)),
            );
        }
        let says = self.files.says()?.clone();
        Some(row.child(div().min_w_0().truncate().child(says)))
    }

    /// Images on the web tell the sender that the message was opened, so they wait for a yes.
    fn render_images_bar(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        div()
            .flex_none()
            .h(px(44.))
            .px(px(24.))
            .flex()
            .items_center()
            .gap(px(if narrow { 12. } else { 16. }))
            .bg(self.behind_page(&colors))
            .when(!self.shows_cards(), |this| {
                this.border_b_1().border_color(colors.line)
            })
            .set(text::META)
            .child(
                div()
                    .id("download-images")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(28.))
                    .px(px(12.))
                    .rounded(px(size::RADIUS_BUTTON))
                    .bg(colors.fill())
                    .cursor_pointer()
                    .hover(move |style| style.bg(colors.fill_hover()))
                    .child(glyph(Glyph::Download, size::ICON_SMALL, colors.accent))
                    .child("Download images")
                    .child(div().text_color(colors.muted).child("I"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.run(Command::Images, window, cx)),
                    ),
            )
            .child(self.render_hint(
                "always-images",
                ("⇧I", "Always", Command::AlwaysImages),
                look,
                cx,
            ))
    }
}
