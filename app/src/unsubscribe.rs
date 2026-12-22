//! Unsubscribing from a list. The line asks first and names where the request goes, because it
//! tells the sender that somebody reads this. Only `Y` is a yes.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Act, Ways};

use crate::{
    Mail,
    lens::bold,
    links::Link,
    mailbox::YOU,
    selection::conversations,
    theme::{Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text},
};

#[derive(Clone)]
enum Way {
    /// The app sends one request here.
    OneClick(String),
    Page(Link),
    /// The same, because the one request did not work.
    PageInstead(Link),
    Mail(Link),
}

enum Step {
    Looking,
    Asking(Way),
    Sending,
    /// It is done, or out of our hands. Archive what there is from them?
    Offering {
        done: bool,
    },
}

struct Now {
    /// The conversation that the user began with.
    key: SharedString,
    sender: SharedString,
    address: SharedString,
    /// Another way, if one click does not work.
    page: Option<Link>,
    step: Step,
}

#[derive(Default)]
pub struct Unsubscribing {
    now: Option<Now>,
    /// What came of it, for a while, and whether that is good.
    pub said: Option<(SharedString, bool)>,
}

impl Unsubscribing {
    pub fn is_asking(&self) -> bool {
        let step = self.now.as_ref().map(|now| &now.step);
        matches!(step, Some(Step::Asking(_) | Step::Offering { .. }))
    }

    /// There is something to see on the line or above it.
    pub fn is_busy(&self) -> bool {
        self.now.is_some() || self.said.is_some()
    }

    /// The user went on to something else. A request on its way still counts.
    pub fn leave(&mut self) {
        if !matches!(&self.now, Some(now) if matches!(now.step, Step::Sending)) {
            self.now = None;
        }
    }

    /// The same, unless this is the conversation it is about.
    pub fn leave_unless(&mut self, key: Option<&SharedString>) {
        if self.now.as_ref().is_some_and(|now| Some(&now.key) != key) {
            self.leave();
        }
    }

    pub fn progress(&self) -> Option<String> {
        let now = self.now.as_ref()?;
        match now.step {
            Step::Looking => Some(format!(
                "Looking for how to unsubscribe from {}",
                now.sender
            )),
            Step::Sending => Some(format!("Unsubscribing from {}", now.sender)),
            _ => None,
        }
    }
}

/// What to ask about first.
fn choose(ways: Ways) -> (Option<Way>, Option<Link>) {
    let link = |address: Option<String>| address.as_deref().and_then(Link::new);
    let (page, mail) = (link(ways.page), link(ways.mail));
    let way = match (ways.one_click, &page, mail) {
        (Some(address), ..) => Some(Way::OneClick(address)),
        (None, Some(page), _) => Some(Way::Page(page.clone())),
        (None, None, mail) => mail.map(Way::Mail),
    };
    (way, page)
}

impl Mail {
    fn say_unsubscribed(
        &mut self,
        what: impl Into<SharedString>,
        good: bool,
        cx: &mut Context<Self>,
    ) {
        self.failure = None;
        self.unsubscribing.said = Some((what.into(), good));
        self.show_slip(cx);
    }

    /// Looks for a way for the message on the line, and then asks.
    pub fn unsubscribe(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.current().map(|ix| &self.messages[ix]) else {
            return;
        };
        if self.unsubscribing.now.is_some() {
            return;
        }
        let key = message.key.clone();
        // The user's own answers say nothing about the list.
        let mut parts = message.parts.iter().rev();
        let Some(part) = parts.find(|part| part.sender != YOU) else {
            return self.say_unsubscribed("You wrote this yourself", false, cx);
        };
        let part = part.key.clone();
        self.unsubscribing.said = None;
        self.unsubscribing.now = Some(Now {
            key: key.clone(),
            sender: message.sender.clone(),
            address: message.address.clone(),
            page: None,
            step: Step::Looking,
        });
        let (send, answer) = async_channel::bounded(1);
        let answer_with = move |ways| {
            let _ = send.try_send(ways);
        };
        self.mailbox
            .ways_to_unsubscribe(&part, Box::new(answer_with));
        cx.spawn(async move |mail, cx| {
            let Ok(ways) = answer.recv().await else {
                return;
            };
            let _ = mail.update(cx, |mail, cx| mail.receive_ways(&key, ways, cx));
        })
        .detach();
        cx.notify();
    }

    fn receive_ways(
        &mut self,
        key: &SharedString,
        ways: mail_core::Result<Ways>,
        cx: &mut Context<Self>,
    ) {
        let is_busy = self.overlay.is_some() || self.types_search() || self.is_writing();
        let waits = |now: &&mut Now| now.key == *key && matches!(now.step, Step::Looking);
        let Some(now) = self.unsubscribing.now.as_mut().filter(waits) else {
            return;
        };
        let (way, page) = match ways {
            Ok(ways) => choose(ways),
            Err(error) => {
                self.unsubscribing.now = None;
                let why = match error {
                    mail_core::Error::SignedOut => "Sign in again to unsubscribe".into(),
                    error => error.to_string(),
                };
                return self.say_unsubscribed(why, false, cx);
            }
        };
        match way {
            // The keys belong to something else by now.
            _ if is_busy => self.unsubscribing.now = None,
            Some(way) => {
                now.step = Step::Asking(way);
                now.page = page;
            }
            None => {
                self.unsubscribing.now = None;
                self.say_unsubscribed("This message names no way to unsubscribe", false, cx);
            }
        }
        cx.notify();
    }

    /// Takes every key while the line asks. Enter is too easily pressed twice to be a yes.
    pub fn answer_unsubscribe(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let with = event.keystroke.modifiers;
        if with.control || with.alt || with.platform || with.function {
            return;
        }
        cx.stop_propagation();
        match event.keystroke.key.as_str() {
            "y" if !event.is_held => self.decide(true, cx),
            "n" | "escape" => self.decide(false, cx),
            _ => {}
        }
    }

    fn decide(&mut self, yes: bool, cx: &mut Context<Self>) {
        cx.notify();
        let Some(mut now) = self.unsubscribing.now.take() else {
            return;
        };
        if !yes {
            return;
        }
        match now.step {
            Step::Asking(Way::OneClick(address)) => {
                let key = now.key.clone();
                now.step = Step::Sending;
                self.unsubscribing.now = Some(now);
                let (send, answer) = async_channel::bounded(1);
                let answer_with = move |done| {
                    let _ = send.try_send(done);
                };
                self.mailbox.unsubscribe(address, Box::new(answer_with));
                cx.spawn(async move |mail, cx| {
                    let done = answer.recv().await.unwrap_or(false);
                    let _ = mail.update(cx, |mail, cx| mail.receive_unsubscribed(&key, done, cx));
                })
                .detach();
            }
            Step::Asking(Way::Mail(link)) => {
                // It is theirs to read and send.
                self.open_link(&link, cx)
            }
            Step::Asking(Way::Page(link) | Way::PageInstead(link)) => {
                self.open_link(&link, cx);
                now.step = Step::Offering { done: false };
                if !self.inbox_of(&now.address).is_empty() {
                    self.unsubscribing.now = Some(now);
                }
            }
            Step::Offering { .. } => {
                let keys = self.inbox_of(&now.address);
                self.change(keys, Act::Archive, "Done".into(), cx);
            }
            Step::Looking | Step::Sending => {}
        }
    }

    fn receive_unsubscribed(&mut self, key: &SharedString, done: bool, cx: &mut Context<Self>) {
        let Some(mut now) = self.unsubscribing.now.take() else {
            return;
        };
        // Someone who went on is told, but not asked: their keys mean something else now.
        let is_here = self.current().map(|ix| &self.messages[ix].key) == Some(key)
            && self.overlay.is_none()
            && !self.is_writing()
            && !self.types_search();
        let next = match (done, now.page.take()) {
            (true, _) if !self.inbox_of(&now.address).is_empty() => {
                Some(Step::Offering { done: true })
            }
            (false, Some(page)) => Some(Step::Asking(Way::PageInstead(page))),
            _ => None,
        };
        match next.filter(|_| is_here) {
            Some(step) => {
                now.step = step;
                self.unsubscribing.now = Some(now);
                cx.notify();
            }
            None if done => {
                self.say_unsubscribed(format!("Unsubscribed from {}", now.sender), true, cx)
            }
            None => {
                let what = format!("{} did not confirm that you unsubscribed", now.sender);
                self.say_unsubscribed(what, false, cx)
            }
        }
    }

    /// The conversations in the inbox with this sender, in every split.
    fn inbox_of(&self, address: &SharedString) -> Vec<SharedString> {
        let inbox = self.inbox().iter();
        let theirs = inbox.filter(|it| it.address == *address && !it.done);
        theirs.map(|it| it.key.clone()).collect()
    }

    /// The line while it asks.
    pub fn render_unsubscribe_line(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let Look { colors, layout } = look;
        let now = self.unsubscribing.now.as_ref()?;
        let sender = &now.sender;
        let browser = "opens in your browser";
        let (title, about, yes, no) = match &now.step {
            Step::Looking | Step::Sending => return None,
            Step::Asking(Way::OneClick(address)) => (
                format!("Unsubscribe from {sender}?"),
                format!(
                    "Lens sends one request to {}. It tells them that you read their mail.",
                    mail_core::host(address)
                ),
                "Unsubscribe",
                "Don't",
            ),
            Step::Asking(Way::Page(link)) => (
                format!("Unsubscribe from {sender} on the web?"),
                format!("Lens can't do this one for you. {} {browser}.", link.host()),
                "Open the page",
                "Don't",
            ),
            Step::Asking(Way::PageInstead(link)) => (
                format!("{sender} did not confirm it"),
                format!("You can finish on their page. {} {browser}.", link.host()),
                "Open the page",
                "Leave it",
            ),
            Step::Asking(Way::Mail(link)) => (
                format!("{sender} wants an email for this"),
                format!(
                    "Lens writes one to {}. You look at it, and send it.",
                    link.mailbox()
                ),
                "Write it",
                "Don't",
            ),
            Step::Offering { done } => {
                let count = self.inbox_of(&now.address).len();
                (
                    match done {
                        true => format!("Unsubscribed from {sender}"),
                        false => format!("The rest is up to you and {sender}"),
                    },
                    format!(
                        "Mark {} from them in your inbox as done? Z takes it back.",
                        conversations(count)
                    ),
                    "Mark as done",
                    "Keep",
                )
            }
        };
        let button = |id: &'static str, key: &'static str, name: &'static str, yes: bool| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(size::BUTTON_H_TITLE_BAR))
                .px(px(14.))
                .rounded(px(size::RADIUS_BUTTON))
                .border_1()
                .border_color(if yes { colors.border } else { colors.gold })
                .hover(move |style| style.bg(colors.hover))
                .child(bold(key).text_color(colors.gold))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.decide(yes, cx)))
        };
        let narrow = layout == Layout::Narrow;
        let content = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .set(match layout {
                        Layout::Wide => text::SUBJECT,
                        Layout::Medium => text::SUBJECT_768,
                        Layout::Narrow => text::SUBJECT_390,
                    })
                    .line_clamp(if narrow { 2 } else { 1 })
                    .text_ellipsis()
                    .child(title),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_color(colors.text_soft)
                    .line_clamp(if narrow { 3 } else { 2 })
                    .text_ellipsis()
                    .child(about),
            )
            .child(
                div()
                    .mt(px(10.))
                    .flex()
                    .gap(px(12.))
                    .child(button("no", "Esc", no, false))
                    .child(button("yes", "Y", yes, true)),
            );
        let who = |width: f32, start: f32| {
            let muted = div().set(text::META).truncate().text_color(colors.muted);
            div()
                .flex_none()
                .w(px(width))
                .pl(px(start))
                .pr(px(16.))
                .child(div().set(text::SENDER).truncate().child(sender.clone()))
                .child(muted.child(now.address.clone()))
        };
        let line = div().size_full().flex().pr(layout.margin());
        Some(match layout {
            Layout::Wide => line
                .pt(px(15.))
                .child(
                    div()
                        .flex_none()
                        .w(px(size::RAIL_W))
                        .pl(px(20.))
                        .child(div().set(text::SPLIT).child("Unsubscribe")),
                )
                .child(who(size::SENDER_W, 20.).pt(px(4.)))
                .child(content),
            Layout::Medium => line.pt(px(13.)).child(who(184., 24.)).child(content),
            Layout::Narrow => line.pt(px(12.)).pl(px(24.)).child(content),
        })
    }

    /// The row above the line, on the way there and at the end.
    pub fn render_unsubscribe_slip(&self, look: Look) -> Option<Div> {
        let Look { colors, layout } = look;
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
            .gap(px(8.))
            .border_t_1()
            .border_color(colors.line);
        if let Some(progress) = self.unsubscribing.progress() {
            let progress = div().min_w_0().truncate().child(progress);
            return Some(row.text_color(colors.text_soft).child(progress));
        }
        let (said, good) = self.unsubscribing.said.clone()?;
        let color = if good {
            colors.positive
        } else {
            colors.negative
        };
        Some(
            row.text_color(color)
                .when(good, |this| {
                    this.child(glyph(Glyph::Check, size::ICON, color))
                })
                .child(bold(said).min_w_0().truncate()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Way, Ways, choose};

    #[test]
    fn asks_for_the_easiest_way_first() {
        let https = Some("https://a.example/stop".to_owned());
        let mail = Some("mailto:stop@a.example?subject=stop".to_owned());
        let all = Ways {
            one_click: https.clone(),
            page: https.clone(),
            mail: mail.clone(),
        };
        let (way, page) = choose(all.clone());
        assert!(matches!(way, Some(Way::OneClick(_))) && page.is_some());
        let no_click = Ways {
            one_click: None,
            ..all.clone()
        };
        assert!(matches!(choose(no_click).0, Some(Way::Page(_))));
        let only_mail = Ways {
            mail,
            ..Ways::default()
        };
        let (Some(Way::Mail(link)), None) = choose(only_mail) else {
            panic!("there is only the address")
        };
        assert_eq!(link.mailbox(), "stop@a.example");
        // Nothing but the web and email opens, whatever the message says.
        let odd = Ways {
            page: Some("file:///etc/passwd".into()),
            ..Ways::default()
        };
        assert!(choose(odd).0.is_none());
        assert!(choose(Ways::default()).0.is_none());
    }
}
