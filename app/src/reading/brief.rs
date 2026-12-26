//! A conversation summed up, with the dates, packages and other things that are in it. Claude or Codex
//! writes it when the user asks for it, see `replies` for how. It opens in the place of the message.

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Brief, Fact, FactKind, Helper, Leash};

use crate::{
    Mail,
    command::{Choice, Command, Entry, Kind},
    lens::{bold, mark_current, mark_hovered},
    links::logs_opens,
    loading, replies, settings,
    theme::{Layout, Look, Typeset as _, px},
    tokens::{size, text},
};

pub const KEYS: &[(&str, &str)] = &[
    ("Enter", "Use"),
    ("⌘C", "Copy"),
    ("R", "Reply"),
    ("Esc", "Close"),
];
const NO_FACTS_KEYS: &[(&str, &str)] = &[("R", "Reply"), ("Esc", "Close")];
const WAITING_KEYS: &[(&str, &str)] = &[("Esc", "Cancel")];
const FAILED_KEYS: &[(&str, &str)] = &[("Esc", "Close")];

pub struct Briefing {
    /// The conversation, and the messages in it that this is about.
    key: SharedString,
    parts: Vec<SharedString>,
    subject: SharedString,
    state: State,
    /// Ends the program when nobody waits for the answer any more.
    _leash: Leash,
    _asking: Task<()>,
}

enum State {
    Thinking(Helper),
    Ready(Helper, Brief),
    Nothing(SharedString),
}

impl Briefing {
    fn facts(&self) -> &[Fact] {
        match &self.state {
            State::Ready(_, brief) => &brief.facts,
            _ => &[],
        }
    }
}

/// What a click or Enter does with a fact.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    Calendar,
    Track(&'static str),
    Map,
    Copy,
}

impl Use {
    fn of(fact: &Fact) -> Self {
        match (&fact.track, fact.kind) {
            (Some((carrier, _)), _) => Self::Track(carrier),
            _ if fact.when().is_some() => Self::Calendar,
            (_, FactKind::Place) => Self::Map,
            _ => Self::Copy,
        }
    }

    fn name(self) -> SharedString {
        match self {
            Self::Calendar => "Add to Calendar".into(),
            Self::Track(carrier) => format!("Track at {carrier}").into(),
            Self::Map => "Show in Maps".into(),
            Self::Copy => "Copy".into(),
        }
    }
}

fn name_of(kind: FactKind) -> &'static str {
    match kind {
        FactKind::Date => "Date",
        FactKind::Package => "Package",
        FactKind::Amount => "Amount",
        FactKind::Code => "Number",
        FactKind::Place => "Place",
        FactKind::Contact => "Contact",
        FactKind::Task => "To do",
    }
}

fn map_of(place: &str) -> String {
    let mut address = url::Url::parse("https://maps.apple.com/").expect("it is an address");
    address.query_pairs_mut().append_pair("q", place);
    address.into()
}

impl Mail {
    pub fn shows_brief(&self) -> bool {
        let kind = self.overlay.as_ref().map(|overlay| overlay.kind);
        kind == Some(Kind::Brief)
    }

    /// Asks for a summary of the current conversation, or shows the one there is.
    pub fn sum_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current().filter(|_| !self.first_sync);
        let Some(message) = current.filter(|_| !self.types_search()) else {
            return;
        };
        if !message.has_body() {
            self.want_current_bodies();
            let soon = "This message is still on its way. Try again soon";
            return self.say(soon.into(), cx);
        }
        let key = message.key.clone();
        let parts: Vec<_> = message.parts.iter().map(|it| it.key.clone()).collect();
        let subject = message.subject.clone();
        let known = self.brief.as_ref();
        if known.is_none_or(|it| it.key != key || it.parts != parts) {
            self.brief = Some(self.ask_for_brief(key, parts, subject, cx));
        }
        self.open_overlay(Kind::Brief, window, cx);
    }

    fn ask_for_brief(
        &self,
        key: SharedString,
        parts: Vec<SharedString>,
        subject: SharedString,
        cx: &mut Context<Self>,
    ) -> Briefing {
        let leash = Leash::default();
        let (state, asking) = match replies::setup(settings::get(cx)) {
            Err(lack) => (State::Nothing(lack.words().into()), Task::ready(())),
            Ok(setup) => {
                let helper = setup.helper;
                let (store, keys, stop) = (self.drafts_store(), parts.clone(), leash.end());
                let answer = cx.background_spawn(async move {
                    setup.brief(&replies::conversation(&store, &keys), &stop)
                });
                let task = cx.spawn(async move |mail, cx| {
                    let answer = answer.await;
                    let _ = mail.update(cx, |mail, cx| {
                        // It is gone if the user closed it, and this task with it.
                        let Some(brief) = &mut mail.brief else { return };
                        brief.state = match answer {
                            Ok(answer) => State::Ready(helper, answer),
                            Err(trouble) => {
                                replies::note(trouble);
                                State::Nothing(replies::words(trouble, helper).into())
                            }
                        };
                        mail.highlight_something(cx);
                        cx.notify();
                    });
                });
                (State::Thinking(helper), task)
            }
        };
        Briefing {
            key,
            parts,
            subject,
            state,
            _leash: leash,
            _asking: asking,
        }
    }

    /// When it closes. An answer stays, for whoever comes back to it.
    pub fn stop_brief(&mut self) {
        self.brief
            .take_if(|it| !matches!(it.state, State::Ready(..)));
    }

    /// What it says while there is no summary, for `report`.
    #[cfg(feature = "driver")]
    pub fn brief_says(&self) -> Option<String> {
        self.brief.as_ref().map(|it| match &it.state {
            State::Thinking(_) => "thinking".into(),
            State::Ready(..) => "ready".into(),
            State::Nothing(why) => why.to_string(),
        })
    }

    /// Helpers were turned off, or it is another one now. An answer stays.
    pub fn give_up_brief(&mut self) {
        let thinks = |it: &mut Briefing| matches!(it.state, State::Thinking(_));
        if let Some(brief) = self.brief.take_if(thinks) {
            self.brief = Some(Briefing {
                state: State::Nothing("Stopped, because the settings changed".into()),
                // The program ends with the old ones.
                _leash: Leash::default(),
                _asking: Task::ready(()),
                ..brief
            });
        }
    }

    /// The conversation can leave while this is open, such as when it is archived elsewhere.
    pub fn leave_old_brief(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current().map(|it| &it.key);
        let is_it = self.brief.as_ref().map(|it| &it.key) == current;
        if self.shows_brief() && !is_it {
            self.close_overlay(window, cx);
        }
    }

    pub fn fact_entries(&self) -> Vec<Entry> {
        let facts = self.brief.iter().flat_map(Briefing::facts).enumerate();
        let entry = |(ix, fact): (usize, &Fact)| Entry {
            group: name_of(fact.kind),
            name: fact.name.clone(),
            shortcut: "".into(),
            checked: false,
            note: String::new(),
            choice: Choice::Fact(ix),
        };
        facts.map(entry).collect()
    }

    pub fn brief_keys(&self) -> &'static [(&'static str, &'static str)] {
        match self.brief.as_ref().map(|it| &it.state) {
            Some(State::Ready(_, brief)) if !brief.facts.is_empty() => KEYS,
            Some(State::Ready(..)) => NO_FACTS_KEYS,
            Some(State::Nothing(..)) => FAILED_KEYS,
            _ => WAITING_KEYS,
        }
    }

    pub fn use_fact(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(brief) = &self.brief else { return };
        let Some(fact) = brief.facts().get(ix) else {
            return;
        };
        let open = |address: &str, cx: &App| match logs_opens() {
            true => println!("open {address}"),
            false => cx.open_url(address),
        };
        match Use::of(fact) {
            Use::Copy => self.copy_fact(ix, cx),
            Use::Map => open(&map_of(&fact.value), cx),
            Use::Track(_) => {
                if let Some((_, page)) = &fact.track {
                    open(page, cx);
                }
            }
            Use::Calendar => {
                let Some(event) = fact.event(&brief.subject) else {
                    return;
                };
                if let Err(error) = self.files.open_made("Event.ics", event.as_bytes(), cx) {
                    self.tell(error.to_string(), cx);
                }
            }
        }
    }

    pub fn copy_highlighted(&mut self, cx: &mut Context<Self>) {
        if let Some(Choice::Fact(ix)) = self.highlighted(cx) {
            self.copy_fact(ix, cx);
        }
    }

    fn copy_fact(&mut self, ix: usize, cx: &mut Context<Self>) {
        let fact = self.brief.as_ref().and_then(|it| it.facts().get(ix));
        if let Some(value) = fact.map(|it| it.to_copy().to_owned()) {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            self.tell(format!("Copied {value}"), cx);
        }
    }

    /// In the place of the message.
    pub fn render_brief(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overlay = self.overlay.as_ref()?;
        let brief = self.brief.as_ref()?;
        let colors = look.colors;
        let top = div()
            .flex_none()
            .px(px(24.))
            .pt(px(20.))
            .pb(px(16.))
            .max_w(px(size::MESSAGE_MAX_W + 48.))
            .set(text::BODY);
        let content = match &brief.state {
            State::Thinking(helper) => {
                let says = format!("{} is reading the conversation…", helper.name());
                let line = top.flex().items_center().gap(px(10.));
                let spinner = loading::spinner(16., colors.muted);
                let line = line.child(spinner).child(says).text_color(colors.muted);
                vec![line.into_any_element()]
            }
            State::Nothing(why) => {
                let button = div()
                    .id("to-settings")
                    .mt(px(12.))
                    .cursor_pointer()
                    .child(bold("Open the settings").text_color(colors.accent))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.press(Command::Settings, window, cx);
                    }));
                let says = top.child(format!("{why}."));
                vec![says.child(button).into_any_element()]
            }
            State::Ready(helper, answer) => {
                let wants = (!answer.wants.is_empty()).then(|| {
                    div()
                        .mt(px(12.))
                        .pl(px(12.))
                        .border_l_2()
                        .border_color(colors.accent)
                        .child(bold("What they want from you").set(text::META))
                        .child(answer.wants.clone())
                });
                let lines = answer.summary.iter().enumerate();
                let lines = lines.map(|(ix, line)| {
                    div()
                        .when(ix > 0, |this| this.mt(px(6.)))
                        .child(line.clone())
                });
                let who = div()
                    .mt(px(12.))
                    .set(text::SMALL)
                    .text_color(colors.muted)
                    .child(format!(
                        "Written by {}, which can be wrong. The message says what is true.",
                        helper.name()
                    ));
                let summary = top.children(lines).children(wants).child(who);
                let highlighted = self.highlighted(cx);
                let facts = answer.facts.iter().enumerate().map(|(ix, fact)| {
                    let is_it = highlighted == Some(Choice::Fact(ix));
                    let row = self.render_fact(ix, fact, is_it, look, cx);
                    row.into_any_element()
                });
                std::iter::once(summary.into_any_element())
                    .chain(facts)
                    .collect()
            }
        };
        let list = div()
            .id("choices")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&overlay.scroll)
            .children(content);
        // There is no other place for it while this is open.
        let says = self.files.says().map(|says| {
            div()
                .flex_none()
                .h(px(size::ROW_H))
                .px(px(24.))
                .flex()
                .items_center()
                .border_t_1()
                .border_color(colors.line)
                .text_color(colors.positive)
                .child(div().min_w_0().truncate().child(says.clone()))
        });
        Some(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(list)
                        .vertical_scrollbar(&overlay.scroll),
                )
                .children(says)
                .into_any_element(),
        )
    }

    fn render_fact(
        &self,
        ix: usize,
        fact: &Fact,
        highlighted: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        // As it was understood, with the words of the mail beside it to compare.
        let details = match (fact.when(), fact.value.is_empty()) {
            (Some(when), true) => when,
            (Some(when), false) => format!("{when} (“{}”)", fact.value),
            (None, _) => fact.value.clone(),
        };
        let button = |id: &'static str, name: SharedString, copies: bool| {
            div()
                .id((id, ix))
                .flex_none()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(size::RADIUS_BUTTON))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.accent)
                .cursor_pointer()
                .hover(move |style| style.bg(colors.fill()))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.highlight(ix, cx);
                    match copies {
                        true => this.copy_fact(ix, cx),
                        false => this.use_fact(ix, cx),
                    }
                }))
        };
        let how = Use::of(fact);
        let buttons = div()
            .flex()
            .flex_none()
            .gap(px(4.))
            .mr(px(-8.))
            .when(how != Use::Copy, |this| {
                this.child(button("use", how.name(), false))
            })
            .child(button("copy", "Copy".into(), true));
        let kind = div().text_color(colors.muted).child(name_of(fact.kind));
        let details = div().text_color(colors.text_soft).child(details);
        let name = bold(fact.name.clone());
        let row = div()
            .id(("choice", ix))
            .relative()
            .flex_none()
            .w_full()
            .pl(px(24.))
            .pr(layout.margin())
            .py(px(8.))
            .border_t_1()
            .border_color(colors.line)
            .role(Role::ListBoxOption)
            .aria_label(format!("{}: {}", fact.name, fact.to_copy()))
            .aria_selected(highlighted)
            .group("row")
            .when(highlighted, |this| {
                this.child(mark_current(&colors)).aria_active_descendant()
            })
            .when(!highlighted, |this| this.child(mark_hovered(&colors)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.highlight(ix, cx);
                cx.notify();
            }));
        if narrow {
            return row
                .child(kind.set(text::SMALL))
                .child(name)
                .child(details)
                .child(buttons.ml(px(-8.)));
        }
        row.flex()
            .items_center()
            .gap(px(16.))
            .child(kind.flex_none().w(px(72.)))
            .child(div().flex_1().min_w_0().child(name).child(details))
            .child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::map_of;

    #[test]
    fn a_place_is_only_something_to_look_for() {
        assert_eq!(
            map_of("5 Main St & x=1#a"),
            "https://maps.apple.com/?q=5+Main+St+%26+x%3D1%23a"
        );
    }
}
