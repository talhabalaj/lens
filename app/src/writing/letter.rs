//! The window that a mail is written in. Like in Mail it stands beside the one with the list, so that
//! one can still read what the answer is about. `compose` says what is in it and what it does.

use std::rc::Rc;

use gpui_kit::*;

use crate::{
    AcceptSuggestion, AttachFile, CloseDraft, DetachFile, DiscardDraft, Hide, Mail, NextField,
    NextOffer, NextSuggestion, PreviousField, PreviousOffer, PreviousSuggestion, Quit, SendMail,
    ShowCopies, ShowSettings, SwitchSender, Sync, TakeOffer,
    bar::{Bar, Button, Did, Shown, Tool, Use},
    command::Command,
    compose::Act,
    keys, settings,
    theme::{Layout, Look, Typeset as _, colors},
    tokens::text,
};

pub struct Letter {
    mail: Entity<Mail>,
    bar: Option<Rc<Bar>>,
    bar_shown: Shown,
    /// Has the keyboard when none of the fields does.
    focus: FocusHandle,
    _changes: Subscription,
}

/// Opens it. `fill` makes the fields, which belong to one window.
pub fn open(
    mail: Entity<Mail>,
    cx: &mut App,
    fill: impl FnOnce(&mut Mail, &mut Window, &mut Context<Mail>) + 'static,
) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(740.), px(640.)), cx)),
        window_min_size: Some(size(px(375.), px(360.))),
        titlebar: Some(TitlebarOptions {
            title: Some("New Message".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        ..WindowOptions::default()
    };
    let opening = open_window(options, cx, move |window, cx| {
        let closing = mail.clone();
        window.on_window_should_close(cx, move |_, cx| {
            closing.update(cx, Mail::close_compose);
            // The window goes when the mail is saved, and not before.
            false
        });
        mail.update(cx, |mail, cx| fill(mail, window, cx));
        cx.new(|cx| Letter::new(mail, window, cx))
    });
    opening.detach();
}

impl Letter {
    fn new(mail: Entity<Mail>, window: &Window, cx: &mut Context<Self>) -> Self {
        let (did, heard) = async_channel::unbounded();
        let bar = Bar::new(window, Use::Letter, did);
        cx.spawn_in(window, async move |letter, cx| {
            while let Ok(did) = heard.recv().await {
                let hear = crate::update_here(&letter, cx, |letter, window, cx| {
                    let Did::Press(tool) = did else { return };
                    if let Some(act) = act_of(tool) {
                        letter
                            .mail
                            .update(cx, |mail, cx| mail.write(act, window, cx));
                    }
                });
                if hear.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            _changes: cx.observe(&mail, |_, _, cx| cx.notify()),
            mail,
            bar: bar.map(Rc::new),
            bar_shown: Shown::default(),
            focus: cx.focus_handle(),
        }
    }

    fn show_bar(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = self.bar.clone() else { return };
        let mail = self.mail.read(cx);
        let button = |tool: Tool| {
            let (icon, name, key) = match tool {
                Tool::Send => ("arrow.up", "Send", "⌘ Enter"),
                Tool::Attach => ("paperclip", "Attach Files", "⌘U"),
                _ => ("trash", "Throw Away", "⇧⌘ Delete"),
            };
            Button {
                tool,
                icon,
                name,
                key: keys::sign(key),
                works: tool != Tool::Send || mail.has_recipient(cx),
            }
        };
        let new = Shown {
            title: mail.letter_title(cx),
            buttons: [Tool::Attach, Tool::Discard, Tool::Send].map(button).into(),
            list: vec![vec![Tool::Attach], vec![Tool::Discard]],
            message: vec![vec![Tool::Send]],
            dark: settings::get(cx).appearance.dark(),
            tint: Some(colors(cx).accent.into()),
            ..Shown::default()
        };
        if new == self.bar_shown {
            return;
        }
        self.bar_shown = new.clone();
        // macOS may call back into GPUI, which is busy as long as this frame is made.
        cx.spawn(async move |_, _| bar.show(new)).detach();
    }
}

fn act_of(tool: Tool) -> Option<Act> {
    match tool {
        Tool::Send => Some(Act::Send),
        Tool::Attach => Some(Act::Attach),
        Tool::Discard => Some(Act::Discard),
        _ => None,
    }
}

impl Render for Letter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.show_bar(cx);
        let look = Look {
            colors: colors(cx),
            layout: Layout::of(window.viewport_size().width),
        };
        macro_rules! act {
            ($act:expr) => {
                cx.listener(|this, _, window, cx| {
                    this.mail
                        .update(cx, |mail, cx| mail.write($act, window, cx));
                })
            };
        }
        let mail = self.mail.read(cx);
        let context = if mail.is_suggesting() {
            "MailSuggest"
        } else {
            match mail.offers(window, cx) {
                Some(true) => "MailCompose MailOffer MailOffers",
                Some(false) => "MailCompose MailOffer",
                None => "MailCompose",
            }
        };
        let content = self
            .mail
            .update(cx, |mail, cx| mail.render_writing(look, cx));
        div()
            .id("letter")
            .size_full()
            .bg(look.colors.ground)
            .text_color(look.colors.text)
            .font_family(text::FAMILY)
            .set(text::ROW)
            .key_context(context)
            .track_focus(&self.focus)
            .on_action::<SendMail>(act!(Act::Send))
            .on_action::<AttachFile>(act!(Act::Attach))
            .on_action::<DetachFile>(act!(Act::DetachLast))
            .on_action::<DiscardDraft>(act!(Act::Discard))
            .on_action::<CloseDraft>(act!(Act::Close))
            .on_action::<NextField>(act!(Act::NextField))
            .on_action::<PreviousField>(act!(Act::PreviousField))
            .on_action::<ShowCopies>(act!(Act::Copies))
            .on_action::<SwitchSender>(act!(Act::SwitchSender))
            .on_action::<NextSuggestion>(act!(Act::Suggestion(true)))
            .on_action::<PreviousSuggestion>(act!(Act::Suggestion(false)))
            .on_action::<AcceptSuggestion>(act!(Act::Accept))
            .on_action::<TakeOffer>(act!(Act::TakeOffer))
            .on_action::<NextOffer>(act!(Act::NextOffer(true)))
            .on_action::<PreviousOffer>(act!(Act::NextOffer(false)))
            .on_action(cx.listener(|this, _: &Hide, _, cx| {
                this.mail.update(cx, Mail::close_compose);
            }))
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                this.mail.update(cx, Mail::quit);
            }))
            .on_action(cx.listener(|this, _: &Sync, window, cx| {
                this.mail
                    .update(cx, |mail, cx| mail.run(Command::Sync, window, cx));
            }))
            .on_action(cx.listener(|this, _: &ShowSettings, window, cx| {
                this.mail
                    .update(cx, |mail, cx| mail.run(Command::Settings, window, cx));
            }))
            .children(content)
    }
}
