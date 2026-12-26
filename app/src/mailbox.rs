//! Where messages come from: the made-up ones, or the local copy of a Gmail inbox.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

use gpui_kit::*;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use mail_core::{
    Act, Attachments, Client, Config, Engine, Event, File, Hold as _, Image, Images, Person, Place,
    Recipients, Shelf, Status, Store, Summary, Undo, Unsubscriber, Ways, files::Opened,
};

use crate::{
    Mail,
    email_view::{self, Page},
    fixtures, log, notify,
    search::Finder,
    settings,
};

/// A conversation, which is one row of the list. Most have a single message.
#[derive(Clone, Default)]
pub struct Message {
    /// Names the conversation in the webview's address, and finds it again after a sync.
    pub key: SharedString,
    /// Who wrote the newest message, leaving out the user if anyone else wrote.
    pub sender: SharedString,
    pub address: SharedString,
    /// Everyone who wrote, for the list.
    pub people: SharedString,
    pub subject: SharedString,
    pub snippet: SharedString,
    pub split: usize,
    /// Short, for the list.
    pub time: SharedString,
    /// With the day and the hour.
    pub full_time: SharedString,
    pub unread: bool,
    pub starred: bool,
    pub done: bool,
    /// New messages in it stay out of the inbox.
    pub muted: bool,
    pub labels: Vec<SharedString>,
    /// The list it is in, which decides which of its messages show. Any tab stands for the inbox,
    /// and for what a search found.
    pub place: Place,
    pub kept: Kept,
    /// Its messages, oldest first. Never empty.
    pub parts: Vec<Part>,
}

/// Where a conversation is at Gmail, whichever list shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kept {
    #[default]
    Inbox,
    Archive,
    Spam,
    Trash,
}

/// One message of a conversation.
#[derive(Clone)]
pub struct Part {
    pub key: SharedString,
    pub sender: SharedString,
    pub address: SharedString,
    pub unread: bool,
    /// Otherwise only what the list shows is here so far.
    pub has_body: bool,
    /// The body is ours to style, so it can follow the app's appearance.
    pub is_text: bool,
}

/// What the user is called where others go by name.
pub const YOU: &str = "You";

impl Message {
    pub fn is_conversation(&self) -> bool {
        self.parts.len() > 1
    }

    /// Names it in the webview's address, together with which of its messages to show.
    pub fn page_key(&self) -> String {
        let shelf = match self.place.shelf() {
            Shelf::Mail => return self.key.to_string(),
            Shelf::Drafts => DRAFTS,
            Shelf::Spam => SPAM,
            Shelf::Trash => TRASH,
        };
        format!("{}{shelf}", self.key)
    }

    fn newest(&self) -> &Part {
        self.parts.last().expect("a conversation has messages")
    }

    /// The newest message can be read.
    pub fn has_body(&self) -> bool {
        self.newest().has_body
    }

    pub fn is_text(&self) -> bool {
        !self.is_conversation() && self.newest().is_text
    }

    /// The first message to show unfolded: the first unread one, or else the newest.
    pub fn unfold_from(&self) -> usize {
        let unread = self.parts.iter().position(|part| part.unread);
        unread.unwrap_or(self.parts.len() - 1)
    }

    /// Everyone who wrote, in order of appearance, and how often.
    pub fn writers(&self) -> Vec<(&SharedString, usize)> {
        let mut writers: Vec<(&Part, usize)> = vec![];
        for part in &self.parts {
            match writers
                .iter_mut()
                .find(|(other, _)| other.address == part.address)
            {
                Some((_, count)) => *count += 1,
                None => writers.push((part, 1)),
            }
        }
        let writers = writers.into_iter();
        writers.map(|(part, count)| (&part.sender, count)).collect()
    }

    /// Fills in what follows from the messages.
    pub fn with_parts(mut self, parts: Vec<Part>) -> Self {
        self.parts = parts;
        let newest = self.parts.iter().rev();
        let newest = newest
            .clone()
            .find(|part| part.sender != YOU)
            .or(newest.clone().next());
        let newest = newest.expect("a conversation has messages").clone();
        self.sender = newest.sender;
        self.address = newest.address;
        self.people = match &self.writers()[..] {
            [(name, _)] => (*name).clone(),
            writers => {
                let names = writers.iter().map(|(name, _)| first_name(name));
                let mut names = names.collect::<Vec<_>>().join(", ");
                // Only the first word of a list is capitalized.
                names = names.replace(&format!(", {YOU}"), ", you");
                names.into()
            }
        };
        self.unread = self.parts.iter().any(|part| part.unread);
        self
    }
}

const DRAFTS: &str = "~drafts";
const SPAM: &str = "~spam";
const TRASH: &str = "~trash";

/// Takes `Message::page_key` apart.
pub fn shelf_of(key: &str) -> (&str, Shelf) {
    for (name, shelf) in [
        (DRAFTS, Shelf::Drafts),
        (SPAM, Shelf::Spam),
        (TRASH, Shelf::Trash),
    ] {
        if let Some(key) = key.strip_suffix(name) {
            return (key, shelf);
        }
    }
    (key, Shelf::Mail)
}

/// Which part of a place to read.
pub struct ListAsk {
    pub place: Place,
    pub most: usize,
    /// Also what may have gaps.
    pub loose: bool,
    /// The current conversation, which must not go just because it is below a gap.
    pub keep: Option<SharedString>,
}

/// The mail of a place, as far as it is here.
#[derive(Default)]
pub struct Listed {
    pub messages: Vec<Message>,
    pub cut: bool,
    pub loose: bool,
    pub whole: bool,
    pub unknown: bool,
}

/// What `read_lists` found, and the day its times are written for.
pub struct Lists {
    pub inbox: Option<Vec<Message>>,
    pub list: Option<Listed>,
    pub day: Date,
}

/// Reads the inbox if asked to, and a place if the list shows one.
pub fn read_lists(store: &Store, inbox: bool, ask: Option<&ListAsk>) -> mail_core::Result<Lists> {
    let day = today();
    Ok(Lists {
        inbox: inbox.then(|| read_inbox(store, day)).transpose()?,
        list: ask.map(|ask| read_list(store, ask, day)).transpose()?,
        day,
    })
}

fn read_inbox(store: &Store, day: Date) -> mail_core::Result<Vec<Message>> {
    let found = store.conversations()?.into_iter();
    let me = store.account()?.unwrap_or_default();
    Ok(found
        .map(|summaries| conversation(summaries, &me, day))
        .collect())
}

fn read_list(store: &Store, ask: &ListAsk, day: Date) -> mail_core::Result<Listed> {
    let mut found = store.listing(&ask.place, ask.most, ask.loose)?;
    if let Some(keep) = &ask.keep
        && !found.cut
        && !found
            .rows
            .iter()
            .any(|(_, parts)| parts[0].thread_id == **keep)
        && store.listed_by(&ask.place, keep)?.is_some()
    {
        found = store.listing(&ask.place, ask.most, true)?;
    }
    let me = store.account()?.unwrap_or_default();
    let rows = found.rows.into_iter();
    let rows = rows.map(|(date, parts)| listed(store, parts, &ask.place, date, &me, day));
    Ok(Listed {
        messages: rows.collect::<mail_core::Result<_>>()?,
        cut: found.cut,
        loose: found.loose,
        whole: found.whole,
        unknown: found.unknown,
    })
}

/// Short enough for a list of names.
fn first_name(name: &str) -> &str {
    let name = name.split('@').next().unwrap_or(name);
    name.split_whitespace().next().unwrap_or(name)
}

/// Gives a page for the webview.
pub type Pages = Arc<dyn Fn(&Page) -> Option<String> + Send + Sync>;
/// Gets a picture that a message shows, by the message and the part of it.
pub type Pictures = Arc<dyn Fn(&str, &str, Box<dyn FnOnce(Option<Image>) + Send>) + Send + Sync>;

/// All that the webview can load.
pub struct Sources {
    pub pages: Pages,
    pub pictures: Pictures,
    /// From the web.
    pub images: Arc<Images>,
}

/// A file in a conversation.
#[derive(Clone)]
pub struct Attached {
    /// The key of its message, and who sent that.
    pub message: SharedString,
    pub sender: SharedString,
    pub file: File,
}

type GotWays = Box<dyn FnOnce(mail_core::Result<Ways>) + Send>;
type GotFile = Box<dyn FnOnce(mail_core::Result<Arc<Vec<u8>>>) + Send>;

pub struct Live {
    store: Arc<Mutex<Store>>,
    /// What `read_ahead` has read, until it is used.
    first: Option<(Date, Vec<Message>)>,
    images: Arc<Images>,
    database: PathBuf,
    attachments: Arc<Attachments>,
    unsubscriber: Arc<Unsubscriber>,
    engine: Engine,
    opened: PathBuf,
    pub status: Status,
    /// The day the times in the list were written for.
    day: Date,
    /// When Gmail and this copy last agreed.
    pub synced: Option<SharedString>,
    _events: Task<()>,
    _wake: Subscription,
}

pub enum Mailbox {
    Demo,
    Live(Box<Live>),
    /// Real mail is not possible; says why.
    Broken(SharedString),
}

/// Gmail's own inbox categories.
const GMAIL_SPLITS: &[&str] = &["Primary", "Updates", "Promotions", "Social"];

impl Mailbox {
    pub fn splits(&self) -> &'static [&'static str] {
        match self {
            Self::Demo => fixtures::SPLITS,
            _ => GMAIL_SPLITS,
        }
    }

    /// Also while signed out: changes wait for the next login.
    pub fn can_change(&self) -> bool {
        !matches!(self, Self::Broken(_))
    }

    /// Changes conversations, here at once and at Gmail when it can be reached, and brings the
    /// messages up to date, which are those of them that are in a list. Returns how to undo it all.
    pub fn change(
        &self,
        keys: &[SharedString],
        messages: &mut [&mut Message],
        act: &Act,
    ) -> mail_core::Result<Option<Undo>> {
        let Self::Live(live) = self else {
            for message in messages {
                fixtures::change(message, act);
                if !matches!(message.place, Place::Tab(_)) {
                    message.done = !fixtures::is_in(message, &message.place);
                }
            }
            return Ok(None);
        };
        let mut store = live.store.hold();
        let undo = store.change_all(keys, act)?;
        live.engine.send_changes();
        for message in messages {
            if let Some(now) = live.message_in(&store, &message.key, &message.place)? {
                **message = now;
            }
            message.done = match &message.place {
                Place::Tab(_) => !store.in_inbox(&message.key)?,
                place => store.listed_by(place, &message.key)?.is_none(),
            };
        }
        Ok(Some(undo))
    }

    /// How the sender of a message can be told to stop. Answers from another thread.
    pub fn ways_to_unsubscribe(&self, key: &str, answer: GotWays) {
        match self {
            Self::Live(live) => live.unsubscriber.ways(key.into(), answer),
            _ => answer(Ok(fixtures::ways(key))),
        }
    }

    /// Tells them, and whether they took it. Nothing leaves this Mac for sample mail.
    pub fn unsubscribe(&self, address: String, answer: Box<dyn FnOnce(bool) + Send>) {
        match self {
            Self::Live(live) => live.unsubscriber.send(address, answer),
            _ => answer(true),
        }
    }

    /// The list has to be read again after this.
    pub fn undo(&self, undo: &Undo) -> mail_core::Result<()> {
        if let Self::Live(live) = self {
            live.store.hold().undo(undo)?;
            live.engine.send_changes();
        }
        Ok(())
    }

    /// The names of the labels there are to choose from.
    pub fn labels(&self) -> Vec<SharedString> {
        match self {
            Self::Demo => fixtures::LABELS.iter().map(|&name| name.into()).collect(),
            Self::Broken(_) => vec![],
            Self::Live(live) => {
                let names = live.store.hold().label_names();
                let names = names.unwrap_or_default().into_iter();
                names.map(Into::into).collect()
            }
        }
    }

    /// Looks for labels made elsewhere. They arrive like new mail.
    pub fn refresh_labels(&self) {
        if let Self::Live(live) = self {
            live.engine.refresh_labels();
        }
    }

    /// Where written mail is kept. `None` for sample mail, which goes nowhere.
    pub fn store(&self) -> Option<Arc<Mutex<Store>>> {
        match self {
            Self::Live(live) => Some(live.store.clone()),
            _ => None,
        }
    }

    /// Looks after what was written or is to be sent.
    pub fn send_mail(&self) {
        if let Self::Live(live) = self {
            live.engine.send_mail();
        }
    }

    pub fn is_offline(&self) -> bool {
        matches!(self.status(), Some(Status::Failed(_)))
    }

    pub fn status(&self) -> Option<&Status> {
        match self {
            Self::Live(live) => Some(&live.status),
            _ => None,
        }
    }

    pub fn signed_out(&self) -> bool {
        matches!(
            self.status(),
            Some(Status::SignedOut { .. } | Status::WaitingForBrowser)
        )
    }

    pub fn messages(&mut self) -> Vec<Message> {
        match self {
            Self::Demo => fixtures::messages(),
            Self::Broken(_) => vec![],
            Self::Live(live) => {
                live.day = today();
                if let Some((day, messages)) = live.first.take()
                    && day == live.day
                {
                    return messages;
                }
                let found = read_inbox(&live.store.hold(), live.day);
                found.unwrap_or_else(|error| {
                    live.status = Status::Failed(error.to_string());
                    vec![]
                })
            }
        }
    }

    /// The mail of another place. Demo mail is all in the `inbox`, also what left that.
    pub fn read_list(&self, ask: &ListAsk, inbox: &[Message]) -> Listed {
        match self {
            Self::Live(live) => {
                let store = live.store.hold();
                read_list(&store, ask, live.day).unwrap_or_default()
            }
            _ => Listed {
                messages: fixtures::place(inbox, &ask.place),
                whole: true,
                ..Listed::default()
            },
        }
    }

    /// Asks Gmail for the next part of a list, or for what is missing at its `top`. `false` if
    /// nobody is signed in.
    pub fn list(&self, place: &Place, top: bool) -> bool {
        matches!(self, Self::Live(live) if live.engine.list(place, top))
    }

    pub fn set_day(&mut self, day: Date) {
        if let Self::Live(live) = self {
            live.day = day;
        }
    }

    /// There is a mailbox, even if its inbox is empty.
    pub fn has_mail(&self) -> bool {
        match self {
            Self::Demo => true,
            Self::Broken(_) => false,
            Self::Live(live) => matches!(live.store.hold().account(), Ok(Some(_))),
        }
    }

    /// One conversation as it is now in this place, also if it is not in the inbox.
    pub fn message(&self, key: &str, place: &Place) -> Option<Message> {
        let Self::Live(live) = self else {
            return None;
        };
        let store = live.store.hold();
        live.message_in(&store, key, place).ok()?
    }

    /// The same for conversations that a search found, in that order.
    pub fn as_messages(&self, found: Vec<Vec<Summary>>) -> Vec<Message> {
        let Self::Live(live) = self else {
            return vec![];
        };
        let me = live.store.hold().account();
        let me = me.ok().flatten().unwrap_or_default();
        let found = found.into_iter();
        found
            .map(|summaries| conversation(summaries, &me, live.day))
            .collect()
    }

    /// For searching the mail that is here. Demo mail is searched as it is in `messages`.
    pub fn finder(&self, messages: &[Message]) -> Finder {
        match self {
            Self::Live(live) => {
                let database = live.database.clone();
                Finder::new(move || Store::open(&database))
            }
            _ => {
                let messages = messages.to_vec();
                Finder::new(move || Store::of_samples(fixtures::samples(&messages)))
            }
        }
    }

    /// `false` if nobody is signed in.
    pub fn ask_gmail(&self, turn: u64, query: &str) -> bool {
        matches!(self, Self::Live(live) if live.engine.search(turn, query))
    }

    /// Gets the rest of a conversation that a search found, if there may be more.
    pub fn complete(&self, key: &str) {
        if let Self::Live(live) = self
            && !live.store.hold().is_whole(key).unwrap_or(true)
        {
            live.engine.complete_thread(key);
        }
    }

    /// The same for a conversation in the inbox, but only if nothing else will.
    pub fn complete_if_left(&self, key: &str) {
        if let Self::Live(live) = self
            && live.store.hold().is_left_alone(key).unwrap_or(false)
        {
            live.engine.complete_thread(key);
        }
    }

    pub fn pages(&self) -> Pages {
        match self {
            Self::Demo => fixtures::pages(),
            Self::Broken(_) => Arc::new(|_| None),
            Self::Live(live) => {
                let store = live.store.clone();
                Arc::new(move |page| {
                    let store = store.hold();
                    match page {
                        Page::Message { key, .. } => message_page(&store, key),
                        Page::Conversation {
                            key,
                            unfold_from,
                            images,
                        } => {
                            let (key, shelf) = shelf_of(key);
                            let parts = store.conversation_in(key, shelf).ok()?;
                            Some(email_view::conversation_page(
                                &shown_parts(&store, parts).ok()?,
                                *unfold_from,
                                *images,
                            ))
                        }
                    }
                })
            }
        }
    }

    /// Two things to know about an open message, in words. Empty if not known. For a single
    /// message these are who it went to and what is attached, and else since when it goes on.
    pub fn details(&self, message: &Message) -> (String, String) {
        if message.is_conversation() {
            let since = match self {
                Self::Live(live) => {
                    let store = live.store.hold();
                    let parts = store.conversation_in(&message.key, message.place.shelf());
                    let parts = parts.unwrap_or_default();
                    let first = parts.first();
                    first.map(|first| full_time(first.date, live.day, &TimeZone::system()))
                }
                _ => Some("18 Dec".into()),
            };
            let since = since.map(|time| format!("Since {}", time.replace("Today", "today")));
            return (String::new(), since.unwrap_or_default());
        }
        let Self::Live(live) = self else {
            let files = fixtures::files(&message.key);
            return ("To you".into(), describe_files(&files));
        };
        let key = &message.parts[0].key;
        let store = live.store.hold();
        let (recipients, files) = store.details(key).unwrap_or_default();
        let me = store.account().ok().flatten().unwrap_or_default();
        (
            describe_recipients(&recipients, &me),
            describe_files(&files),
        )
    }

    pub fn sources(&self) -> Sources {
        Sources {
            pages: self.pages(),
            pictures: self.pictures(),
            images: self.images(),
        }
    }

    fn pictures(&self) -> Pictures {
        match self {
            Self::Live(live) => {
                let (store, attachments) = (live.store.clone(), live.attachments.clone());
                Arc::new(move |key, part, answer| {
                    let details = store.hold().details(key);
                    let mut files = details.map_or_default(|(_, files)| files);
                    files.retain(|file| file.part == part && file.shown_as.is_some());
                    match files.pop() {
                        Some(file) => attachments.picture(key.into(), file.part, file.kind, answer),
                        None => answer(None),
                    }
                })
            }
            _ => Arc::new(|key, part, answer| answer(fixtures::picture(key, part))),
        }
    }

    /// What is attached to the messages of a conversation, without the pictures that they show.
    pub fn files(&self, message: &Message) -> Vec<Attached> {
        let files = |part: &Part| match self {
            Self::Live(live) => {
                let details = live.store.hold().details(&part.key);
                details.map_or_default(|(_, files)| files)
            }
            _ => fixtures::files(&part.key),
        };
        let attached = message.parts.iter().flat_map(|part| {
            let files = files(part).into_iter();
            files.map(|file| Attached {
                message: part.key.clone(),
                sender: part.sender.clone(),
                file,
            })
        });
        attached.filter(|it| it.file.shown_as.is_none()).collect()
    }

    /// Gets a file from Gmail. Answers from another thread.
    pub fn get_file(&self, attached: &Attached, answer: GotFile) {
        let (key, part) = (attached.message.to_string(), attached.file.part.clone());
        match self {
            Self::Live(live) => live.attachments.get(key, part, answer),
            _ => answer(Ok(Arc::new(fixtures::file(&key, &part)))),
        }
    }

    /// Where files are while other apps show them.
    pub fn opened(&self) -> Opened {
        Opened::new(match self {
            Self::Live(live) => live.opened.clone(),
            _ => std::env::temp_dir().join(format!("lens-opened-{}", std::process::id())),
        })
    }

    /// Fetches images from the web for the messages of this mailbox.
    pub fn images(&self) -> Arc<Images> {
        match self {
            Self::Live(live) => live.images.clone(),
            // Demo mail may ask a test server on this computer.
            _ => Arc::new(Images::new(
                std::env::temp_dir().join(format!("lens-images-{}", std::process::id())),
                true,
            )),
        }
    }

    /// The address of the mailbox, if it is known yet.
    pub fn account(&self) -> String {
        match self {
            Self::Live(live) => live.store.hold().account(),
            _ => Ok(None),
        }
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    /// The conversation that a message is in, and whether the inbox has it.
    pub fn arrived(&self, message: &str) -> Option<(Message, bool)> {
        let Self::Live(live) = self else {
            return None;
        };
        let (thread, listed) = {
            let store = live.store.hold();
            let thread = store.thread_of(message).ok()??;
            let listed = store.in_inbox(&thread).ok()?;
            (thread, listed)
        };
        Some((self.message(&thread, &Place::Tab(0))?, listed))
    }

    /// Whether images from the web show without asking, by the choice from before the settings.
    pub fn shows_images(&self) -> bool {
        match self {
            Self::Live(live) => live.store.hold().shows_images().unwrap_or(false),
            _ => false,
        }
    }

    pub fn sign_in(&self) {
        if let Self::Live(live) = self {
            live.engine.sign_in();
        }
    }

    /// There are changes that Gmail does not know yet.
    pub fn has_unsent(&self) -> bool {
        match self {
            Self::Live(live) => {
                let store = live.store.hold();
                let waits = |result: mail_core::Result<bool>| result.unwrap_or(false);
                waits(store.has_unsent()) || waits(store.has_unsaved_drafts())
            }
            _ => false,
        }
    }

    pub fn sign_out(&self) {
        if let Self::Live(live) = self {
            live.engine.sign_out();
            live.images.clear();
            live.attachments.clear();
        }
    }

    pub fn sync(&self) {
        if let Self::Live(live) = self {
            live.engine.sync();
        }
    }

    pub fn mark_read<'a>(&self, keys: impl Iterator<Item = &'a SharedString>) {
        if let Self::Live(live) = self {
            for key in keys {
                // If this fails the message is unread again after the next sync, which is true.
                let _ = live.store.hold().mark_read(key);
            }
            live.engine.send_changes();
        }
    }

    /// Downloads these messages before the others.
    pub fn want_bodies(&self, keys: Vec<String>) {
        if let Self::Live(live) = self {
            live.engine.want_bodies(keys);
        }
    }
}

/// The environment asks for sample mail.
pub fn is_demo() -> bool {
    let mut names = ["MAIL_DEMO", "MAIL_SELFTEST"].iter();
    names.any(|name| std::env::var_os(name).is_some())
}

impl Live {
    fn message_in(
        &self,
        store: &Store,
        key: &str,
        place: &Place,
    ) -> mail_core::Result<Option<Message>> {
        let parts = store.conversation_in(key, place.shelf())?;
        if parts.is_empty() {
            return Ok(None);
        }
        let me = store.account()?.unwrap_or_default();
        let date = store.listed_by(place, key)?;
        let date = date.unwrap_or(parts[parts.len() - 1].date);
        listed(store, parts, place, date, &me, self.day).map(Some)
    }
}

/// Opens the mailbox the environment asks for, real mail by default.
pub fn open(cx: &mut Context<Mail>) -> Mailbox {
    if is_demo() {
        return Mailbox::Demo;
    }
    match open_live(cx) {
        Ok(live) => Mailbox::Live(Box::new(live)),
        Err(error) => {
            log::problem("Lens can't start", &error.to_string());
            Mailbox::Broken(error.to_string().into())
        }
    }
}

/// The mail on this Mac, and the inbox in it.
struct Ahead {
    config: Config,
    store: Store,
    first: Option<(Date, Vec<Message>)>,
}

static AHEAD: Mutex<Option<JoinHandle<mail_core::Result<Ahead>>>> = Mutex::new(None);

/// Begins to read the inbox. macOS needs the main thread for a while before there is a window, and
/// both are done sooner this way.
pub fn read_ahead() {
    if is_demo() {
        return;
    }
    let reading = std::thread::Builder::new().name("read-ahead".into());
    *AHEAD.hold() = reading.spawn(open_store).ok();
}

fn open_store() -> mail_core::Result<Ahead> {
    let config = match fake_gmail() {
        Some(config) => config,
        None => {
            let home = std::env::home_dir()
                .ok_or_else(|| mail_core::Error::Other("There is no home folder".into()))?;
            let client = Client::load(&home.join(".config/mail-client/oauth_client.json"))?;
            Config::new(client, settings::folder().join("mail.db"))
        }
    };
    let store = Store::open(&config.database)?;
    let day = today();
    // If that fails, it is tried again when the window wants it, and told there.
    let first = read_inbox(&store, day).ok().map(|inbox| (day, inbox));
    Ok(Ahead {
        config,
        store,
        first,
    })
}

fn open_live(cx: &mut Context<Mail>) -> mail_core::Result<Live> {
    let is_fake = fake_gmail().is_some();
    let ahead = AHEAD.hold().take().and_then(|it| it.join().ok());
    let Ahead {
        config,
        store,
        first,
    } = ahead.unwrap_or_else(open_store)?;
    let store = Arc::new(Mutex::new(store));
    // The time to undo starts again, now that the user can see it.
    store.hold().wait_again(mail_core::UNDO_SEND)?;
    let opened = config.database.with_file_name("opened");
    let images = config.database.with_file_name("images");
    let images = Arc::new(Images::new(images, is_fake));
    let database = config.database.clone();
    let (send, events) = async_channel::unbounded();
    let engine = Engine::start(config, move |event| {
        let _ = send.send_blocking(event);
    });
    let attachments = Arc::new(engine.attachments(&images));
    // The fake Gmail's senders are on this computer too.
    let unsubscriber = Arc::new(engine.unsubscriber(is_fake));
    let events = cx.spawn(async move |mail, cx| {
        while let Ok(event) = events.recv().await {
            let handled = mail.update(cx, |mail, cx| match event {
                Event::OpenUrl(url) if is_fake => println!("open {url}"),
                Event::OpenUrl(url) => cx.open_url(&url),
                Event::MailChanged => mail.reload(cx),
                Event::Status(status) => mail.set_status(status, cx),
                Event::BodiesArrived(bodies) => mail.receive_bodies(&bodies, cx),
                Event::NewMail(new) => mail.announce(&new, cx),
                Event::Refused(why) => {
                    log::note("Gmail did not accept a change");
                    mail.say(why.into(), cx);
                }
                Event::DraftsChanged | Event::OutboxChanged => mail.desk_changed(cx),
                Event::NotSent { .. } => {
                    log::note("A mail was not sent, and is a draft again");
                    mail.desk_changed(cx);
                }
                Event::Unclear { .. } => {
                    log::note("It is not clear whether a mail was sent");
                    mail.desk_changed(cx);
                }
                Event::Sent { draft } => mail.mail_left(draft, cx),
                Event::Found { turn, result } => mail.receive_found(turn, result, cx),
                Event::Listed { place, result } => mail.receive_listed(place, result, cx),
                Event::Indexed { left } => mail.receive_index(left, cx),
            });
            if handled.is_err() {
                return;
            }
        }
    });
    // The connection that waits for new mail does not survive sleep.
    let mail = cx.weak_entity();
    let wake = cx.on_system_wake(move |cx| {
        let _ = mail.update(cx, |mail, _| mail.mailbox.sync());
    });
    Ok(Live {
        store,
        first,
        images,
        database,
        attachments,
        unsubscriber,
        engine,
        opened,
        status: Status::Starting,
        day: today(),
        synced: None,
        _events: events,
        _wake: wake,
    })
}

/// `MAIL_FAKE_GMAIL=http://127.0.0.1:PORT MAIL_FAKE_DATABASE=PATH` uses the test server from
/// `mail-core`, signed in if `MAIL_FAKE_TOKEN` is set. Never available in release builds.
fn fake_gmail() -> Option<Config> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let origin = std::env::var("MAIL_FAKE_GMAIL").ok()?;
    let database = PathBuf::from(std::env::var_os("MAIL_FAKE_DATABASE")?);
    let token = std::env::var("MAIL_FAKE_TOKEN").ok();
    Some(Config::fake(&origin, database, token.as_deref()))
}

impl Mail {
    pub fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        let is_away = self.is_away();
        let Mailbox::Live(live) = &mut self.mailbox else {
            return;
        };
        let before = std::mem::replace(&mut live.status, status);
        match &live.status {
            Status::Failed(reason) => log::problem("Sync failed", reason),
            Status::SignedOut { note: Some(note) } => log::problem("Signed out", note),
            Status::UpToDate => log::solved(),
            _ => {}
        }
        let new_day = live.day != today();
        match live.status {
            Status::Syncing { .. } if self.list.has_nothing() && !is_away => {
                self.first_sync = true;
                self.untouched = true;
            }
            Status::Syncing { .. } => {}
            _ => self.first_sync = false,
        }
        if before == Status::WaitingForBrowser && live.status == Status::Starting {
            // The browser is in front now, and there is nothing left to do in it.
            cx.activate(true);
            notify::introduce(cx);
        }
        if new_day {
            self.reload(cx);
        }
        if self.mailbox.signed_out() {
            self.desk_changed(cx);
        }
        // An earlier try may have failed with the connection.
        if let Mailbox::Live(live) = &mut self.mailbox
            && live.status == Status::UpToDate
        {
            live.synced = Some(clock().into());
            self.want_current_bodies();
            self.try_list_again();
        }
        cx.notify();
    }
}

fn today() -> Date {
    Timestamp::now()
        .to_zoned_datetime(TimeZone::system())
        .date()
}

/// The time of day now.
pub fn clock() -> String {
    let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
    now.strftime("%H:%M").to_string()
}

fn join_names(mut names: Vec<String>) -> Option<String> {
    // One more name is as short as "1 other".
    if names.len() > 4 {
        let others = names.split_off(3).len();
        names.push(format!("{others} others"));
    }
    let last = names.pop()?;
    Some(if names.is_empty() {
        last
    } else {
        let last = if last == YOU { "you" } else { &last };
        format!("{} and {last}", names.join(", "))
    })
}

fn describe_recipients(recipients: &Recipients, me: &str) -> String {
    let names = |people: &[Person]| {
        let names = people
            .iter()
            .map(|person| {
                if person.address.eq_ignore_ascii_case(me) {
                    "you".to_owned()
                } else {
                    person.name.clone()
                }
            })
            .collect();
        join_names(names)
    };
    let all = [
        names(&recipients.to).map(|to| format!("to {to}")),
        names(&recipients.cc).map(|cc| format!("copied to {cc}")),
        names(&recipients.bcc).map(|bcc| format!("hidden copy to {bcc}")),
    ];
    let mut all = all.into_iter().flatten().collect::<Vec<_>>().join(", ");
    if let Some(first) = all.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    all
}

pub fn describe_size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// What is attached, without the pictures that the message shows itself.
pub fn describe_files(files: &[File]) -> String {
    let files = files.iter().filter(|file| file.shown_as.is_none());
    match &files.collect::<Vec<_>>()[..] {
        [] => String::new(),
        [file] => format!("{}, {}", file.name, describe_size(file.bytes)),
        [first, rest @ ..] => {
            let total = first.bytes + rest.iter().map(|file| file.bytes).sum::<u64>();
            format!(
                "{} and {} more, {}",
                first.name,
                rest.len(),
                describe_size(total)
            )
        }
    }
}

/// A message on its own.
fn message_page(store: &Store, key: &str) -> Option<String> {
    Some(match store.body(key).ok()? {
        Some((Some(html), _)) => {
            let (_, files) = store.details(key).ok()?;
            email_view::html_page(&email_view::with_pictures(&html, key, &files))
        }
        Some((None, Some(text))) => email_view::text_page(&text),
        Some((None, None)) => email_view::text_page(NO_TEXT),
        // Not shown: the app says that it is on its way.
        None => email_view::text_page(""),
    })
}

const NO_TEXT: &str = "This message has no text.";

fn shown_parts(store: &Store, parts: Vec<Summary>) -> mail_core::Result<Vec<email_view::Shown>> {
    let me = store.account()?.unwrap_or_default();
    let zone = TimeZone::system();
    let shown = parts.into_iter().map(|part| {
        let (recipients, files) = store.details(&part.id)?;
        let recipients = describe_recipients(&recipients, &me);
        Ok(email_view::Shown {
            body: match store.body(&part.id)? {
                Some((Some(_), _)) => email_view::Body::Html,
                Some((None, Some(text))) => email_view::Body::Text(text),
                Some((None, None)) => email_view::Body::Text(NO_TEXT.into()),
                None => email_view::Body::Missing,
            },
            sender: writer(&part, &me).into(),
            about: match recipients.strip_prefix("To ") {
                Some(to) => format!("{}, to {to}", part.address),
                None => part.address,
            },
            files: describe_files(&files),
            subject: part.subject,
            snippet: part.snippet,
            time: short_time(part.date, today(), &zone),
            full_time: full_time(part.date, today(), &zone),
            key: part.id,
        })
    });
    shown.collect()
}

fn writer<'a>(summary: &'a Summary, me: &str) -> &'a str {
    // It may have been written from another address of the user's.
    if summary.address.eq_ignore_ascii_case(me) || has(summary, "SENT") || has(summary, "DRAFT") {
        YOU
    } else {
        &summary.sender
    }
}

fn has(summary: &Summary, label: &str) -> bool {
    summary.label_ids.iter().any(|id| id == label)
}

fn conversation(summaries: Vec<Summary>, me: &str, today: Date) -> Message {
    // Each conversation is in one split. Gmail's own answer comes first; the labels of the
    // newest message only say where the rest goes.
    let inbox = summaries.iter().rev().find(|part| has(part, "INBOX"));
    let has_newest = |label: &str| inbox.is_some_and(|part| has(part, label));
    let split = if summaries.iter().any(|part| part.primary) {
        0
    } else if has_newest("CATEGORY_PROMOTIONS") {
        2
    } else if has_newest("CATEGORY_SOCIAL") || has_newest("CATEGORY_FORUMS") {
        3
    } else {
        usize::from(has_newest("CATEGORY_UPDATES"))
    };
    let mut labels: Vec<SharedString> = vec![];
    for label in summaries.iter().flat_map(|part| &part.labels) {
        if !labels.iter().any(|other| other == label) {
            labels.push(label.clone().into());
        }
    }
    let parts = summaries.iter().map(|part| Part {
        sender: writer(part, me).to_owned().into(),
        address: part.address.to_lowercase().into(),
        unread: has(part, "UNREAD"),
        has_body: part.has_body,
        is_text: !part.has_html,
        key: part.id.clone().into(),
    });
    let parts = parts.collect();
    let newest = summaries.last().expect("a conversation has messages");
    Message {
        split,
        time: short_time(newest.date, today, &TimeZone::system()).into(),
        full_time: full_time(newest.date, today, &TimeZone::system()).into(),
        starred: summaries.iter().any(|part| has(part, "STARRED")),
        done: false,
        muted: newest.muted,
        kept: match summaries.iter().any(|part| has(part, "INBOX")) {
            true => Kept::Inbox,
            false => Kept::Archive,
        },
        labels,
        key: newest.thread_id.clone().into(),
        subject: summaries[0].subject.clone().into(),
        snippet: newest.snippet.clone().into(),
        ..Message::default()
    }
    .with_parts(parts)
}

fn all_of(recipients: &Recipients) -> impl Iterator<Item = &Person> {
    let Recipients { to, cc, bcc } = recipients;
    to.iter().chain(cc).chain(bcc)
}

/// Mail of the user's own is listed by this.
fn goes_to(recipients: &Recipients, me: &str) -> String {
    let names = all_of(recipients).map(|person| {
        let is_me = person.address.eq_ignore_ascii_case(me);
        if is_me { "you" } else { &*person.name }.to_owned()
    });
    match join_names(names.collect()) {
        Some(names) => format!("To {names}"),
        None => "To nobody yet".into(),
    }
}

/// A conversation as a place lists it: by the date that put it where it is, and mail of the user's
/// own by who it goes to.
fn listed(
    store: &Store,
    parts: Vec<Summary>,
    place: &Place,
    date: i64,
    me: &str,
    today: Date,
) -> mail_core::Result<Message> {
    let newest = parts.iter().rev();
    let sent = newest
        .into_iter()
        .find(|part| writer(part, me) == YOU)
        .map(|part| part.id.clone());
    let mut message = conversation(parts, me, today);
    message.place = place.clone();
    match place {
        Place::Tab(_) => return Ok(message),
        Place::Spam => message.kept = Kept::Spam,
        Place::Trash => message.kept = Kept::Trash,
        _ => {}
    }
    message.time = short_time(date, today, &TimeZone::system()).into();
    if let (Place::Sent | Place::Drafts, Some(id)) = (place, sent) {
        let (recipients, _) = store.details(&id)?;
        message.people = goes_to(&recipients, me).into();
        if !message.is_conversation() {
            message.sender = message.people.clone();
            let address = all_of(&recipients)
                .map(|person| person.address.clone())
                .next();
            message.address = address.unwrap_or_default().into();
        }
    }
    Ok(message)
}

fn short_time(milliseconds: i64, today: Date, zone: &TimeZone) -> String {
    let Ok(at) = Timestamp::from_millisecond(milliseconds) else {
        return String::new();
    };
    let at = at.to_zoned_datetime(zone.clone());
    let format = if at.date() == today {
        "%H:%M"
    } else if is_recent(at.date(), today) {
        "%a %-d"
    } else if at.date().year() == today.year() {
        "%-d %b"
    } else {
        "%b %Y"
    };
    at.strftime(format).to_string()
}

fn full_time(milliseconds: i64, today: Date, zone: &TimeZone) -> String {
    let Ok(at) = Timestamp::from_millisecond(milliseconds) else {
        return String::new();
    };
    let at = at.to_zoned_datetime(zone.clone());
    let format = if at.date() == today {
        "Today %H:%M"
    } else if is_recent(at.date(), today) {
        "%a %-d %b %H:%M"
    } else {
        "%-d %b %Y %H:%M"
    };
    at.strftime(format).to_string()
}

/// So close that the name of the day says which one.
fn is_recent(date: Date, today: Date) -> bool {
    date < today
        && today
            .checked_sub(jiff::Span::new().days(6))
            .is_ok_and(|since| date >= since)
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI has a `test` attribute of its own.
    use super::{
        File, Kept, Message, Part, Person, Place, Recipients, Shelf, Summary, TimeZone, Timestamp,
        YOU, describe_files, describe_recipients, fixtures, full_time, goes_to, shelf_of,
        short_time, writer,
    };

    #[test]
    fn a_page_shows_the_messages_of_its_place() {
        let mut message = Message {
            key: "18f0a".into(),
            ..Message::default()
        };
        assert_eq!(message.page_key(), "18f0a");
        for (place, shelf) in [
            (Place::Starred, Shelf::Mail),
            (Place::Drafts, Shelf::Drafts),
            (Place::Spam, Shelf::Spam),
            (Place::Trash, Shelf::Trash),
        ] {
            message.place = place;
            assert_eq!(shelf_of(&message.page_key()), ("18f0a", shelf));
        }
    }

    #[test]
    fn demo_mail_moves_between_places() {
        use mail_core::Act;
        let mut messages = fixtures::messages();
        let there = |messages: &[Message], place| {
            let found = fixtures::place(messages, &place);
            found.iter().any(|it| it.key == messages[0].key)
        };
        assert!(there(&messages, Place::All) && !there(&messages, Place::Trash));
        fixtures::change(&mut messages[0], &Act::Star(true));
        assert!(there(&messages, Place::Starred));
        fixtures::change(&mut messages[0], &Act::Trash);
        assert!(there(&messages, Place::Trash) && messages[0].done);
        assert!(!there(&messages, Place::Starred) && !there(&messages, Place::All));
        fixtures::change(&mut messages[0], &Act::PutBack);
        assert!(messages[0].kept == Kept::Inbox && !messages[0].done);
        assert!(there(&messages, Place::Starred));
        fixtures::change(&mut messages[0], &Act::Archive);
        assert!(there(&messages, Place::All) && messages[0].done);
    }

    #[test]
    fn a_draft_shows_who_it_goes_to_and_not_who_writes_it() {
        let person = |name: &str| Person {
            name: name.into(),
            address: format!("{name}@x.example"),
        };
        let part = Summary {
            address: "me@work.example".into(),
            sender: "Me at work".into(),
            label_ids: vec!["DRAFT".into()],
            ..Summary::default()
        };
        assert_eq!(writer(&part, "me@x.example"), YOU);
        let shown = |recipients| goes_to(&recipients, "me@x.example");
        let (to, cc, bcc) = (vec![person("Bo")], vec![person("Cy")], vec![person("Di")]);
        let nobody = Recipients::default();
        assert_eq!(shown(nobody.clone()), "To nobody yet");
        assert_eq!(
            shown(Recipients {
                cc,
                ..nobody.clone()
            }),
            "To Cy"
        );
        assert_eq!(
            shown(Recipients {
                bcc: bcc.clone(),
                ..nobody.clone()
            }),
            "To Di"
        );
        assert_eq!(shown(Recipients { to, bcc, ..nobody }), "To Bo and Di");
    }

    #[test]
    fn times() {
        let zone = TimeZone::get("Asia/Karachi").unwrap();
        let today = jiff::civil::date(2026, 1, 1);
        let at = |text: &str| {
            let at: Timestamp = text.parse().unwrap();
            short_time(at.as_millisecond(), today, &zone)
        };
        // Karachi is five hours ahead, so this is already the new year there.
        assert_eq!(at("2025-12-31T19:05:00Z"), "00:05");
        assert_eq!(at("2025-12-31T18:59:00Z"), "Wed 31");
        assert_eq!(at("2025-12-26T12:00:00Z"), "Fri 26");
        assert_eq!(at("2025-12-25T12:00:00Z"), "Dec 2025");
        assert_eq!(at("2026-01-03T12:00:00Z"), "3 Jan");
        let full = |text: &str| {
            let at: Timestamp = text.parse().unwrap();
            full_time(at.as_millisecond(), today, &zone)
        };
        assert_eq!(full("2025-12-31T19:05:00Z"), "Today 00:05");
        assert_eq!(full("2025-12-31T18:59:00Z"), "Wed 31 Dec 23:59");
        assert_eq!(full("2025-06-01T12:00:00Z"), "1 Jun 2025 17:00");
    }

    #[test]
    fn who_is_in_a_conversation() {
        let conversation = |names: &[&str], unread: &[usize]| {
            let part = |(ix, name): (usize, &&str)| Part {
                key: ix.to_string().into(),
                sender: name.to_string().into(),
                address: format!("{name}@x.example").into(),
                unread: unread.contains(&ix),
                has_body: true,
                is_text: true,
            };
            Message::default().with_parts(names.iter().enumerate().map(part).collect())
        };
        let alone = conversation(&["Kofi Mensah"], &[]);
        assert_eq!(&*alone.people, "Kofi Mensah");
        let two = conversation(&["Kofi Mensah", YOU], &[]);
        assert_eq!(&*two.people, "Kofi, you");
        // The answer is the user's, but the conversation is with someone.
        assert_eq!(two.sender, "Kofi Mensah");
        let more = conversation(
            &[YOU, "Kofi Mensah", "priya@x.example", "Kofi Mensah"],
            &[2],
        );
        assert_eq!(&*more.people, "You, Kofi, priya");
        assert_eq!(more.unfold_from(), 2);
        assert!(more.unread);
        assert_eq!(two.unfold_from(), 1);
    }

    #[test]
    fn details() {
        let people = |names: &[&str]| -> Vec<Person> {
            let person = |name: &&str| Person {
                name: name.to_string(),
                address: format!("{name}@x.example"),
            };
            names.iter().map(person).collect()
        };
        let describe = |to: &[&str], cc: &[&str]| {
            let recipients = Recipients {
                to: people(to),
                cc: people(cc),
                bcc: vec![],
            };
            describe_recipients(&recipients, "Me@x.example")
        };
        assert_eq!(describe(&["Me"], &[]), "To you");
        assert_eq!(
            describe(&["Me", "Bo"], &["Cy"]),
            "To you and Bo, copied to Cy"
        );
        assert_eq!(
            describe(&["A", "B", "C", "D", "E"], &[]),
            "To A, B, C and 2 others"
        );
        assert_eq!(describe(&[], &[]), "");
        assert_eq!(describe(&[], &["Cy"]), "Copied to Cy");
        let hidden = Recipients {
            bcc: people(&["Me", "Bo"]),
            ..Recipients::default()
        };
        assert_eq!(
            describe_recipients(&hidden, "me@x.example"),
            "Hidden copy to you and Bo"
        );

        let file = |bytes| File {
            name: "plan.pdf".into(),
            bytes,
            ..File::default()
        };
        assert_eq!(describe_files(&[file(1_258_291)]), "plan.pdf, 1.3 MB");
        assert_eq!(
            describe_files(&[file(100), file(4_000)]),
            "plan.pdf and 1 more, 5 KB"
        );
        let mut logo = file(9_000);
        logo.shown_as = Some("logo".into());
        assert_eq!(describe_files(&[logo.clone(), file(100)]), "plan.pdf, 1 KB");
        assert_eq!(describe_files(&[logo]), "");
    }
}
