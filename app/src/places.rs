//! Every place that is not the newest inbox mail: Sent, Starred, labels and the others, and what is
//! below the end of any list. G and a letter goes there.
//!
//! In another place the list holds the mail of that place, and the inbox waits in `Mail::aside`,
//! like during a search. Lists are read from the disk on another thread, and Gmail is asked for
//! more when someone gets near their end.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Act, Place, Status};

use crate::{
    Mail,
    command::{self, Command},
    lens::bold,
    mailbox::{Kept, ListAsk, Listed, Mailbox, Message},
    search::{Finder, Spot},
    theme::{Layout, Look, Typeset as _, px},
    tokens::{size, text, time},
};

/// How many conversations of a place to read from the disk at first, and then each time.
const STEP: usize = 200;
/// How close to the end of a list the next part is asked for.
const NEAR: usize = 15;
/// How often to go on by itself when nothing that Gmail sends belongs in the list.
const MOST_ALONE: usize = 4;
/// Holding J at the end must not ask again with every repeat, when Gmail can't be reached.
const ASK_AGAIN: Duration = Duration::from_secs(3);

/// Where G leads, besides the inbox.
#[derive(Clone, Copy, PartialEq)]
pub enum Goal {
    Inbox,
    Starred,
    Sent,
    Drafts,
    All,
    Spam,
    Trash,
    /// Opens the list of labels.
    Label,
}

/// Gmail's own letters, and for the last two the keys that move mail there.
pub const GOALS: &[(&str, &str, &str, Goal)] = &[
    ("I", "G I", "Inbox", Goal::Inbox),
    ("S", "G S", "Starred", Goal::Starred),
    ("T", "G T", "Sent", Goal::Sent),
    ("D", "G D", "Drafts", Goal::Drafts),
    ("A", "G A", "All Mail", Goal::All),
    ("L", "G L", "A label", Goal::Label),
    ("!", "G !", "Spam", Goal::Spam),
    ("#", "G #", "Trash", Goal::Trash),
];

pub fn name_of(place: &Place) -> SharedString {
    match place {
        Place::Tab(_) => "Inbox".into(),
        Place::Starred => "Starred".into(),
        Place::Sent => "Sent".into(),
        Place::Drafts => "Drafts".into(),
        Place::All => "All Mail".into(),
        Place::Spam => "Spam".into(),
        Place::Trash => "Trash".into(),
        Place::Label(name) => name.clone().into(),
    }
}

/// What is known about the mail below the end of a list.
#[derive(Clone, Default, PartialEq)]
enum Older {
    /// There may be more, and nobody got near the end.
    #[default]
    Unasked,
    Asked,
    /// Gmail's answer is on the disk, and about to be in the list. Whether there is more.
    Here(bool),
    /// There is nothing else.
    None,
    Failed(String),
}

/// The place that the list shows.
pub struct Elsewhere {
    pub place: Place,
    /// Where in the inbox it was left.
    from: Spot,
    /// How many conversations to read from the disk.
    most: usize,
    /// There are more on the disk.
    cut: bool,
    /// Mail may be missing in between.
    loose: bool,
}

#[derive(Default)]
pub struct Lists {
    older: HashMap<Place, Older>,
    /// Answers in a row that did not make the list longer.
    alone: usize,
    /// The list is being replaced, so whatever is on the line did not come there by a key.
    replacing: bool,
    /// G was pressed, and the next key says where to go.
    going: Option<Going>,
    reader: Option<Arc<Finder>>,
    reading: Option<Task<()>>,
    /// Something else happened while the lists were read. Whether to the inbox too.
    again: Option<bool>,
    /// More of the place is being read from the disk.
    widening: bool,
    asked: Option<Instant>,
    /// Goes up with every change to the lists here, to notice that what was read is from before.
    version: usize,
}

struct Going {
    /// The letters show after a moment, so that nothing flashes for those who know them.
    shown: bool,
    _show: Task<()>,
}

impl Mail {
    /// The list shows something else than the inbox.
    pub fn is_away(&self) -> bool {
        self.search.is_some() || self.elsewhere.is_some()
    }

    /// The place in the list. `None` for the inbox, and for what a search found.
    pub fn elsewhere(&self) -> Option<&Place> {
        let elsewhere = self.elsewhere.as_ref()?;
        self.search.is_none().then_some(&elsewhere.place)
    }

    /// Drafts are changed by writing them.
    pub fn can_act(&self) -> bool {
        self.mailbox.can_change() && self.elsewhere() != Some(&Place::Drafts)
    }

    /// The mail of the inbox, also while the list shows something else.
    pub fn inbox(&self) -> &[Message] {
        match self.is_away() {
            true => &self.aside,
            false => &self.messages,
        }
    }

    /// Where the list is now, to come back to.
    pub fn spot(&self) -> Spot {
        Spot {
            split: self.split,
            row: self.selected,
            key: self.current().map(|ix| self.messages[ix].key.clone()),
            reading: self.reading,
        }
    }

    /// The lists here are not what is on the disk was a moment ago.
    pub fn touched(&mut self) {
        self.lists.version += 1;
    }

    // Going there

    pub fn is_going(&self) -> bool {
        self.lists.going.is_some()
    }

    /// The letters are in the place of the list, or of the open message.
    pub fn shows_goals(&self) -> bool {
        self.lists.going.as_ref().is_some_and(|going| going.shown)
    }

    fn start_going(&mut self, at_once: bool, cx: &mut Context<Self>) {
        if !self.mailbox.has_mail() {
            return;
        }
        let show = cx.spawn(async move |mail, cx| {
            let wait = Duration::from_millis(time::GOALS);
            cx.background_executor().timer(wait).await;
            let _ = mail.update(cx, |mail, cx| {
                if let Some(going) = &mut mail.lists.going {
                    going.shown = true;
                }
                cx.notify();
            });
        });
        self.lists.going = Some(Going {
            shown: at_once,
            _show: show,
        });
        cx.notify();
    }

    pub fn stop_going(&mut self, cx: &mut Context<Self>) {
        if self.lists.going.take().is_some() {
            cx.notify();
        }
    }

    /// The key after G. One that leads nowhere only ends the wait.
    pub fn go_by_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let with = key.modifiers;
        if with.control || with.alt || with.platform || with.function {
            return;
        }
        cx.stop_propagation();
        // Holding G down is not a choice.
        if event.is_held {
            return;
        }
        let typed = key.key_char.as_ref().unwrap_or(&key.key).to_uppercase();
        let is_it = |goal: &&(&str, &str, &str, Goal)| goal.0 == typed || goal.0 == key.key;
        let goal = GOALS.iter().find(is_it);
        self.stop_going(cx);
        if let Some((.., goal)) = goal {
            self.run(Command::To(*goal), window, cx);
        }
    }

    /// Whether the command is about places, or means something else in this one, and was run.
    pub fn run_in_place(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let was_going = self.is_going();
        self.stop_going(cx);
        match command {
            Command::Back if was_going => {}
            Command::Go => self.start_going(was_going || self.overlay.is_some(), cx),
            Command::To(Goal::Label) => {
                if self.mailbox.has_mail() {
                    self.open_overlay(command::Kind::Places, window, cx);
                }
            }
            Command::To(goal) => {
                let place = match goal {
                    Goal::Starred => Place::Starred,
                    Goal::Sent => Place::Sent,
                    Goal::Drafts => Place::Drafts,
                    Goal::All => Place::All,
                    Goal::Spam => Place::Spam,
                    Goal::Trash => Place::Trash,
                    Goal::Inbox | Goal::Label => {
                        self.go_to_inbox(cx);
                        return true;
                    }
                };
                self.go_to(place, cx);
            }
            Command::Back if self.elsewhere().is_some() && !self.reading => self.go_to_inbox(cx),
            _ if command.changes_mail() && !self.can_act() => {
                self.refuse("Enter opens a draft, to change it or throw it away", cx)
            }
            _ => return false,
        }
        true
    }

    pub fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        if !self.mailbox.has_mail() {
            return;
        }
        // The spot where the search began, if that was the inbox.
        let from = self.end_search(cx).unwrap_or_else(|| self.spot());
        let from = match self.elsewhere.take() {
            Some(elsewhere) => elsewhere.from,
            None => {
                self.aside = std::mem::take(&mut self.messages);
                from
            }
        };
        self.leave_list(cx);
        self.lists.alone = 0;
        self.elsewhere = Some(Elsewhere {
            place: place.clone(),
            from,
            most: STEP,
            cut: false,
            loose: false,
        });
        self.read_place();
        self.refilter();
        self.select(0, cx);
        // Also if all of it is here, to see that nothing was missed.
        self.ask_for(place, true);
        cx.notify();
    }

    /// Back to the inbox, to the same message.
    fn go_to_inbox(&mut self, cx: &mut Context<Self>) {
        let mut from = self.end_search(cx);
        if let Some(elsewhere) = self.leave_place(cx) {
            from = Some(elsewhere);
        }
        match from {
            Some(from) => self.return_to(from, cx),
            None => self.close_message(cx),
        }
    }

    /// Puts the inbox back in the list. Which part of it to show is up to the caller.
    pub fn leave_place(&mut self, cx: &mut Context<Self>) -> Option<Spot> {
        let elsewhere = self.elsewhere.take()?;
        self.messages = std::mem::take(&mut self.aside);
        self.leave_list(cx);
        self.read_again(cx);
        Some(elsewhere.from)
    }

    pub fn return_to(&mut self, from: Spot, cx: &mut Context<Self>) {
        self.split = from.split;
        self.refilter();
        let row = from.key.as_ref().and_then(|key| {
            let mut rows = self.visible.iter();
            rows.position(|&ix| self.messages[ix].key == *key)
        });
        // Not if it is gone, because then this would open another one.
        self.reading = from.reading && row.is_some();
        self.select(row.unwrap_or(from.row), cx);
    }

    /// Another list takes the place of this one.
    fn leave_list(&mut self, cx: &mut Context<Self>) {
        self.touched();
        self.lists.widening = false;
        self.selection.clear();
        self.visible.clear();
        self.reading = false;
        self.scrolled = false;
        self.opening = None;
        self.motion = None;
        self.hovered = None;
        self.first_sync = false;
        // It refers to the other list.
        self.last = None;
        self.slip = None;
        self.failure = None;
        cx.notify();
    }

    // What is in the list

    fn list_ask(&self) -> Option<ListAsk> {
        let elsewhere = self.elsewhere.as_ref()?;
        let failed = matches!(
            self.lists.older.get(&elsewhere.place),
            Some(Older::Failed(_))
        );
        Some(ListAsk {
            place: elsewhere.place.clone(),
            most: elsewhere.most.max(self.selected + 2 * NEAR),
            // Rather with holes than not at all, if Gmail can't be asked.
            loose: failed,
            keep: self.current().map(|ix| self.messages[ix].key.clone()),
        })
    }

    /// Reads the place now, for when it takes the list.
    pub fn read_place(&mut self) {
        let Some(ask) = self.list_ask() else { return };
        let listed = self.mailbox.read_list(&ask, &self.aside);
        self.set_list(listed);
    }

    fn set_list(&mut self, listed: Listed) {
        let Some(elsewhere) = &mut self.elsewhere else {
            return;
        };
        self.messages = listed.messages;
        elsewhere.cut = listed.cut;
        elsewhere.loose = listed.loose;
        let older = self.lists.older.entry(elsewhere.place.clone());
        let older = older.or_default();
        if listed.whole && *older == Older::Unasked {
            *older = Older::None;
        } else if listed.unknown && *older == Older::None {
            // The copy here started over.
            *older = Older::Unasked;
        }
    }

    /// Reads the inbox and the place from the disk again, without holding up the window.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.read(true, cx)
    }

    /// A large inbox takes a while, and does not change when only the place needs more.
    fn read(&mut self, inbox: bool, cx: &mut Context<Self>) {
        let Mailbox::Live(_) = self.mailbox else {
            return;
        };
        if self.lists.reading.is_some() {
            self.lists.again = Some(inbox || self.lists.again == Some(true));
            return;
        }
        let reader = match &self.lists.reader {
            Some(reader) => reader.clone(),
            None => {
                let reader = Arc::new(self.mailbox.finder(&[]));
                self.lists.reader = Some(reader.clone());
                reader
            }
        };
        let ask = self.list_ask().filter(|_| self.search.is_none());
        let version = self.lists.version;
        let read = cx.background_spawn(async move {
            reader.with(|store| crate::mailbox::read_lists(store, inbox, ask.as_ref()))
        });
        self.lists.reading = Some(cx.spawn(async move |mail, cx| {
            let fresh = read.await;
            let _ = mail.update(cx, |mail, cx| {
                mail.lists.reading = None;
                let again = mail.lists.again.take();
                if mail.lists.version != version {
                    return mail.read(inbox || again == Some(true), cx);
                }
                // What came in meanwhile is only newer. Waiting for a quiet moment could take
                // for as long as someone holds a key.
                if again.is_none() {
                    mail.lists.widening = false;
                }
                match fresh {
                    Ok(fresh) => mail.take_lists(fresh, cx),
                    Err(error) => mail.set_status(Status::Failed(error.to_string()), cx),
                }
                if let Some(inbox) = again {
                    mail.read(inbox, cx);
                }
            });
        }));
    }

    /// The lists as they are on the disk now. Stays on the same message.
    fn take_lists(&mut self, fresh: crate::mailbox::Lists, cx: &mut Context<Self>) {
        self.mailbox.set_day(fresh.day);
        cx.notify();
        if self.search.is_some() {
            if let Some(inbox) = fresh.inbox {
                self.aside = inbox;
            }
            return;
        }
        let key = self.current().map(|ix| self.messages[ix].key.clone());
        let before = self.visible.len();
        match fresh.list {
            Some(listed) => {
                if let Some(inbox) = fresh.inbox {
                    self.aside = inbox;
                }
                self.set_list(listed);
            }
            None => match fresh.inbox {
                Some(inbox) => self.messages = inbox,
                None => return,
            },
        }
        self.refilter();
        if let Some(older) = self
            .list_place()
            .and_then(|place| self.lists.older.get_mut(&place))
            && let Older::Here(more) = *older
        {
            *older = if more { Older::Unasked } else { Older::None };
            self.lists.alone = match self.visible.len() > before {
                true => 0,
                false => self.lists.alone + 1,
            };
        }
        self.lists.replacing = true;
        self.stay_on(key, cx);
        self.lists.replacing = false;
    }

    // What is below the end

    /// The list to get more of. `None` if there is nobody to ask, or the list is not one of these.
    fn list_place(&self) -> Option<Place> {
        if self.search.is_some() || !matches!(self.mailbox, Mailbox::Live(_)) {
            return None;
        }
        let elsewhere = self.elsewhere.as_ref().map(|it| it.place.clone());
        Some(elsewhere.unwrap_or(Place::Tab(self.split)))
    }

    fn older(&self) -> Option<&Older> {
        const UNASKED: &Older = &Older::Unasked;
        let place = self.list_place()?;
        Some(self.lists.older.get(&place).unwrap_or(UNASKED))
    }

    fn ask_for(&mut self, place: Place, top: bool) {
        let older = match self.mailbox.list(&place, top) {
            true => Older::Asked,
            false => Older::Failed("Signed out".into()),
        };
        // Whatever else was asked for gives way to this.
        for other in self.lists.older.values_mut() {
            if *other == Older::Asked {
                *other = Older::Unasked;
            }
        }
        if matches!(self.mailbox, Mailbox::Live(_)) {
            self.lists.asked = Some(Instant::now());
            self.lists.older.insert(place, older);
        }
    }

    /// Someone is at this row, or sees it. `moved` if that was on purpose just now.
    pub fn near_row(&mut self, row: usize, moved: bool, cx: &mut Context<Self>) {
        let moved = moved && !self.lists.replacing;
        if row + NEAR < self.visible.len() {
            return;
        }
        let Some(place) = self.list_place() else {
            return;
        };
        if let Some(elsewhere) = self.elsewhere.as_mut().filter(|it| it.cut) {
            if !self.lists.widening {
                self.lists.widening = true;
                elsewhere.most += STEP;
                self.read(false, cx);
            }
            return;
        }
        // The newest mail of the inbox comes first.
        let starting = matches!(
            self.mailbox.status(),
            Some(Status::Starting | Status::Syncing { .. })
        );
        if starting && matches!(place, Place::Tab(_)) {
            return;
        }
        if moved {
            self.lists.alone = 0;
        }
        match self.older() {
            Some(Older::Unasked) if self.lists.alone < MOST_ALONE => self.ask_for(place, false),
            Some(Older::Failed(_)) if moved => {
                let asked = self.lists.asked;
                if asked.is_none_or(|asked| asked.elapsed() > ASK_AGAIN) {
                    self.ask_for(place, false)
                }
            }
            _ => {}
        }
    }

    /// Gmail's answer.
    pub fn receive_listed(
        &mut self,
        place: Place,
        result: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        let is_shown = self.list_place().as_ref() == Some(&place);
        let older = match result {
            Ok(more) if is_shown => Older::Here(more),
            Ok(true) => Older::Unasked,
            Ok(false) => Older::None,
            Err(reason) => Older::Failed(reason),
        };
        self.lists.older.insert(place, older);
        self.read_again(cx);
        cx.notify();
    }

    /// Gmail can be reached again, or not any more.
    pub fn try_list_again(&mut self) {
        if let (Some(place), Some(Older::Failed(_))) = (self.list_place(), self.older()) {
            let top = self.elsewhere.is_some();
            self.ask_for(place, top);
        }
    }

    pub fn forget_lists(&mut self) {
        self.lists.older.clear();
    }

    /// What there is to know about the end of the list, in words. `None` if there is nothing.
    pub fn end_says(&self) -> Option<String> {
        let name = self.place();
        let cut = self.elsewhere.as_ref().is_some_and(|it| it.cut);
        Some(match self.older()? {
            _ if cut => "Getting more".into(),
            Older::None => format!("That is all of {name}"),
            Older::Failed(reason) if self.is_loose() => {
                format!("{reason}. Some mail is missing here.")
            }
            Older::Failed(reason) => format!("{reason}. Gmail may have more."),
            Older::Unasked if self.lists.alone >= MOST_ALONE => "J looks further back".into(),
            _ => "Getting more from Gmail".into(),
        })
    }

    /// There may be more than the list shows.
    pub fn is_partial(&self) -> bool {
        let cut = self.elsewhere.as_ref().is_some_and(|it| it.cut);
        cut || self.older().is_some_and(|older| *older != Older::None)
    }

    /// Mail may be missing in between. Only of note while nothing is done about it.
    fn is_loose(&self) -> bool {
        self.elsewhere.as_ref().is_some_and(|it| it.loose)
    }

    /// How many rows there are, and whether that is all.
    pub fn count_says(&self) -> SharedString {
        let count = self.visible.len();
        let some = match (
            self.is_partial(),
            self.elsewhere().is_some() && self.is_loose(),
        ) {
            (true, true) => ", with gaps",
            (true, false) => " so far",
            _ => "",
        };
        format!("{} of {count}{some}", self.selected + 1).into()
    }

    /// Where the rows end.
    pub fn render_end(&self, look: Look) -> AnyElement {
        let Look { colors, layout } = look;
        div()
            .h(layout.row_height())
            .w_full()
            .pl(px(if layout == Layout::Wide { 20. } else { 24. }))
            .pr(layout.margin())
            .flex()
            .items_center()
            .set(text::META)
            .text_color(colors.muted)
            .child(div().truncate().child(self.end_says().unwrap_or_default()))
            .into_any_element()
    }

    // What can be done there

    /// The first of the actions, which gets mail out of the way.
    pub fn done_name(&self) -> &'static str {
        match self.elsewhere() {
            Some(Place::Spam | Place::Trash) => "Put back",
            _ => "Done",
        }
    }

    /// What a command does in this place, if that is not the same as in the inbox. Or why it does
    /// nothing.
    pub fn act_here(
        &self,
        message: &Message,
        command: Command,
    ) -> Result<Option<(Act, &'static str)>, &'static str> {
        Ok(match (self.elsewhere(), command) {
            (Some(Place::Drafts), _) => {
                return Err("Enter opens a draft, to change it or throw it away");
            }
            (Some(Place::Spam | Place::Trash), Command::Done)
            | (Some(Place::Spam), Command::Spam) => Some((Act::PutBack, "Put back")),
            (Some(Place::Trash), Command::Trash) => {
                return Err("This is in the trash already");
            }
            (Some(_), Command::Done) if message.kept != Kept::Inbox => {
                return Err("This is not in the inbox");
            }
            _ => None,
        })
    }

    /// Says why a key did nothing. The last change can still be undone.
    pub fn refuse(&mut self, why: &'static str, cx: &mut Context<Self>) {
        self.failure = Some(why.into());
        self.show_slip(cx);
    }

    // What it looks like

    /// Beside the name of the place.
    pub fn place_note(&self) -> SharedString {
        let unread = self.visible.iter();
        match unread.filter(|&&ix| self.messages[ix].unread).count() {
            0 => "".into(),
            unread => format!("{unread} unread").into(),
        }
    }

    /// The name of the place in the title bar, where the line has no room for it.
    pub fn render_place_title(&self, look: Look) -> Option<Div> {
        let Look { colors, layout } = look;
        self.elsewhere()?;
        let count = (!self.visible.is_empty()).then(|| self.count_says());
        Some(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .gap(px(12.))
                .pl(px(if layout == Layout::Narrow { 14. } else { 20. }))
                .child(
                    bold(self.place())
                        .flex_none()
                        .max_w(relative(0.6))
                        .truncate(),
                )
                .children(count.map(|count| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.muted)
                        .child(count)
                })),
        )
    }

    /// What the line says when a place has no mail.
    pub fn empty_place(&self) -> Option<(String, String)> {
        let name = name_of(self.elsewhere()?);
        let reason = match self.older() {
            Some(Older::Failed(reason)) => reason,
            None | Some(Older::None) => {
                return Some((
                    format!("Nothing in {name}"),
                    "Esc goes back to the inbox.".into(),
                ));
            }
            _ => {
                return Some((
                    format!("Getting {name}"),
                    "Nothing of it is on this Mac yet.".into(),
                ));
            }
        };
        Some((
            format!("Nothing of {name} is on this Mac"),
            format!("{reason}. Gmail may have some."),
        ))
    }

    /// The letters after G, below the line.
    pub fn render_goals(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_goals() {
            return None;
        }
        let Look { colors, layout } = look;
        let (width, start) = match layout {
            Layout::Wide => (size::SENDER_W, 20.),
            Layout::Medium => (184., 24.),
            Layout::Narrow => (72., 24.),
        };
        let here = self.elsewhere().map(name_of).unwrap_or("Inbox".into());
        let rows = GOALS.iter().map(|&(key, _, name, goal)| {
            div()
                .id(name)
                .h(px(size::ROW_H))
                .pr(layout.margin())
                .flex()
                .items_center()
                .hover(move |style| style.bg(colors.hover))
                .child(
                    bold(key)
                        .flex_none()
                        .w(px(width))
                        .pl(px(start))
                        .text_color(colors.gold),
                )
                .child(name)
                .when(*name == *here && !self.search.is_some(), |this| {
                    this.child(
                        div()
                            .pl(px(12.))
                            .set(text::SMALL)
                            .text_color(colors.muted)
                            .child("here now"),
                    )
                })
                .on_click(
                    cx.listener(move |this, _, window, cx| this.run(Command::To(goal), window, cx)),
                )
        });
        Some(
            div()
                .id("goals")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .children(rows)
                .into_any_element(),
        )
    }
}
