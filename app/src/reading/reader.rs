//! The open message, and the bottom row while it has something to say.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    Mail,
    command::Command,
    mailbox::Message,
    theme::{Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text},
};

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
            .when(layout == Layout::Medium && !self.columns(), |this| {
                this.mx(px(24.))
            });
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
                        .child(self.webview.clone())
                        .children(self.render_says(look)),
                )
                .children(self.render_draft_bar(look, cx))
        } else {
            sheet
                .bg(look.colors.raised)
                .child(self.render_waiting(message, look))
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

    /// Until the message itself is here.
    fn render_waiting(&self, message: &Message, look: Look) -> Div {
        let Look { colors, layout } = look;
        let bar = |height: f32, width: f32, above: f32| {
            div()
                .mt(px(above))
                .h(px(height))
                .w(relative(width))
                .rounded(px(size::RADIUS_BAR))
                .bg(colors.line)
        };
        let waiting = if self.mailbox.signed_out() {
            "Sign in again to get the rest of this message."
        } else {
            "Getting the rest of this message. J and K still work."
        };
        div()
            .size_full()
            .overflow_hidden()
            .px(px(if layout == Layout::Narrow { 24. } else { 40. }))
            .py(px(28.))
            .child(
                div()
                    .max_w(px(size::MESSAGE_MAX_W))
                    .child(
                        div()
                            .set(text::BODY)
                            .text_color(colors.text_soft)
                            .child(message.snippet.clone()),
                    )
                    .child(
                        div()
                            .mt(px(16.))
                            .set(text::META)
                            .text_color(colors.muted)
                            .child(waiting),
                    )
                    .children([
                        bar(10., 1., 18.),
                        bar(10., 0.94, 14.),
                        bar(10., 0.97, 14.),
                        bar(10., 0.61, 14.),
                        bar(120., 1., 32.),
                        bar(10., 0.88, 32.),
                        bar(10., 0.96, 14.),
                    ]),
            )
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
            .bg(colors.raised)
            .border_b_1()
            .border_color(colors.line)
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
