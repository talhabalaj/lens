//! The panel over the window, as in Spotlight: a field, what can be chosen, and the keys for it. The
//! mail that it is about stays in sight behind it.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    Mail,
    command::Kind,
    glass::{Sheet, symbol},
    lens::key_hint,
    selection::conversations,
    theme::{Layout, Look, Typeset as _, px},
    tokens::{size, text},
};

const WIDTH: f32 = 620.;
/// How far it keeps from the edges of a small window.
const GAP: f32 = 12.;
const RADIUS: f32 = 24.;

impl Mail {
    /// What is chosen from at the moment, with everything around it.
    pub fn render_palette(
        &self,
        window: &Window,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let goals = self.shows_goals();
        if self.overlay.is_none() && !goals {
            return None;
        }
        let colors = look.colors;
        let narrow = look.layout == Layout::Narrow;
        // There is as much room in it as in a small window, whatever is behind it.
        let mut look = Look {
            layout: Layout::Narrow,
            ..look
        };
        // What shines through the glass would swallow the faintest words.
        look.colors.muted = colors.text_soft;
        let content = match goals {
            true => self.render_goals(look, cx),
            false => self.render_results(look, cx),
        }?;
        let foot = self.overlay_hints().map(|hints| {
            let hints = hints.iter().map(|&(key, name)| key_hint(key, name, look));
            div()
                .flex_none()
                .h(px(size::KEY_BAR_H))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .border_t_1()
                .border_color(colors.line)
                .children(hints)
        });
        let top = if narrow { size::TITLE_BAR_H } else { 100. };
        let height = window.viewport_size().height - px(top + GAP);
        let panel = div()
            .id("palette")
            .occlude()
            .w_full()
            .max_h(height.min(px(460.)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(RADIUS))
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(self.render_palette_line(look))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .py(px(6.))
                    .child(content),
            )
            .children(foot);
        let glass = Sheet::show(self.panel_glass.as_ref(), RADIUS, &colors);
        // The glass casts the shadow, which the panel itself would cut off.
        let panel = div()
            .relative()
            .w_full()
            .max_w(px(WIDTH))
            .child(glass)
            .child(panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()));
        // Only what is deferred is drawn above the page of a message.
        Some(deferred(
            div()
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .occlude()
                .pt(px(top))
                .px(px(GAP))
                .flex()
                .items_start()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.stop_going(cx);
                        this.close_overlay(window, cx);
                    }),
                )
                .child(panel),
        ))
    }

    /// The field, and beside it what a choice is about.
    fn render_palette_line(&self, look: Look) -> Option<Div> {
        let colors = look.colors;
        let overlay = self.overlay.as_ref()?;
        let icon = match overlay.kind {
            Kind::Commands => "magnifyingglass",
            Kind::Keys => "keyboard",
            Kind::Labels | Kind::Places => "tag",
            Kind::Files => "paperclip",
            Kind::Brief => return None,
        };
        let who = match overlay.for_selection || self.acts_on_selection() {
            true => Some(conversations(self.list.selected()).into()),
            false => self.current().map(|it| it.sender.clone()),
        };
        let about = match overlay.kind {
            Kind::Files => self.files_note(),
            Kind::Places => "Go to a label".into(),
            _ => who.unwrap_or_default(),
        };
        let input = Input::new(&overlay.input)
            .appearance(false)
            .h(px(30.))
            .p_0()
            .set(text::FIELD);
        Some(
            div()
                .flex_none()
                .h(px(52.))
                .px(px(18.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_b_1()
                .border_color(colors.line)
                .child(symbol(icon, 17., 24., colors.muted))
                .child(div().flex_1().min_w_0().child(input))
                .when(!about.is_empty(), |this| {
                    this.child(
                        div()
                            .flex_none()
                            .max_w(relative(0.4))
                            .truncate()
                            .set(text::META)
                            .text_color(colors.muted)
                            .child(about),
                    )
                }),
        )
    }
}
