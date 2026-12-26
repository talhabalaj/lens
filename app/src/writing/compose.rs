//! Writing mail, in a window of its own: the top holds who it goes to and what it is about, and the
//! text is below it. All of it is plain text, so nothing that a stranger wrote is ever shown as more than that here.

use std::{
    cell::OnceCell,
    collections::HashSet,
    ops::Range,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;
use mail_core::{
    Draft, DraftNote, Hold as _, Kind, Leaving, MOST_BYTES, Outgoing, Person, Place, Sender, Store,
    TOO_LARGE, UNDO_SEND, read_people, write_person,
};

use crate::{
    Mail, Message,
    command::Command,
    fixtures,
    lens::{bold, news_line, with_button},
    letter,
    links::logs_opens,
    mailbox::{Mailbox, describe_size},
    replies::Offer,
    theme::{Colors, Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text},
    toolbar::tip,
};

/// How long typing goes on before it is saved.
const SAVE: Duration = Duration::from_millis(250);
/// How soon quitting again means it.
const QUIT_AGAIN: Duration = Duration::from_secs(10);
const STILL_ATTACHING: &str = "A file is still being attached. Send again when it is there.";
const ATTACHING_BEFORE_NEXT: &str =
    "A file is still being attached. Ask for the other mail again when it is there.";
const MOST_SUGGESTIONS: usize = 5;
/// How far everything keeps from the left edge, and how high a field is, as in Mail.
const SIDE: f32 = 24.;
const FIELD_H: f32 = 40.;

/// What can be done about mail that is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    New,
    Reply,
    ReplyAll,
    Forward,
    Open(i64),
    /// The user says what became of a mail when nobody else can.
    WasSent(i64, bool),
    Send,
    Attach,
    Detach(usize),
    DetachLast,
    Discard,
    /// Undoes sending or discarding, also when something else was done since.
    TakeBack,
    Close,
    NextField,
    PreviousField,
    /// Shows the field for hidden copies.
    Copies,
    SwitchSender,
    Suggestion(bool),
    Accept,
    /// Writes the suggested reply into the mail.
    TakeOffer,
    NextOffer(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    To,
    Cc,
    Bcc,
    Subject,
    Body,
}

pub struct Compose {
    window: AnyWindowHandle,
    /// As it was saved last, or as it began.
    draft: Draft,
    lines: [Entity<InputState>; 4],
    body: Entity<TextareaState>,
    /// The field for hidden copies is shown.
    copies: bool,
    /// Something changed that is in no field.
    changed: bool,
    problem: Option<SharedString>,
    suggestions: Option<Suggestions>,
    /// A reply in grey, as long as the user has written nothing.
    pub offer: Option<Offer>,
    saving: Option<Task<()>>,
    /// How many files are being read. They are in no draft yet.
    attaching: usize,
    _typing: Vec<Subscription>,
}

struct Suggestions {
    field: Field,
    /// What of the field a choice takes the place of.
    typed: Range<usize>,
    people: Vec<Person>,
    highlighted: usize,
}

/// Drafts that were thrown away at once.
struct ThrownAway {
    ids: Vec<i64>,
    /// Their rows if that was in the list, each with its place. Otherwise it was the open one.
    rows: Vec<(usize, Message)>,
}

/// Everything about written mail that the window knows.
pub struct Desk {
    /// Made when it is needed first for sample mail.
    store: OnceCell<Arc<Mutex<Store>>>,
    window: AnyWindowHandle,
    pub compose: Option<Compose>,
    /// The window for it is not there yet.
    opening: bool,
    drafts: Vec<DraftNote>,
    outbox: Vec<Outgoing>,
    /// Good news for the row below the list.
    pub news: Option<SharedString>,
    /// Can still be brought back.
    discarded: Option<ThrownAway>,
    people: Arc<Vec<Person>>,
    /// The addresses that mail can go out from, and the one of the mailbox.
    senders: Vec<Sender>,
    account: Option<String>,
    ticking: Option<Task<()>>,
    quit_asked: Option<Instant>,
    _quit: Subscription,
}

fn now() -> i64 {
    Timestamp::now().as_millisecond()
}

impl Desk {
    pub fn new(mailbox: &Mailbox, window: &Window, cx: &mut Context<Mail>) -> Self {
        let store = OnceCell::new();
        if let Some(live) = mailbox.store() {
            let _ = store.set(live);
        }
        let mut desk = Self {
            store,
            window: window.window_handle(),
            compose: None,
            opening: false,
            drafts: vec![],
            outbox: vec![],
            news: None,
            discarded: None,
            people: Arc::default(),
            senders: vec![],
            account: None,
            ticking: None,
            quit_asked: None,
            _quit: cx.on_app_quit(|mail, cx| {
                mail.save_written(cx);
                async {}
            }),
        };
        desk.read();
        desk
    }

    fn read(&mut self) {
        let Some(store) = self.store.get() else {
            return;
        };
        let store = store.hold();
        self.drafts = store.drafts().unwrap_or_default();
        self.outbox = store.outbox().unwrap_or_default();
        self.senders = store.senders().unwrap_or_default();
        self.account = store.account().unwrap_or_default();
    }

    fn waiting(&self) -> Option<&Outgoing> {
        let waits = |it: &&Outgoing| matches!(it.state, Leaving::Waiting(_));
        self.outbox.iter().rev().find(waits)
    }

    /// There is still time to undo sending.
    pub fn is_counting(&self) -> bool {
        let counts = |it: &Outgoing| matches!(it.state, Leaving::Waiting(due) if due > now());
        self.outbox.iter().any(counts)
    }

    /// The last draft in a conversation that is not on its way.
    fn draft_in(&self, thread: &str) -> Option<&DraftNote> {
        let is_it = |it: &&DraftNote| it.thread_id.as_deref() == Some(thread) && !it.leaving;
        self.drafts.iter().find(is_it)
    }

    /// The draft that Gmail lists under this conversation.
    pub fn draft_id(&self, thread: &str) -> Option<i64> {
        let is_it = |it: &&DraftNote| it.listed_in.as_deref() == Some(thread) && !it.leaving;
        let listed = self.drafts.iter().find(is_it);
        listed.or(self.draft_in(thread)).map(|draft| draft.id)
    }

    /// All drafts that a row in the list of drafts stands for.
    fn drafts_of(&self, thread: &str) -> Vec<i64> {
        let is_it = |it: &&DraftNote| it.listed_in.as_deref() == Some(thread) && !it.leaving;
        self.drafts.iter().filter(is_it).map(|it| it.id).collect()
    }

    pub fn has_draft(&self, thread: &str) -> bool {
        self.draft_in(thread).is_some()
    }
}

impl Compose {
    fn line(&self, field: Field) -> Option<&Entity<InputState>> {
        Some(match field {
            Field::To => &self.lines[0],
            Field::Cc => &self.lines[1],
            Field::Bcc => &self.lines[2],
            Field::Subject => &self.lines[3],
            Field::Body => return None,
        })
    }

    fn read(&self, cx: &App) -> Draft {
        let [to, cc, bcc, subject] = &self.lines;
        let value = |line: &Entity<InputState>| line.read(cx).value().to_string();
        let mut draft = self.draft.clone();
        draft.to = value(to);
        draft.cc = value(cc);
        draft.bcc = value(bcc);
        draft.subject = value(subject);
        draft.body = self.body.read(cx).value().to_string();
        draft
    }

    fn focus(&self, field: Field, window: &mut Window, cx: &mut App) {
        match self.line(field) {
            Some(line) => line.update(cx, |line, cx| line.focus(window, cx)),
            None => self.body.update(cx, |body, cx| body.focus(window, cx)),
        }
    }

    fn fields(&self) -> Vec<Field> {
        let hidden = self.copies.then_some(Field::Bcc);
        [Field::To, Field::Cc]
            .into_iter()
            .chain(hidden)
            .chain([Field::Subject, Field::Body])
            .collect()
    }

    fn focused(&self, window: &Window, cx: &App) -> Option<Field> {
        self.fields().into_iter().find(|&field| {
            let handle = match self.line(field) {
                Some(line) => line.read(cx).focus_handle(cx),
                None => self.body.read(cx).focus_handle(cx),
            };
            handle.is_focused(window)
        })
    }

    /// Puts the cursor into the text.
    pub fn write_text(&self, window: &mut Window, cx: &mut App) {
        self.focus(Field::Body, window, cx);
    }

    /// The user has not begun to write the text.
    fn is_blank(&self, cx: &App) -> bool {
        let body = self.body.read(cx).value();
        own_end(&body) == 0
    }

    /// The keyboard is busy putting a character together.
    fn is_composing(&self, cx: &App) -> bool {
        self.body.read(cx).is_composing()
            || self.lines.iter().any(|line| line.read(cx).is_composing())
    }
}

/// Where the user's own words end, before the signature and what is quoted.
fn own_end(body: &str) -> usize {
    let ends = ["\n\n-- \n", "\n\nOn ", "\n\n---------- "];
    let ends = ends.iter().filter_map(|end| body.find(end));
    ends.min().unwrap_or(body.len())
}

/// The people for what is typed last in a field, best first.
fn suggest(people: &[Person], value: &str, others: &str) -> Option<(Range<usize>, Vec<Person>)> {
    let typed = value.rsplit([',', ';']).next()?.trim_start();
    let start = value.len() - typed.len();
    let query = typed.trim_end().to_lowercase();
    if query.is_empty() || query.contains(['<', '"']) {
        return None;
    }
    // Not who has it already.
    let known =
        [value.strip_suffix(typed)?, others].map(|typed| read_people(typed).unwrap_or_default());
    let known = known.concat();
    let fits = |person: &&Person| {
        let (name, address) = (person.name.to_lowercase(), person.address.to_lowercase());
        let begins = |text: &str| {
            text.match_indices(&query).any(|(at, _)| {
                let before = text.split_at(at).0.chars().next_back();
                before.is_none_or(|before| !before.is_alphanumeric())
            })
        };
        (begins(&name) || begins(&address))
            && address != query
            && !known.iter().any(|it| it.address.to_lowercase() == address)
    };
    let found: Vec<_> = people
        .iter()
        .filter(fits)
        .take(MOST_SUGGESTIONS)
        .cloned()
        .collect();
    (!found.is_empty()).then_some((start..value.len(), found))
}

/// Whoever it goes to, short enough for one row.
fn short_people(typed: &str) -> String {
    let people = read_people(typed).unwrap_or_default();
    match &people[..] {
        [] if typed.trim().is_empty() => "nobody yet".into(),
        [] => typed.trim().into(),
        [one] => one.name.clone(),
        [first, rest @ ..] => format!("{} and {} more", first.name, rest.len()),
    }
}

impl Mail {
    pub fn is_writing(&self) -> bool {
        self.desk.compose.is_some() || self.desk.opening
    }

    /// Brings the window with the mail that is written to the front.
    fn show_letter(&self, cx: &mut Context<Self>) {
        if let Some(window) = self.desk.compose.as_ref().map(|it| it.window) {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.activate_window());
            });
        }
    }

    /// Closes that window, once nobody is busy with it.
    fn close_letter(window: AnyWindowHandle, cx: &mut Context<Self>) {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        });
    }

    /// What the window is called, among others in the menu bar.
    pub fn letter_title(&self, cx: &App) -> String {
        let compose = self.desk.compose.as_ref();
        let subject = compose.map(|it| it.lines[3].read(cx).value().trim().to_owned());
        match subject {
            Some(subject) if !subject.is_empty() => subject,
            _ => "New Message".into(),
        }
    }

    /// The mail that is written, for `report`.
    #[cfg(feature = "driver")]
    pub fn letter_draft(&self, cx: &App) -> Option<Draft> {
        self.desk.compose.as_ref().map(|it| it.read(cx))
    }

    /// There is somebody to send it to.
    pub fn has_recipient(&self, cx: &App) -> bool {
        let compose = self.desk.compose.as_ref();
        compose.is_some_and(|it| {
            let [to, cc, bcc, _] = &it.lines;
            [to, cc, bcc]
                .iter()
                .any(|line| !line.read(cx).value().trim().is_empty())
        })
    }

    pub fn is_suggesting(&self) -> bool {
        let compose = self.desk.compose.as_ref();
        compose.is_some_and(|it| it.suggestions.is_some())
    }

    pub fn drafts_store(&self) -> Arc<Mutex<Store>> {
        let make = || {
            let samples = fixtures::samples(self.inbox());
            let store = Store::of_samples(samples).or_else(|_| Store::of_samples(vec![]));
            Arc::new(Mutex::new(store.expect("memory is there")))
        };
        self.desk.store.get_or_init(make).clone()
    }

    /// Opens a new mail with what a `mailto:` address says. Sends nothing, and attaches nothing.
    pub fn write_to(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.mailbox.can_change() {
            return false;
        }
        let senders = self.drafts_store().hold().senders();
        let Some(draft) = mail_core::from_mailto(address, &senders.unwrap_or_default()) else {
            return false;
        };
        if self.make_room(cx) {
            // It says there that the mail before is saved.
            let news = self.desk.news.take();
            self.begin(draft, vec![], window, cx);
            self.desk.news = news;
        }
        true
    }

    /// Puts the mail that is written among the drafts, because another one was asked for. `false` if
    /// it has to stay open. It says why.
    fn make_room(&mut self, cx: &mut Context<Self>) -> bool {
        self.desk.news = None;
        let Some(compose) = &mut self.desk.compose else {
            // For a moment there is a window without a mail.
            return !self.desk.opening;
        };
        if compose.attaching > 0 {
            compose.problem = Some(ATTACHING_BEFORE_NEXT.into());
            cx.notify();
        } else {
            self.close_compose(cx);
        }
        if self.desk.compose.is_some() {
            self.show_letter(cx);
        }
        self.desk.compose.is_none()
    }

    /// Goes on with a draft, from where there is no window at hand.
    pub fn open_draft_later(&self, id: i64, cx: &mut Context<Self>) {
        let (window, mail) = (self.desk.window, cx.entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                mail.update(cx, |mail, cx| mail.open_draft(id, window, cx));
            });
        });
    }

    /// Opens a new mail, from where there is no window at hand.
    pub fn write_to_later(&self, address: &str, cx: &mut Context<Self>) {
        let (window, mail, address) = (self.desk.window, cx.entity(), address.to_owned());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                mail.update(cx, |mail, cx| mail.write_to(&address, window, cx))
            });
        });
    }

    pub fn write(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::New | Act::Reply | Act::ReplyAll | Act::Forward => self.start(act, window, cx),
            Act::Open(id) => self.open_draft(id, window, cx),
            Act::WasSent(id, sent) => {
                let result = self.drafts_store().hold().settle_unclear(id, sent);
                if let Err(error) = result {
                    return self.say(error.to_string().into(), cx);
                }
                self.desk_changed(cx);
                self.mailbox.send_mail();
                if !sent {
                    self.open_draft(id, window, cx);
                }
            }
            Act::Send => self.send_written(window, cx),
            Act::Attach => self.choose_files(cx),
            Act::Detach(ix) => self.detach(ix, cx),
            Act::DetachLast => {
                let compose = self.desk.compose.as_ref();
                if let Some(last) = compose.and_then(|it| it.draft.files.len().checked_sub(1)) {
                    self.detach(last, cx);
                }
            }
            Act::Discard => self.discard(cx),
            Act::TakeBack => self.take_back(window, cx),
            Act::Close => {
                let Some(compose) = &mut self.desk.compose else {
                    return;
                };
                if compose.is_composing(cx) {
                    return;
                }
                let offered = compose.offer.take_if(|it| it.reply().is_some());
                if compose.suggestions.take().is_none() && offered.is_none() {
                    self.close_compose(cx);
                }
                cx.notify();
            }
            Act::NextField | Act::PreviousField => {
                self.step_field(act == Act::NextField, window, cx);
            }
            Act::Copies => {
                if let Some(compose) = &mut self.desk.compose {
                    compose.copies = true;
                    compose.focus(Field::Bcc, window, cx);
                    cx.notify();
                }
            }
            Act::SwitchSender => self.switch_sender(window, cx),
            Act::Suggestion(forward) => {
                let compose = self.desk.compose.as_mut();
                if let Some(it) = compose.and_then(|it| it.suggestions.as_mut()) {
                    let step = if forward { 1 } else { it.people.len() - 1 };
                    it.highlighted = (it.highlighted + step) % it.people.len();
                    cx.notify();
                }
            }
            Act::Accept => self.accept_suggestion(None, window, cx),
            Act::TakeOffer => self.take_offer(window, cx),
            Act::NextOffer(forward) => {
                let compose = self.desk.compose.as_mut();
                if let Some(offer) = compose.and_then(|it| it.offer.as_mut()) {
                    offer.step(forward);
                    cx.notify();
                }
            }
        }
    }

    fn start(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mailbox.can_change() {
            return;
        }
        if self.is_writing() {
            return self.show_letter(cx);
        }
        let store = self.drafts_store();
        let senders = store.hold().senders().unwrap_or_default();
        if act == Act::New {
            return self.begin(mail_core::new_mail(&senders), vec![], window, cx);
        }
        let Some(message) = self.current().filter(|_| !self.first_sync).cloned() else {
            return;
        };
        if self.elsewhere() == Some(&Place::Drafts) {
            // Nobody answers their own draft.
            return match self.desk.draft_id(&message.key) {
                Some(id) => self.open_draft(id, window, cx),
                None => self.refuse("This draft is still on its way", cx),
            };
        }
        let kind = match act {
            Act::Forward => Kind::Forward,
            _ => Kind::Reply,
        };
        // One that was begun goes on, or there would be two of them.
        let thread = &message.key;
        let begun = self
            .desk
            .drafts
            .iter()
            .filter(|it| it.thread_id.as_deref() == Some(thread) && !it.leaving);
        let begun = begun.filter_map(|it| store.hold().draft(it.id).ok()?);
        if let Some(id) = begun.filter(|it| it.kind == kind).find_map(|it| it.id) {
            return self.open_draft(id, window, cx);
        }
        let newest = message.parts.last();
        let key = newest.expect("a conversation has messages").key.clone();
        if !message.has_body() {
            self.want_current_bodies();
            return self.say(
                "This message is still on its way. Try again soon".into(),
                cx,
            );
        }
        let (original, me) = {
            let store = store.hold();
            let me = store.account().ok().flatten();
            (
                store.original(&key),
                me.unwrap_or_else(|| fixtures::ME.into()),
            )
        };
        let original = match original {
            Ok(Some(original)) => original,
            Ok(None) => return,
            Err(error) => return self.say(error.to_string().into(), cx),
        };
        let draft = match act {
            Act::Forward => mail_core::forward(&original, &senders),
            _ => mail_core::reply(&original, &me, &senders, act == Act::ReplyAll),
        };
        if draft.files.iter().map(|file| file.bytes).sum::<u64>() > MOST_BYTES {
            self.say(TOO_LARGE.into(), cx);
        }
        let parts = message.parts.iter().filter(|_| act != Act::Forward);
        let answers = parts.map(|it| it.key.clone()).collect();
        self.begin(draft, answers, window, cx);
    }

    /// Whether the keyboard goes to a suggested reply, and whether there are more of them.
    pub fn offers(&self, window: &Window, cx: &App) -> Option<bool> {
        let compose = self.desk.compose.as_ref()?;
        let replies = compose.offer.as_ref()?.replies();
        let writes = compose.focused(window, cx) == Some(Field::Body);
        (writes && !replies.is_empty()).then_some(replies.len() > 1)
    }

    fn take_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(compose) = &mut self.desk.compose else {
            return;
        };
        let reply = compose.offer.take_if(|it| it.reply().is_some());
        let reply = reply.and_then(|it| it.reply().cloned());
        // Typing may have been faster.
        if let Some(reply) = reply.filter(|_| compose.is_blank(cx)) {
            compose.body.update(cx, |body, cx| {
                body.set_selected_range(0..0, cx);
                body.replace(reply, window, cx);
                body.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn open_draft(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_writing() {
            // The other one stays the open one.
            return self.show_letter(cx);
        }
        let store = self.drafts_store();
        let found = store.hold().open_draft(id);
        match found {
            Ok(Some(draft)) => self.begin(draft, vec![], window, cx),
            Ok(None) => self.desk_changed(cx),
            Err(error) => self.say(error.to_string().into(), cx),
        }
    }

    /// Opens a window with this draft. A reply may be suggested, if it answers these messages.
    fn begin(
        &mut self,
        draft: Draft,
        answers: Vec<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_writing() {
            return self.show_letter(cx);
        }
        self.close_overlay(window, cx);
        self.stop_letters(cx);
        self.stop_going(cx);
        self.unsubscribing.leave();
        self.unsubscribing.said = None;
        self.desk.news = None;
        self.desk.discarded = None;
        self.desk.opening = true;
        let mail = cx.entity();
        // The new window draws at once, and asks this one for what is in it.
        cx.defer(move |cx| {
            letter::open(mail, cx, move |mail, window, cx| {
                mail.fill(draft, window, cx);
                if !answers.is_empty() {
                    mail.ask_for_replies(answers, cx);
                }
            });
        });
        cx.notify();
    }

    /// Enter in a line goes on to the next one.
    fn leave_field(&self, cx: &mut Context<Self>) {
        let Some(compose) = &self.desk.compose else {
            return;
        };
        let (window, mail) = (compose.window, cx.entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                mail.update(cx, |mail, cx| mail.step_field(true, window, cx));
            });
        });
    }

    /// Makes the fields for this draft, in the window that is for them.
    fn fill(&mut self, mut draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.opening = false;
        let problem = draft.failure.take().map(Into::into);
        let mut typing = vec![];
        let mut line =
            |field: Field, value: &str| {
                let line = cx.new(|cx| InputState::new(window, cx));
                line.update(cx, |line, cx| {
                    line.set_value(value.to_owned(), window, cx);
                    line.set_selected_range(value.len()..value.len(), cx);
                });
                typing.push(cx.subscribe(
                    &line,
                    move |this: &mut Self, _, event: &InputEvent, cx| match event {
                        InputEvent::Change => this.typed(field, cx),
                        InputEvent::PressEnter { .. } => this.leave_field(cx),
                        InputEvent::Blur => this.forget_suggestions(field, cx),
                        InputEvent::Focus => {}
                    },
                ));
                line
            };
        let lines = [
            line(Field::To, &draft.to),
            line(Field::Cc, &draft.cc),
            line(Field::Bcc, &draft.bcc),
            line(Field::Subject, &draft.subject),
        ];
        let body = cx.new(|cx| TextareaState::new(window, cx));
        body.update(cx, |body, cx| {
            body.set_value(draft.body.clone(), window, cx);
            let end = match draft.id {
                Some(_) => own_end(&draft.body),
                None => 0,
            };
            body.set_selected_range(end..end, cx);
        });
        typing.push(
            cx.subscribe(&body, |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.typed(Field::Body, cx);
                }
            }),
        );
        let compose = Compose {
            window: window.window_handle(),
            copies: !draft.bcc.is_empty(),
            changed: false,
            lines,
            body,
            problem,
            suggestions: None,
            offer: None,
            saving: None,
            attaching: 0,
            _typing: typing,
            draft,
        };
        let first = match compose.draft.to.is_empty() {
            true => Field::To,
            false if compose.draft.subject.is_empty() => Field::Subject,
            false => Field::Body,
        };
        compose.focus(first, window, cx);
        let _ = self.drafts_store().hold().set_open_draft(compose.draft.id);
        self.desk.compose = Some(compose);
        self.desk.read();
        let finder = self.mailbox.finder(self.inbox());
        let people = cx
            .background_executor()
            .spawn(async move { finder.with(Store::people).unwrap_or_default() });
        cx.spawn(async move |mail, cx| {
            let people = people.await;
            let _ = mail.update(cx, |mail, _| mail.desk.people = Arc::new(people));
        })
        .detach();
        cx.notify();
    }

    fn typed(&mut self, field: Field, cx: &mut Context<Self>) {
        let people = self.desk.people.clone();
        let Some(compose) = &mut self.desk.compose else {
            return;
        };
        if matches!(field, Field::To | Field::Cc | Field::Bcc)
            && let Some(line) = compose.line(field)
        {
            let others = [Field::To, Field::Cc, Field::Bcc].into_iter();
            let others = others.filter(|&other| other != field);
            let others = others.filter_map(|other| compose.line(other));
            let others: Vec<_> = others.map(|it| it.read(cx).value().to_string()).collect();
            let others = others.join(",");
            let line = line.read(cx);
            let value = line.value();
            // Not while something in the middle is corrected.
            let at_end = line.cursor() == value.len() && !line.is_composing();
            let found = at_end.then(|| suggest(&people, &value, &others)).flatten();
            compose.suggestions = found.map(|(typed, people)| Suggestions {
                field,
                typed,
                people,
                highlighted: 0,
            });
        }
        if field == Field::Body && !compose.is_blank(cx) {
            compose.offer = None;
        }
        // It may be what was wrong.
        compose.problem = None;
        if compose.saving.is_none() {
            compose.saving = Some(cx.spawn(async move |mail, cx| {
                cx.background_executor().timer(SAVE).await;
                let _ = mail.update(cx, Self::save_written);
            }));
        }
        cx.notify();
    }

    fn forget_suggestions(&mut self, field: Field, cx: &mut Context<Self>) {
        if let Some(compose) = &mut self.desk.compose
            && compose
                .suggestions
                .as_ref()
                .is_some_and(|it| it.field == field)
        {
            compose.suggestions = None;
            cx.notify();
        }
    }

    /// Saves what is written, if it is different from before. `false` when that did not work, and the
    /// words are only in the window.
    fn save_written(&mut self, cx: &mut Context<Self>) -> bool {
        let store = self.drafts_store();
        let Some(compose) = &mut self.desk.compose else {
            return true;
        };
        compose.saving = None;
        let mut draft = compose.read(cx);
        if draft == compose.draft && !compose.changed {
            return true;
        }
        let result = {
            let mut store = store.hold();
            let result = store.save_draft(&mut draft);
            if result.is_ok() {
                let _ = store.set_open_draft(draft.id);
            }
            result
        };
        let is_saved = result.is_ok();
        match result {
            Ok(()) => {
                compose.draft = draft;
                compose.changed = false;
            }
            Err(error) => compose.problem = Some(format!("Not saved: {error}").into()),
        }
        self.mailbox.send_mail();
        self.desk.read();
        cx.notify();
        is_saved
    }

    /// Keeps what is written, unless nothing is, and closes its window.
    pub fn close_compose(&mut self, cx: &mut Context<Self>) {
        if self.desk.compose.is_none() {
            return;
        }
        if !self.save_written(cx) {
            // It is only here, so it has to stay here.
            let problem = self.desk.compose.as_ref().and_then(|it| it.problem.clone());
            return self.say(problem.unwrap_or_default(), cx);
        }
        let compose = self.desk.compose.take();
        if let Some(compose) = &compose {
            Self::close_letter(compose.window, cx);
        }
        let lost = compose.as_ref().map_or(0, |it| it.attaching);
        let kept = compose.is_some_and(|it| it.draft.id.is_some());
        let _ = self.drafts_store().hold().set_open_draft(None);
        if kept {
            self.last = None;
            self.failure = None;
            self.desk.news = Some("Draft saved".into());
            self.show_slip(cx);
        }
        if lost > 0 {
            let says = match kept {
                true => "Draft saved, but without the file that was not attached yet",
                false => "Closed before the file was attached",
            };
            self.say(says.into(), cx);
        }
        self.mailbox.send_mail();
        self.desk_changed(cx);
    }

    fn send_written(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is in the draft would go out, and not what is in the window.
        if !self.save_written(cx) {
            return;
        }
        let store = self.drafts_store();
        let Some(compose) = &mut self.desk.compose else {
            return;
        };
        if compose.attaching > 0 {
            compose.problem = Some(STILL_ATTACHING.into());
            return cx.notify();
        }
        let mut draft = compose.draft.clone();
        let result = {
            let mut store = store.hold();
            // A forward may go out as it began.
            let saved = match draft.id {
                Some(_) => Ok(()),
                None => store.save_draft(&mut draft),
            };
            saved.and_then(|()| store.send_draft(draft.id.expect("it was saved"), UNDO_SEND))
        };
        compose.draft = draft;
        if let Err(error) = result {
            compose.problem = Some(error.to_string().into());
            compose.focus(Field::To, window, cx);
            return cx.notify();
        }
        Self::close_letter(compose.window, cx);
        self.desk.compose = None;
        // So that Z takes back the mail, and not what was done before.
        self.last = None;
        self.slip = None;
        self.failure = None;
        self.mailbox.send_mail();
        self.desk_changed(cx);
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        let Some(compose) = self.desk.compose.take() else {
            return;
        };
        Self::close_letter(compose.window, cx);
        self.last = None;
        self.failure = None;
        if let Some(id) = compose.draft.id {
            // With the last words, in case it is brought back.
            let mut draft = compose.read(cx);
            let store = self.drafts_store();
            let mut store = store.hold();
            let saved = match draft == compose.draft {
                true => Ok(()),
                false => store.save_draft(&mut draft),
            };
            let id = draft.id.unwrap_or(id);
            let result = saved.and_then(|()| store.discard(id));
            drop(store);
            if let Err(error) = result {
                return self.say(error.to_string().into(), cx);
            }
            self.desk.discarded = Some(ThrownAway {
                ids: vec![id],
                rows: vec![],
            });
            self.desk.news = Some("Draft thrown away".into());
            self.show_slip(cx);
        }
        self.mailbox.send_mail();
        self.desk_changed(cx);
    }

    /// Throws away the drafts in these rows of the list.
    pub fn throw_away(&mut self, keys: &[SharedString], cx: &mut Context<Self>) {
        let (mut ids, mut wanted) = (vec![], HashSet::new());
        for key in keys {
            let drafts = self.desk.drafts_of(key);
            if !drafts.is_empty() {
                wanted.insert(key.clone());
                ids.extend(drafts);
            }
        }
        if ids.is_empty() {
            return self.refuse("This draft is still on its way. Try again soon", cx);
        }
        let open = self.desk.compose.as_ref().and_then(|it| it.draft.id);
        if open.is_some_and(|id| ids.contains(&id)) {
            return self.refuse("This draft is open in its own window", cx);
        }
        let store = self.drafts_store();
        let result = {
            let store = store.hold();
            ids.iter().try_for_each(|id| store.discard(*id))
        };
        let rows = self.list.find(&wanted);
        self.last = None;
        self.failure = None;
        self.desk.news = Some(match ids.len() {
            1 => "Draft thrown away".into(),
            count => format!("{count} drafts thrown away").into(),
        });
        // Also if one of them failed, to bring back the others.
        self.desk.discarded = Some(ThrownAway { ids, rows });
        self.list.touch();
        let stays = self.list.refresh(&wanted, vec![]);
        if let Err(error) = result {
            self.failure = Some(error.to_string().into());
        }
        self.show_slip(cx);
        self.mailbox.send_mail();
        self.desk_changed(cx);
        self.read_again(cx);
        if !stays {
            self.arrive(cx);
        }
    }

    /// Brings back what was thrown away: into the list if it was there, or open as it was.
    fn undo_throwing(&mut self, thrown: ThrownAway, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.drafts_store();
        let result = {
            let store = store.hold();
            let back = thrown.ids.iter().map(|id| store.bring_back(*id));
            back.collect::<mail_core::Result<Vec<_>>>()
        };
        self.desk.news = None;
        self.slip = None;
        self.desk_changed(cx);
        // The time until they are gone for good may be over.
        self.mailbox.send_mail();
        let all = match result {
            Ok(found) => found.into_iter().all(|it| it),
            Err(error) => return self.say(error.to_string().into(), cx),
        };
        if let ([id], []) = (&thrown.ids[..], &thrown.rows[..])
            && all
        {
            return self.open_draft(*id, window, cx);
        }
        if self.lists_drafts() {
            let first = thrown.rows.first().map(|(_, it)| it.key.clone());
            if all {
                self.list.put_back(thrown.rows);
            }
            if let Some(first) = first {
                self.list.show(&first);
            }
            self.read_again(cx);
            self.arrive(cx);
        }
        if !all {
            self.say("Too late, it is gone".into(), cx);
        }
    }

    /// Takes back the mail that was sent last, or the draft that was thrown away.
    pub fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thrown) = self.desk.discarded.take() {
            return self.undo_throwing(thrown, window, cx);
        }
        let Some(id) = self.desk.waiting().map(|it| it.draft) else {
            return;
        };
        let result = self.drafts_store().hold().take_back(id);
        self.desk_changed(cx);
        match result {
            Ok(true) => self.open_draft(id, window, cx),
            Ok(false) => self.say("Too late, it is on its way".into(), cx),
            Err(error) => self.say(error.to_string().into(), cx),
        }
    }

    pub fn can_take_back(&self) -> bool {
        self.desk.discarded.is_some() || self.desk.waiting().is_some()
    }

    /// What to do now that a mail went out, or did not.
    pub fn mail_left(&mut self, draft: i64, cx: &mut Context<Self>) {
        let to = self.desk.outbox.iter().find(|it| it.draft == draft);
        let to = to.map(|it| short_people(&it.to));
        self.desk_changed(cx);
        // It is no draft any more, so that list is different too.
        if self.elsewhere() == Some(&Place::Drafts) {
            self.read_again(cx);
        }
        // Not over the way to undo something else.
        if self.slip.is_none() || self.last.is_none() {
            self.failure = None;
            self.desk.news = Some(match to {
                Some(to) => format!("Sent to {to}").into(),
                None => "Sent".into(),
            });
            self.show_slip(cx);
        }
    }

    /// Reads again what is written and what is on its way.
    pub fn desk_changed(&mut self, cx: &mut Context<Self>) {
        self.desk.read();
        if self.desk.is_counting() && self.desk.ticking.is_none() {
            self.desk.ticking = Some(cx.spawn(async move |mail, cx| {
                loop {
                    let pause = Duration::from_millis(250);
                    cx.background_executor().timer(pause).await;
                    match mail.update(cx, Mail::tick) {
                        Ok(true) => {}
                        _ => return,
                    }
                }
            }));
        }
        cx.notify();
    }

    /// Counts down. `false` when there is nothing left to count.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let is_demo = self.mailbox.store().is_none();
        let is_due = |it: &&Outgoing| matches!(it.state, Leaving::Waiting(due) if due <= now());
        let due = self.desk.outbox.iter().find(is_due).map(|it| it.draft);
        if let Some(id) = due.filter(|_| is_demo) {
            // Sample mail goes nowhere.
            {
                let store = self.drafts_store();
                let mut store = store.hold();
                let _ = store.take_back(id);
                let _ = store.discard(id);
            }
            self.mail_left(id, cx);
        }
        cx.notify();
        let more = self.desk.is_counting();
        if !more {
            self.desk.ticking = None;
        }
        more
    }

    fn step_field(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(compose) = &mut self.desk.compose else {
            return;
        };
        compose.suggestions = None;
        let fields = compose.fields();
        let at = compose.focused(window, cx);
        let at = at.and_then(|at| fields.iter().position(|&it| it == at));
        let step = if forward { 1 } else { fields.len() - 1 };
        let next = fields[at.map_or(0, |at| (at + step) % fields.len())];
        compose.focus(next, window, cx);
        cx.notify();
    }

    fn accept_suggestion(
        &mut self,
        position: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(compose) = &mut self.desk.compose else {
            return;
        };
        let Some(chosen) = compose.suggestions.take() else {
            return;
        };
        let person = &chosen.people[position.unwrap_or(chosen.highlighted)];
        if let Some(line) = compose.line(chosen.field) {
            line.update(cx, |line, cx| {
                line.focus(window, cx);
                line.set_selected_range(chosen.typed, cx);
                line.replace(format!("{}, ", write_person(person)), window, cx);
            });
        }
        cx.notify();
    }

    fn switch_sender(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let senders = self.drafts_store().hold().senders();
        let senders = senders.unwrap_or_default();
        let Some(compose) = self.desk.compose.as_mut().filter(|_| senders.len() > 1) else {
            return;
        };
        let mut draft = compose.read(cx);
        let now = sender_of(&senders, draft.from.as_deref());
        let next = (now.unwrap_or(0) + 1) % senders.len();
        mail_core::send_from(&mut draft, &senders, &senders[next].address);
        let (body, cursor) = (draft.body.clone(), compose.body.read(cx).cursor());
        compose.body.update(cx, |state, cx| {
            if *state.value() != *body {
                state.set_value(body.clone(), window, cx);
                let cursor = body.floor_char_boundary(cursor.min(own_end(&body)));
                state.set_selected_range(cursor..cursor, cx);
            }
        });
        compose.draft.from = draft.from;
        compose.changed = true;
        self.save_written(cx);
    }

    fn choose_files(&mut self, cx: &mut Context<Self>) {
        let Some(mail) = self.written_now() else {
            return;
        };
        if logs_opens() {
            let chosen = std::env::var_os("MAIL_ATTACH").map(PathBuf::from);
            return self.attach(mail, Vec::from_iter(chosen), cx);
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await.ok()?.ok()??;
            this.update(cx, |this, cx| this.attach(mail, chosen, cx))
                .ok()
        })
        .detach();
    }

    /// Tells the mail in the window from another one that is there later.
    fn written_now(&self) -> Option<EntityId> {
        let compose = self.desk.compose.as_ref()?;
        Some(compose.body.entity_id())
    }

    /// The mail in the window, if it is still this one.
    fn written(&mut self, mail: EntityId) -> Option<&mut Compose> {
        let compose = self.desk.compose.as_mut()?;
        (compose.body.entity_id() == mail).then_some(compose)
    }

    /// Copies these files into this mail, and into no other that is open by then.
    fn attach(&mut self, mail: EntityId, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let count = paths.len();
        let Some(compose) = self.written(mail).filter(|_| count > 0) else {
            return;
        };
        compose.attaching += count;
        cx.notify();
        let read = cx.background_executor().spawn(async move {
            let read = |path: PathBuf| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let name = name.into_owned();
                let about = std::fs::metadata(&path).map_err(|error| error.to_string())?;
                if !about.is_file() {
                    return Err(format!("“{name}” is a folder"));
                }
                if about.len() > MOST_BYTES {
                    return Err(TOO_LARGE.into());
                }
                let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
                Ok((name, bytes))
            };
            paths.into_iter().map(read).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let files = read.await;
            let _ = this.update(cx, |this, cx| {
                let Some(compose) = this.written(mail) else {
                    return;
                };
                compose.attaching -= count;
                let waits = [STILL_ATTACHING, ATTACHING_BEFORE_NEXT];
                compose.problem.take_if(|it| waits.contains(&&**it));
                // The files go beside the words, so those have to be there first.
                if this.save_written(cx) {
                    this.put_in(files, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts files into the draft, each with its name, or says why it could not be read.
    fn put_in(&mut self, files: Vec<Result<(String, Vec<u8>), String>>, cx: &mut Context<Self>) {
        let store = self.drafts_store();
        let Some(compose) = &mut self.desk.compose else {
            return;
        };
        for file in files {
            let result = file.and_then(|(name, bytes)| {
                let mut store = store.hold();
                store
                    .attach(&mut compose.draft, &name, &bytes)
                    .map_err(|error| error.to_string())?;
                let _ = store.set_open_draft(compose.draft.id);
                Ok(())
            });
            if let Err(why) = result {
                compose.problem = Some(why.into());
            }
        }
        self.mailbox.send_mail();
        self.desk_changed(cx);
    }

    fn detach(&mut self, ix: usize, cx: &mut Context<Self>) {
        let store = self.drafts_store();
        let Some(compose) = &mut self.desk.compose else {
            return;
        };
        if ix >= compose.draft.files.len() {
            return;
        }
        let mut draft = compose.read(cx);
        draft.files.remove(ix);
        let result = {
            let mut store = store.hold();
            let result = store.save_draft(&mut draft);
            if result.is_ok() {
                let _ = store.set_open_draft(draft.id);
            }
            result
        };
        match result {
            Ok(()) => {
                compose.draft = draft;
                compose.changed = false;
                compose.problem = None;
            }
            Err(error) => compose.problem = Some(error.to_string().into()),
        }
        self.mailbox.send_mail();
        self.desk_changed(cx);
    }

    /// Mail that waits goes when Lens opens again, so the first try only says so.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        let asked = self.desk.quit_asked;
        self.desk.read();
        if self.desk.waiting().is_some() && asked.is_none_or(|at| at.elapsed() > QUIT_AGAIN) {
            self.desk.quit_asked = Some(Instant::now());
            return self.say("Quit again, and your mail goes next time".into(), cx);
        }
        cx.quit();
    }

    /// The drafts and unclear mail, for the list of commands: what to say, the key, and what it
    /// does.
    pub fn writing_commands(&self, all: bool) -> Vec<(&'static str, String, &'static str, Act)> {
        let mut found = vec![];
        let writes = self.mailbox.can_change();
        // A draft is no message to answer.
        let answers = self.current().is_some() && self.elsewhere() != Some(&Place::Drafts);
        if all || writes && answers {
            let this = "This message";
            found.push((this, "Reply".into(), "R", Act::Reply));
            found.push((this, "Reply to all".into(), "A", Act::ReplyAll));
            found.push((this, "Forward".into(), "F", Act::Forward));
        }
        if all || writes {
            found.push(("Write", "New mail".into(), "C", Act::New));
        }
        let unclear = self.desk.outbox.iter();
        for mail in unclear.filter(|it| it.state == Leaving::Unclear) {
            let about = format!("{} to {}", titled(&mail.subject), short_people(&mail.to));
            let (sent, not) = (
                Act::WasSent(mail.draft, true),
                Act::WasSent(mail.draft, false),
            );
            found.push(("Write", format!("It was sent: {about}"), "", sent));
            found.push(("Write", format!("It was not sent: {about}"), "", not));
        }
        for draft in self.desk.drafts.iter().filter(|it| !it.leaving) {
            let about = format!(
                "Draft: {} to {}",
                titled(&draft.subject),
                short_people(&draft.to)
            );
            found.push(("Write", about, "", Act::Open(draft.id)));
        }
        found
    }

    // How it looks

    /// All of the window: the fields, the text, and what goes with it.
    pub fn render_writing(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let compose = self.desk.compose.as_ref()?;
        let colors = look.colors;
        let written = compose.body.entity_id();
        let problem = compose.problem.clone().map(|problem| {
            div()
                .flex_none()
                .px(px(SIDE))
                .py(px(10.))
                .border_b_1()
                .border_color(colors.line)
                .text_color(colors.negative)
                .child(bold(problem))
        });
        let sheet = div()
            .id("sheet")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                this.attach(written, paths.paths().to_vec(), cx);
            }))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(colors.hover))
            .child(self.render_fields(compose, look, cx))
            .children(problem)
            .child(self.render_editor(compose, look, cx))
            .children(self.render_written_files(compose, look, cx))
            .children(self.render_suggestions(compose, look, cx));
        Some(sheet.into_any_element())
    }

    /// Who it goes to, what it is about and who it is from, each on a line, under the toolbar.
    fn render_fields(&self, compose: &Compose, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let row = |name: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(FIELD_H))
                .ml(px(SIDE))
                .pr(px(16.))
                .border_b_1()
                .border_color(colors.line)
                .child(div().flex_none().text_color(colors.muted).child(name))
        };
        let fields = compose.fields().into_iter().filter_map(|field| {
            let name = match field {
                Field::To => "To:",
                Field::Cc => "Cc:",
                Field::Bcc => "Bcc:",
                Field::Subject => "Subject:",
                Field::Body => return None,
            };
            let input = Input::new(compose.line(field)?)
                .appearance(false)
                .h(px(28.))
                .p_0()
                .set(text::ROW)
                .aria_label(name.trim_end_matches(':'));
            let hidden = (field == Field::Cc && !compose.copies).then(|| {
                let hint = ("⇧⌘B", "Bcc", Command::Write(Act::Copies));
                self.render_hint("copies", hint, look, cx)
            });
            let line = row(name).child(div().flex_1().min_w_0().child(input));
            Some(line.children(hidden))
        });
        let fields: Vec<_> = fields.collect();
        let senders = &self.desk.senders;
        let from = sender_of(senders, compose.draft.from.as_deref()).map(|ix| &senders[ix]);
        let from = match (from, &self.desk.account) {
            (Some(sender), _) if !sender.name.is_empty() => {
                format!("{} – {}", sender.name, sender.address)
            }
            (Some(sender), _) => sender.address.clone(),
            (None, Some(account)) => account.clone(),
            (None, None) => fixtures::ME.into(),
        };
        let switch = (senders.len() > 1).then(|| {
            let hint = ("⇧⌘F", "Switch", Command::Write(Act::SwitchSender));
            self.render_hint("switch-sender", hint, look, cx)
        });
        let from = row("From:")
            .child(div().flex_1().min_w_0().truncate().child(from))
            .children(switch);
        div()
            .flex_none()
            .pt(px(size::TITLE_BAR_H))
            .bg(colors.text.opacity(0.03))
            .children(fields)
            // The last line goes from edge to edge, where the text begins.
            .child(from.border_b_0())
            .border_b_1()
            .border_color(colors.line)
    }

    fn render_editor(&self, compose: &Compose, look: Look, cx: &mut Context<Self>) -> Div {
        let mail = cx.entity().downgrade();
        let written = compose.body.entity_id();
        let editor = Textarea::new(&compose.body)
            .appearance(false)
            .h(relative(1.))
            .p_0()
            .set(text::BODY)
            .aria_label("Message")
            .on_paste(move |clipboard, _, cx| {
                let paths = clipboard.entries().iter().filter_map(|entry| match entry {
                    ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
                    _ => None,
                });
                let paths: Vec<_> = paths.flatten().collect();
                let some = !paths.is_empty();
                if some {
                    let _ = mail.update(cx, |mail, cx| mail.attach(written, paths, cx));
                }
                some
            });
        let offer = compose.offer.as_ref().and_then(|offer| {
            let below = compose.body.read(cx).value();
            self.render_offer(offer, &below, look, cx)
        });
        div()
            .flex_1()
            .min_h_0()
            .pt(px(14.))
            // The text area has a margin of its own.
            .px(px(SIDE - 10.))
            .child(div().relative().h_full().child(editor).children(offer))
    }

    fn render_written_files(
        &self,
        compose: &Compose,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let Look { colors, layout } = look;
        let files = &compose.draft.files;
        let attaching = match compose.attaching {
            0 if files.is_empty() => return None,
            0 => None,
            1 => Some("Attaching a file…".to_owned()),
            count => Some(format!("Attaching {count} files…")),
        };
        let total: u64 = files.iter().map(|file| file.bytes).sum();
        let chips = files.iter().enumerate().map(|(ix, file)| {
            div()
                .id(("written-file", ix))
                .tooltip(tip(format!("Remove {}", file.name), "", look))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .px(px(10.))
                .max_w(px(280.))
                .rounded(px(size::RADIUS_BUTTON))
                .bg(colors.fill())
                .set(text::META)
                .cursor_pointer()
                .hover(move |style| style.bg(colors.fill_hover()))
                .child(glyph(Glyph::Clip, size::ICON_SMALL, colors.muted))
                .child(div().min_w_0().truncate().child(file.name.clone()))
                .child(
                    div()
                        .flex_none()
                        .text_color(colors.muted)
                        .child(describe_size(file.bytes)),
                )
                .child(bold("Remove").flex_none().text_color(colors.accent))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.write(Act::Detach(ix), window, cx)),
                )
        });
        let chips: Vec<_> = chips.collect();
        let says = attaching.unwrap_or_else(|| format!("{} of 25 MB", describe_size(total)));
        let remove = (layout != Layout::Narrow && !files.is_empty()).then(|| {
            let remove = Command::Write(Act::DetachLast);
            self.render_hint("remove-last", ("⇧⌘U", "Remove the last", remove), look, cx)
        });
        Some(
            div()
                .id("written-files")
                .flex_none()
                .max_h(px(112.))
                .overflow_y_scroll()
                .mx(px(SIDE))
                .py(px(10.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .border_t_1()
                .border_color(colors.line)
                .children(chips)
                .child(div().set(text::META).text_color(colors.muted).child(says))
                .children(remove),
        )
    }

    /// Who may be meant, under the field that is typed in.
    fn render_suggestions(
        &self,
        compose: &Compose,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let colors = look.colors;
        let found = compose.suggestions.as_ref()?;
        let line = compose.fields().iter().position(|it| *it == found.field)?;
        let rows = found.people.iter().enumerate().map(|(ix, person)| {
            let named = person.name != person.address;
            let here = ix == found.highlighted;
            let (color, soft) = match here {
                true => (colors.on_accent, colors.on_accent.opacity(0.8)),
                false => (colors.text, colors.muted),
            };
            div()
                .id(("suggestion", ix))
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_color(color)
                .map(|this| match here {
                    true => this.bg(colors.accent),
                    false => this.hover(move |style| style.bg(colors.fill_hover())),
                })
                .when(named, |this| {
                    this.child(
                        div()
                            .max_w(relative(0.6))
                            .truncate()
                            .child(person.name.clone()),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(soft)
                        .child(person.address.clone()),
                )
                // Before the field loses the keyboard, and the list with it.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        this.accept_suggestion(Some(ix), window, cx);
                    }),
                )
        });
        Some(
            div()
                .absolute()
                .top(px(size::TITLE_BAR_H + FIELD_H * (line + 1) as f32 - 2.))
                .left(px(SIDE + 24.))
                .right(px(16.))
                .max_w(px(420.))
                .p(px(5.))
                .occlude()
                .rounded(px(10.))
                .bg(colors.ground)
                .border_1()
                .border_color(colors.line)
                .shadow_lg()
                .children(rows),
        )
    }

    /// Said at the bottom, as long as there is mail that the user should know about.
    pub fn render_outgoing(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        let about = |to: &str, subject: &str| {
            let words = match narrow {
                true => short_people(to),
                false => format!("{}: {}", short_people(to), titled(subject)),
            };
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(colors.text_soft)
                .child(words)
        };
        if let Some(mail) = self.desk.waiting() {
            let Leaving::Waiting(due) = mail.state else {
                return None;
            };
            let left = (due - now() + 999) / 1000;
            let says = if left > 0 {
                format!("Sending in {left}")
            } else if self.mailbox.signed_out() {
                "Waits until you sign in".into()
            } else if self.mailbox.is_offline() {
                "Waits for Gmail".into()
            } else {
                "Sending".into()
            };
            // The key takes back what was done last, which may be something else by now.
            let key = if self.last.is_none() { "Z" } else { "" };
            let undo = (key, "Undo", Command::Write(Act::TakeBack));
            return Some(with_button(
                news_line()
                    .child(bold(says).flex_none().text_color(colors.positive))
                    .child(about(&mail.to, &mail.subject)),
                self.render_hint("undo-send", undo, look, cx),
            ));
        }
        let find = |state: Leaving| self.desk.outbox.iter().find(move |it| it.state == state);
        if let Some(mail) = find(Leaving::Sending) {
            let says = bold("Finding out whether it was sent").flex_none();
            return Some(
                news_line()
                    .child(says)
                    .child(about(&mail.to, &mail.subject)),
            );
        }
        if let Some(mail) = find(Leaving::Unclear) {
            let words = if narrow {
                "Sent or not?".to_owned()
            } else {
                "It may have been sent or not. Look in Gmail.".to_owned()
            };
            let sent = Command::Write(Act::WasSent(mail.draft, true));
            let not = Command::Write(Act::WasSent(mail.draft, false));
            return Some(with_button(
                news_line()
                    .child(bold(words).flex_none().text_color(colors.negative))
                    .child(about(&mail.to, &mail.subject))
                    .child(self.render_hint("was-sent", ("It was sent", "", sent), look, cx)),
                self.render_hint("not-sent", ("It was not", "", not), look, cx),
            ));
        }
        let failed = self.desk.drafts.iter().find(|it| it.failure.is_some());
        let draft = failed.filter(|_| !self.is_writing())?;
        let why = draft.failure.clone().unwrap_or_default();
        let open = Command::Write(Act::Open(draft.id));
        Some(with_button(
            news_line()
                .child(bold("Not sent").flex_none().text_color(colors.negative))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("{}: {why}", short_people(&draft.to))),
                ),
            self.render_hint("open-failed", ("Open it", "", open), look, cx),
        ))
    }

    /// What is written already in this conversation, under its messages.
    pub fn render_draft_bar(&self, look: Look, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let Look { colors, layout } = look;
        let message = self.current()?;
        let draft = self.desk.draft_in(&message.key)?;
        let id = draft.id;
        let words = match draft.start.is_empty() {
            true => "Nothing written yet".to_owned(),
            false => draft.start.clone(),
        };
        let open = Command::Write(Act::Open(id));
        Some(
            div()
                .id("draft")
                .flex_none()
                .h(px(44.))
                .px(px(24.))
                .flex()
                .items_center()
                .gap(px(12.))
                .bg(colors.raised)
                .border_t_1()
                .border_color(colors.line)
                .hover(move |style| style.bg(colors.hover))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.write(Act::Open(id), window, cx)),
                )
                .child(draft_mark(&colors))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text_soft)
                        .child(words),
                )
                .child(self.render_hint(
                    "go-on",
                    (
                        "R",
                        if layout == Layout::Narrow {
                            ""
                        } else {
                            "Go on"
                        },
                        open,
                    ),
                    look,
                    cx,
                )),
        )
    }
}

pub fn draft_mark(colors: &Colors) -> Div {
    bold("Draft")
        .flex_none()
        .set(text::LABEL)
        .text_color(colors.accent)
}

fn titled(subject: &str) -> String {
    match subject.trim() {
        "" => "(no subject)".into(),
        subject => subject.into(),
    }
}

fn sender_of(senders: &[Sender], from: Option<&str>) -> Option<usize> {
    let is_it = |it: &Sender| match from {
        Some(from) => it.address.eq_ignore_ascii_case(from),
        None => it.usual,
    };
    senders.iter().position(is_it)
}

#[cfg(test)]
mod tests {
    use super::{Person, own_end, short_people, suggest};

    #[test]
    fn suggests_for_the_last_name_in_the_field() {
        let people: Vec<_> = [
            ("Bo Shah", "bo@x.example"),
            ("Cy", "cy.bo@y.example"),
            ("Abo", "a@z.example"),
            ("Bo Di", "di@z.example"),
        ]
        .map(|(name, address)| Person {
            name: name.into(),
            address: address.into(),
        })
        .into();
        let find = |value: &str| {
            let found = suggest(&people, value, "di@z.example");
            found.map(|(at, people)| {
                let names: Vec<_> = people.into_iter().map(|it| it.name).collect();
                (value.get(at).unwrap().to_owned(), names)
            })
        };
        let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        // The beginning of a word, and not the middle of one.
        assert_eq!(find("bo"), Some(("bo".into(), names(&["Bo Shah", "Cy"]))));
        assert_eq!(
            find("Bo Shah <bo@x.example>, BO"),
            Some(("BO".into(), names(&["Cy"])))
        );
        assert_eq!(find("bo sh"), Some(("bo sh".into(), names(&["Bo Shah"]))));
        for none in [
            "",
            "bo,",
            "bo, ",
            "zz",
            "bo@x.example",
            "Bo Shah <bo@x.example>",
        ] {
            assert_eq!(find(none), None, "{none}");
        }
    }

    #[test]
    fn goes_on_where_the_own_words_end() {
        assert_eq!(own_end("Hi\n\n-- \nMe\n\nOn 1 May, Bo wrote:\n> x"), 2);
        assert_eq!(own_end("Hi\n\nOn 1 May, Bo wrote:\n> x"), 2);
        assert_eq!(own_end("Hi"), 2);
    }

    #[test]
    fn who_it_goes_to() {
        assert_eq!(short_people(""), "nobody yet");
        assert_eq!(
            short_people("Bo <bo@x.example>, cy@x.example, di@x.example"),
            "Bo and 2 more"
        );
        assert_eq!(short_people("half an addr"), "half an addr");
    }
}
