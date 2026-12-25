//! Search: a field above the list, and what it finds as a list like any other.
//!
//! While searching, the list holds the results, and the inbox waits here. Nothing of a search is
//! left in the list afterwards.

use std::{
    collections::HashSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Act, Helper, Hold as _, Leash, Matches, Query, Store, Summary};

use crate::{
    Mail,
    command::Command,
    lens::{Hint, bold},
    mailbox::{Mailbox, Message},
    replies, settings,
    theme::{Colors, Layout, Look, Typeset as _, px},
    tokens::{size, text},
};

/// As many conversations as anyone looks through before typing another word.
const MOST: usize = 200;
/// How long nobody types before Gmail is asked.
const PAUSE: Duration = Duration::from_millis(450);

const MUTED: &str = "is:muted";

/// Numbers every search, so that a late answer is not taken for one to the current words.
static TURNS: AtomicU64 = AtomicU64::new(1);

/// A connection of its own to the mail on this Mac, so that a search never holds up the window.
pub struct Finder {
    store: Mutex<Option<Store>>,
    open: Box<dyn Fn() -> mail_core::Result<Store> + Send + Sync>,
}

type Conversations = Vec<Vec<Summary>>;

impl Finder {
    pub fn new(open: impl Fn() -> mail_core::Result<Store> + Send + Sync + 'static) -> Self {
        Self {
            store: Mutex::new(None),
            open: Box::new(open),
        }
    }

    pub fn with<T>(
        &self,
        ask: impl FnOnce(&Store) -> mail_core::Result<T>,
    ) -> mail_core::Result<T> {
        let mut store = self.store.hold();
        if store.is_none() {
            *store = Some((self.open)()?);
        }
        ask(store.as_ref().expect("it is open now"))
    }
}

/// How far the question to Gmail got.
#[derive(PartialEq)]
enum Gmail {
    /// There is no Gmail, or nothing to ask it yet.
    Unasked,
    Asked,
    Answered {
        new: usize,
        more: bool,
    },
    SignedOut,
    Failed(String),
}

/// What is known about the mail on this Mac.
#[derive(Default)]
struct Here {
    /// For which search.
    turn: u64,
    count: usize,
    more: bool,
    /// Messages that the index does not have yet.
    left: usize,
    error: Option<String>,
}

pub struct Search {
    input: Entity<InputState>,
    /// The keyboard is in the field. Otherwise it is in the results.
    typing: bool,
    text: SharedString,
    query: Query,
    turn: u64,
    here: Here,
    gmail: Gmail,
    /// Someone pressed Enter before the results were here.
    open_first: bool,
    finder: Arc<Finder>,
    from: Spot,
    looking: Option<Task<()>>,
    asking: Option<Task<()>>,
    adding: Option<Task<()>>,
    updating: Option<Task<()>>,
    /// Counts how often the mail changed, to notice results that were read before that.
    changes: u64,
    /// What a helper is making of the words, or made of them.
    asked: Option<Asked>,
    _typing: Subscription,
}

struct Asked {
    /// What the user typed, to have it back.
    words: SharedString,
    state: Asking,
    /// Ends the program when nobody waits for the answer any more.
    _leash: Leash,
    _task: Task<()>,
}

enum Asking {
    Thinking(Helper),
    Failed(SharedString),
    /// This search.
    Made(Helper, SharedString),
}

/// Where in a list something else took its place.
pub struct Spot {
    pub split: usize,
    pub row: usize,
    pub key: Option<SharedString>,
    pub reading: bool,
}

impl Mail {
    /// Words for a search are being typed.
    pub fn types_search(&self) -> bool {
        self.search.as_ref().is_some_and(|search| search.typing)
    }

    /// The results are those of the words as they are now.
    pub fn has_looked(&self) -> bool {
        let search = self.search.as_ref();
        search.is_none_or(|it| it.query.is_empty() || it.here.turn == it.turn)
    }

    /// In place of what was found, because nothing is typed yet.
    pub fn shows_examples(&self) -> bool {
        let search = self.search.as_ref();
        search.is_some_and(|it| it.typing && it.text.is_empty())
    }

    /// Back to typing, if that is what something else interrupted.
    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(search) = self.search.as_ref().filter(|search| search.typing) else {
            return false;
        };
        search.input.update(cx, |input, cx| input.focus(window, cx));
        true
    }

    /// Whether the command means something else in a search, and was run.
    pub fn run_in_search(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            Command::Search => self.open_search(window, cx),
            Command::Muted => self.search_muted(window, cx),
            Command::AskSearch if self.types_search() => self.ask_what_is_meant(window, cx),
            Command::Open if self.types_search() => self.open_first_result(cx),
            // The toolbar has a real field, and this is what it means.
            Command::Down | Command::Next if self.types_search() => self.enter_results(cx),
            Command::Back if self.search.is_some() && !self.reading && !self.is_going() => {
                self.leave_search(cx);
            }
            _ => return false,
        }
        true
    }

    /// What is muted is not in the inbox, so this is how to find it and take that back.
    fn search_muted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(window, cx);
        self.set_search(MUTED.into(), window, cx);
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(window, cx);
        if !self.mailbox.has_mail() {
            return;
        }
        let from = self.spot();
        self.list.clear_selection();
        self.reading = false;
        self.motion = None;
        self.hovered = None;
        self.first_sync = false;
        // The words of the last time are still there.
        if let Some(search) = &mut self.search {
            search.typing = true;
            search.input.update(cx, |input, cx| input.focus(window, cx));
            // With its page, which shows beside the list.
            self.select(0, cx);
            self.scroller.scroll_to_item_strict(0, ScrollStrategy::Top);
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search mail"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let typing = cx.subscribe(&input, |this: &mut Self, input, event: &InputEvent, cx| {
            match event {
                InputEvent::Change => {
                    let text = input.read(cx).value();
                    this.search_for(text, cx);
                }
                // By a click.
                InputEvent::Focus => {
                    if let Some(search) = &mut this.search {
                        search.typing = true;
                    }
                    this.list.clear_selection();
                    cx.notify();
                }
                _ => {}
            }
        });
        // They refer to the inbox.
        self.last = None;
        self.slip = None;
        self.list.set_aside();
        let finder = Arc::new(self.mailbox.finder(self.list.inbox()));
        let warm = finder.clone();
        // So that the first letter does not wait for it.
        cx.background_spawn(async move {
            let _ = warm.with(|_| Ok(()));
        })
        .detach();
        self.search = Some(Search {
            input,
            typing: true,
            text: SharedString::default(),
            query: Query::default(),
            turn: 0,
            here: Here::default(),
            gmail: Gmail::Unasked,
            open_first: false,
            finder,
            from,
            looking: None,
            asking: None,
            adding: None,
            updating: None,
            changes: 0,
            asked: None,
            _typing: typing,
        });
        cx.notify();
    }

    /// Back to the inbox, or the place that was in the list, and to the same message.
    pub fn leave_search(&mut self, cx: &mut Context<Self>) {
        if let Some(from) = self.end_search(cx) {
            self.return_to(from, cx);
        }
    }

    /// Puts back what was in the list. Which part of it to show is up to the caller.
    pub fn end_search(&mut self, cx: &mut Context<Self>) -> Option<Spot> {
        let search = self.search.take()?;
        if self.elsewhere.is_some() {
            self.read_place();
        } else {
            self.list.bring_back();
            self.read_again(cx);
        }
        self.reading = false;
        self.motion = None;
        self.last = None;
        self.slip = None;
        self.take_focus(cx);
        Some(search.from)
    }

    /// From the input back to the window, whose keys are commands.
    fn take_focus(&self, cx: &mut Context<Self>) {
        let (home, focus) = (self.home, self.focus.clone());
        cx.defer(move |cx| {
            let _ = home.update(cx, |_, window, cx| focus.focus(window, cx));
        });
    }

    fn search_for(&mut self, text: SharedString, cx: &mut Context<Self>) {
        let is_demo = matches!(self.mailbox, Mailbox::Demo);
        let Some(search) = &mut self.search else {
            return;
        };
        let text: SharedString = text.trim().to_owned().into();
        if search.text == text {
            return;
        }
        self.list.clear_selection();
        // They are other words now, unless these are the ones that were made.
        let made = |it: &mut Asked| !matches!(&it.state, Asking::Made(_, query) if *query == text);
        search.asked.take_if(made);
        search.query = Query::new(&text);
        search.text = text;
        // It refers to the old results.
        self.last = None;
        self.slip = None;
        search.turn = TURNS.fetch_add(1, Ordering::Relaxed);
        search.open_first = false;
        search.gmail = Gmail::Unasked;
        search.asking = None;
        search.adding = None;
        search.updating = None;
        let turn = search.turn;
        if search.query.is_empty() {
            search.looking = None;
            search.here = Here {
                turn,
                ..Here::default()
            };
            self.list.start(vec![]);
            cx.notify();
            return;
        }
        if let Some(question) = search.query.for_gmail().filter(|_| !is_demo) {
            search.gmail = Gmail::Asked;
            let question = question.to_owned();
            search.asking = Some(cx.spawn(async move |mail, cx| {
                cx.background_executor().timer(PAUSE).await;
                let _ = mail.update(cx, |mail, cx| {
                    if !mail.mailbox.ask_gmail(turn, &question)
                        && let Some(search) = &mut mail.search
                    {
                        search.gmail = Gmail::SignedOut;
                        cx.notify();
                    }
                });
            }));
        }
        self.look_here(cx);
        cx.notify();
    }

    fn look_here(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let (finder, query, turn) = (search.finder.clone(), search.query.clone(), search.turn);
        let changes = search.changes;
        let look = cx.background_spawn(async move {
            finder.with(|store| {
                // First, so that whatever is added meanwhile is looked for again.
                let left = store.to_index()?;
                let matches = store.search(&query, MOST)?;
                Ok((store.threads(&matches.threads)?, matches.more, left))
            })
        });
        // Replacing the last one also cancels it, if it did not begin yet.
        search.looking = Some(cx.spawn(async move |mail, cx| {
            let found = look.await;
            let _ = mail.update(cx, |mail, cx| {
                let Some(search) = mail.search.as_mut().filter(|it| it.turn == turn) else {
                    return;
                };
                let first = search.here.turn != turn;
                let (found, more, left, error) = match found {
                    Ok((found, more, left)) => (found, more, left, None),
                    Err(error) => (vec![], false, 0, Some(error.to_string())),
                };
                // An answer from Gmail is below these, and the list must not move under it.
                let answered = matches!(search.gmail, Gmail::Answered { .. });
                let keep = !first && (!search.typing || answered);
                search.here = Here {
                    turn,
                    count: if keep { search.here.count } else { found.len() },
                    more,
                    left,
                    error,
                };
                let found = mail.as_messages(found);
                if keep {
                    mail.list.add(found);
                } else {
                    mail.list.start(found);
                    if first {
                        mail.scroller.scroll_to_item_strict(0, ScrollStrategy::Top);
                    }
                    if mail.shows_message() {
                        // The first result is beside the list now.
                        mail.load_current(cx);
                        mail.want_bodies_soon(cx);
                    }
                }
                let search = mail.search.as_mut().expect("it was just there");
                if std::mem::take(&mut search.open_first) && !mail.list.is_empty() {
                    mail.show_results(0, cx);
                    mail.open_message(cx);
                }
                mail.catch_up(changes, cx);
                cx.notify();
            });
        }));
    }

    /// Reads the results again if the mail changed since these were asked for: what refreshed the
    /// list then did not know of them.
    fn catch_up(&mut self, changes: u64, cx: &mut Context<Self>) {
        if self.search.as_ref().is_some_and(|it| it.changes != changes) {
            self.read_results_again(cx);
        }
    }

    /// Demo mail is made up here, so its results are the messages of the list themselves.
    fn as_messages(&self, found: Conversations) -> Vec<Message> {
        if !matches!(self.mailbox, Mailbox::Demo) {
            return self.mailbox.as_messages(found);
        }
        let inbox = self.list.inbox();
        let keys = found.iter().map(|parts| parts[0].thread_id.as_str());
        let messages = keys.filter_map(|key| {
            let mut message = inbox.iter().find(|it| it.key == *key)?.clone();
            message.done = false;
            Some(message)
        });
        messages.collect()
    }

    /// Gmail has these, or did not answer.
    pub fn receive_found(
        &mut self,
        turn: u64,
        result: Result<Matches, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = self.search.as_mut().filter(|it| it.turn == turn) else {
            return;
        };
        let matches = match result {
            Ok(matches) => matches,
            Err(reason) => {
                search.gmail = Gmail::Failed(reason);
                cx.notify();
                return;
            }
        };
        // After the ones from this Mac, which may still be on their way.
        let looking = search.looking.take();
        let (finder, changes) = (search.finder.clone(), search.changes);
        search.adding = Some(cx.spawn(async move |mail, cx| {
            if let Some(looking) = looking {
                looking.await;
            }
            let look =
                cx.background_spawn(
                    async move { finder.with(|store| store.threads(&matches.threads)) },
                );
            let found = look.await.unwrap_or_default();
            let _ = mail.update(cx, |mail, cx| {
                let found = mail.as_messages(found);
                let new = mail.list.add(found);
                if let Some(search) = &mut mail.search {
                    let more = matches.more;
                    search.gmail = Gmail::Answered { new, more };
                }
                mail.catch_up(changes, cx);
                cx.notify();
            });
        }));
    }

    /// The index grew. Only of interest to a search that it did not have everything for.
    pub fn receive_index(&mut self, left: usize, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.here.left > 0 && search.here.turn == search.turn && !search.query.is_empty() {
            search.here.left = left;
            self.look_here(cx);
            cx.notify();
        }
    }

    /// Something changed in the mailbox: brings the results up to date where they are.
    pub fn refresh_results(&mut self, cx: &mut Context<Self>) {
        self.refresh_label_list(cx);
        let has_mail = self.mailbox.has_mail();
        let Some(search) = &mut self.search else {
            return;
        };
        if !has_mail {
            // Signed out, and the results are gone too.
            self.show_split(0, cx);
            return;
        }
        search.changes += 1;
        self.read_results_again(cx);
        self.read_again(cx);
        cx.notify();
    }

    fn read_results_again(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let finder = search.finder.clone();
        let asked: HashSet<_> = self.list.all().iter().map(|it| it.key.clone()).collect();
        let ids: Vec<_> = asked.iter().map(ToString::to_string).collect();
        let look = cx.background_spawn(async move { finder.with(|store| store.threads(&ids)) });
        search.updating = Some(cx.spawn(async move |mail, cx| {
            let Ok(found) = look.await else { return };
            let _ = mail.update(cx, |mail, cx| mail.replace_results(&asked, found, cx));
        }));
    }

    /// The words are not made into a search any more.
    pub fn stop_asking_what_is_meant(&mut self) {
        if let Some(search) = &mut self.search {
            search
                .asked
                .take_if(|it| matches!(it.state, Asking::Thinking(_)));
        }
    }

    fn replace_results(
        &mut self,
        asked: &HashSet<SharedString>,
        found: Conversations,
        cx: &mut Context<Self>,
    ) {
        let found = self.as_messages(found);
        // Results may have come in since the question. Those stay.
        let stays = self.list.refresh(asked, found);
        cx.notify();
        if !self.types_search() {
            self.stay(stays, cx);
        }
    }

    /// Does the same to the inbox as was just done to a result. Tells what undoing needs, which is
    /// only something for sample mail.
    pub fn change_inbox(
        &mut self,
        keys: &HashSet<SharedString>,
        act: &Act,
        cx: &mut Context<Self>,
    ) -> Vec<Message> {
        if !matches!(self.mailbox, Mailbox::Demo) {
            // Also asks for the results again, in case an answer from before is on its way.
            self.reload(cx);
            return vec![];
        }
        let (mailbox, all) = (&self.mailbox, Vec::from_iter(keys.clone()));
        self.list.change_aside(keys, |messages| {
            let _ = mailbox.change(&all, messages, act);
        })
    }

    /// The keys are about the results from now on, beginning with this one.
    pub fn show_results(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut().filter(|search| search.typing) else {
            return;
        };
        search.typing = false;
        search
            .asked
            .take_if(|it| matches!(it.state, Asking::Thinking(_)));
        self.take_focus(cx);
        self.select(row, cx);
    }

    fn enter_results(&mut self, cx: &mut Context<Self>) {
        let is_current = self
            .search
            .as_ref()
            .is_some_and(|it| it.here.turn == it.turn);
        if is_current && !self.list.is_empty() {
            // The first one is marked already, while the words are typed.
            self.show_results(1, cx);
        }
    }

    fn open_first_result(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.here.turn != search.turn {
            // The list still shows what matched a letter ago.
            search.open_first = true;
        } else if !self.list.is_empty() {
            self.show_results(0, cx);
            self.open_message(cx);
        }
    }

    /// Has the words made into a search, or brings them back.
    fn ask_what_is_meant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut().filter(|it| !it.text.is_empty()) else {
            return;
        };
        match search
            .asked
            .take_if(|it| matches!(it.state, Asking::Made(..)))
        {
            Some(asked) => return self.set_search(asked.words, window, cx),
            None if matches!(&search.asked, Some(it) if matches!(it.state, Asking::Thinking(_))) => {
                return;
            }
            None => {}
        }
        let words = search.text.clone();
        let setup = match replies::setup(settings::get(cx)) {
            Ok(setup) => setup,
            Err(lack) => {
                search.asked = Some(Asked {
                    words,
                    state: Asking::Failed(lack.words().into()),
                    _leash: Leash::default(),
                    _task: Task::ready(()),
                });
                return cx.notify();
            }
        };
        let helper = setup.helper;
        let leash = Leash::default();
        let stop = leash.end();
        let input = words.to_string();
        let answer = cx.background_spawn(async move { setup.search_for(&input, &stop) });
        let task = cx.spawn_in(window, async move |mail, cx| {
            let answer = answer.await;
            let _ = crate::update_here(&mail, cx, |mail, window, cx| {
                // It is gone if the user typed on, and this task with it.
                let Some(asked) = mail.search.as_mut().and_then(|it| it.asked.as_mut()) else {
                    return;
                };
                match answer {
                    Ok(query) => {
                        let query = SharedString::from(query);
                        asked.state = Asking::Made(helper, query.clone());
                        mail.set_search(query, window, cx);
                    }
                    Err(trouble) => {
                        replies::note(trouble);
                        asked.state = Asking::Failed(replies::words(trouble, helper).into());
                    }
                }
                cx.notify();
            });
        });
        search.asked = Some(Asked {
            words,
            state: Asking::Thinking(helper),
            _leash: leash,
            _task: task,
        });
        cx.notify();
    }

    /// Types this in place of what is there.
    fn set_search(&mut self, text: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = &self.search else { return };
        let input = search.input.clone();
        input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        self.search_for(text, cx);
    }

    /// What the field in the toolbar has now.
    pub fn type_search(&mut self, text: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            self.open_search(window, cx);
        }
        if let Some(search) = &mut self.search {
            search.typing = true;
        }
        self.set_search(text, window, cx);
    }

    pub fn search_words(&self, cx: &App) -> Option<SharedString> {
        let search = self.search.as_ref()?;
        Some(search.input.read(cx).value())
    }

    // What it looks like

    /// What Tab does with the words, if there is somebody to ask.
    fn ask_hint(&self, cx: &App) -> Option<Hint> {
        let search = self.search.as_ref().filter(|it| !it.text.is_empty())?;
        let helper = settings::get(cx).suggest.helper()?;
        let name = match (search.asked.as_ref().map(|it| &it.state), helper) {
            (Some(Asking::Thinking(_)), _) => return None,
            (Some(Asking::Made(..)), _) => "My words",
            (_, Helper::Claude) => "Ask Claude",
            (_, Helper::Codex) => "Ask Codex",
        };
        Some(("Tab", name, Command::AskSearch))
    }

    /// How much was found, and where it was looked for.
    fn search_state(&self, search: &Search) -> String {
        if search.text.is_empty() {
            return "Finds words in names, addresses, subjects and text.".into();
        }
        if search.query.is_empty() && search.query.unclear.is_empty() {
            return "Go on typing.".into();
        }
        let made = match search.asked.as_ref().map(|it| &it.state) {
            Some(Asking::Thinking(helper)) => return format!("{} is thinking…", helper.name()),
            Some(Asking::Failed(why)) => return format!("{why}."),
            Some(Asking::Made(helper, _)) => {
                format!("{} made this from your words. ", helper.name())
            }
            None => String::new(),
        };
        let conversations = |count: usize| match count {
            1 => "1 conversation".to_owned(),
            count => format!("{count} conversations"),
        };
        let here = &search.here;
        let live = !matches!(self.mailbox, Mailbox::Demo);
        let mut state = if let Some(error) = &here.error {
            format!("Can't search this Mac: {error}.")
        } else if !search.query.only_gmail.is_empty() {
            let only = search.query.only_gmail.join(" ");
            format!("Only Gmail can answer {only}.")
        } else if here.turn != search.turn {
            "Searching.".into()
        } else {
            let place = if live { " on this Mac" } else { "" };
            match (here.count, here.more) {
                (0, _) => format!("Nothing found{place}."),
                (count, true) => format!("The best {}{place}.", conversations(count)),
                (count, false) => format!("{}{place}.", conversations(count)),
            }
        };
        match &search.gmail {
            Gmail::Unasked => {}
            Gmail::Asked => state += " Asking Gmail.",
            Gmail::Answered { new, more } => {
                state += &match new {
                    0 if *more => String::new(),
                    0 => " Gmail has no others.".into(),
                    new if here.count == 0 => format!(" {new} from Gmail."),
                    new => format!(" {new} more from Gmail."),
                };
                if *more {
                    state += " Gmail has others, so add a word.";
                }
            }
            Gmail::SignedOut => state += " Signed out, so Gmail was not searched.",
            Gmail::Failed(reason) => state += &format!(" {reason}, so Gmail was not searched."),
        }
        if here.left > 0 {
            state += &format!(" {} messages are not searchable yet.", here.left);
        }
        if !search.query.unclear.is_empty() {
            state += &format!(" Left out: {}.", search.query.unclear.join(" "));
        }
        made + &state
    }

    /// Above what was found: how much, and where it was looked for. The words are in the toolbar.
    pub fn render_search_line(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let shown = !self.reading || self.columns();
        let search = self.search.as_ref().filter(|_| shown)?;
        let Look { colors, layout } = look;
        // It takes the keys, also when nobody sees it.
        let input = Input::new(&search.input).appearance(false);
        let input = div().absolute().size_0().overflow_hidden().child(input);
        let ask = self.ask_hint(cx).filter(|_| search.typing);
        let ask = ask.map(|hint| self.render_hint("ask", hint, look, cx));
        let state = div()
            .flex_1()
            .min_w_0()
            .line_clamp(if layout == Layout::Narrow { 3 } else { 2 })
            .child(self.search_state(search));
        Some(
            div()
                .w_full()
                .py(px(8.))
                .pl(px(24.))
                .pr(layout.margin())
                .set(text::META)
                .line_height(px(18.))
                .text_color(colors.muted)
                .flex()
                .items_center()
                .gap(px(8.))
                .child(input)
                .child(state)
                .children(ask),
        )
    }

    /// Below the field while the words are typed: what they found, or what they can be.
    pub fn render_search_results(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let search = self.search.as_ref().filter(|search| search.typing)?;
        if search.text.is_empty() {
            return Some(render_help(
                look,
                settings::get(cx).suggest.helper().is_some(),
            ));
        }
        Some(self.render_result_list(look, cx))
    }
}

/// Gmail's operators that also work here.
fn render_help(look: Look, asks: bool) -> AnyElement {
    const HELP: &[(&str, &str)] = &[
        ("from:priya", "Also to: and subject:"),
        ("\"two words\"", "Exactly these words"),
        ("-invoice", "Without this word"),
        ("is:unread", "Also is:read and is:starred"),
        ("has:attachment", "Something is attached"),
        ("label:travel", "With this label"),
        ("is:muted", "Muted on this Mac"),
        ("after:2026/11/30", "Since that day. Also before:"),
        ("newer_than:7d", "Or 2m, 1y. Also older_than:"),
    ];
    const ASKS: (&str, &str) = ("last week's invoices", "Or your own words, then Tab");
    let Look { colors, layout } = look;
    let (width, start) = match layout {
        Layout::Wide | Layout::Medium => (size::COLUMN_W, 24.),
        Layout::Narrow => (156., 24.),
    };
    let row = |&(words, does): &(&'static str, &'static str), colors: &Colors| {
        div()
            .h(px(size::ROW_H))
            .pr(layout.margin())
            .flex()
            .items_center()
            .child(
                bold(words)
                    .flex_none()
                    .w(px(width))
                    .pl(px(start))
                    .text_color(colors.accent),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.muted)
                    .child(does),
            )
    };
    div()
        .id("search-help")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .children(asks.then(|| row(&ASKS, &colors)))
        .children(HELP.iter().map(|help| row(help, &colors)))
        .when(layout == Layout::Narrow, |this| this.set(text::META))
        .into_any_element()
}
