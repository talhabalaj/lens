//! Where messages come from: the made-up ones, or the local copy of a Gmail inbox.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use gpui_kit::*;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use mail_core::{
    Act, Attachments, Client, Config, Engine, Event, File, Image, Images, Person, Recipients,
    Status, Store, Summary, Undo, Unsubscriber, Ways, files::Opened,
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
    /// Its messages, oldest first. Never empty.
    pub parts: Vec<Part>,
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

    /// "and 2 others", beside the sender.
    pub fn others(&self) -> String {
        let others: Vec<_> = self
            .writers()
            .into_iter()
            .filter(|(name, _)| **name != self.sender)
            .collect();
        match others[..] {
            [] => String::new(),
            [(name, _)] if *name == YOU => "and you".into(),
            [(name, _)] => format!("and {name}"),
            _ => format!("and {} others", others.len()),
        }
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
    Live(Live),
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
        messages: Vec<&mut Message>,
        act: &Act,
    ) -> mail_core::Result<Option<Undo>> {
        let Self::Live(live) = self else {
            for message in messages {
                fixtures::change(message, act);
            }
            return Ok(None);
        };
        let mut store = live.store.lock().unwrap();
        let undo = store.change_all(keys, act)?;
        live.engine.send_changes();
        let me = store.account()?.unwrap_or_default();
        for message in messages {
            let now = store.conversation(&message.key)?;
            let listed = store.in_inbox(&message.key)?;
            if !now.is_empty() {
                *message = conversation(now, &me, live.day);
            }
            message.done = !listed;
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
            live.store.lock().unwrap().undo(undo)?;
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
                let names = live.store.lock().unwrap().label_names();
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
                let store = live.store.lock().unwrap();
                let found = store.conversations();
                let me = store.account().ok().flatten().unwrap_or_default();
                drop(store);
                match found {
                    Ok(found) => found
                        .into_iter()
                        .map(|summaries| conversation(summaries, &me, live.day))
                        .collect(),
                    Err(error) => {
                        live.status = Status::Failed(error.to_string());
                        vec![]
                    }
                }
            }
        }
    }

    /// The same for conversations that a search found, in that order.
    /// There is a mailbox, even if its inbox is empty.
    pub fn has_mail(&self) -> bool {
        match self {
            Self::Demo => true,
            Self::Broken(_) => false,
            Self::Live(live) => matches!(live.store.lock().unwrap().account(), Ok(Some(_))),
        }
    }

    /// One conversation as it is now, also if it is not in the inbox.
    pub fn message(&self, key: &str) -> Option<Message> {
        let Self::Live(live) = self else {
            return None;
        };
        let found = live.store.lock().unwrap().threads(&[key.into()]);
        self.as_messages(found.ok()?).pop()
    }

    pub fn as_messages(&self, found: Vec<Vec<Summary>>) -> Vec<Message> {
        let Self::Live(live) = self else {
            return vec![];
        };
        let me = live.store.lock().unwrap().account();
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
            && !live.store.lock().unwrap().is_whole(key).unwrap_or(true)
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
                    let store = store.lock().unwrap();
                    match page {
                        Page::Message { key, .. } => message_page(&store, key),
                        Page::Conversation {
                            key,
                            unfold_from,
                            images,
                        } => {
                            let parts = store.conversation(key).ok()?;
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
    /// message these are who it went to and what is attached, and else who wrote and when.
    pub fn details(&self, message: &Message) -> (String, String) {
        if message.is_conversation() {
            let names = message.writers().into_iter();
            let mut names: Vec<_> = names.map(|(name, _)| name.to_string()).collect();
            names.sort_by_key(|name| name == YOU);
            let since = match self {
                Self::Live(live) => {
                    let store = live.store.lock().unwrap();
                    let parts = store.conversation(&message.key).unwrap_or_default();
                    let first = parts.first();
                    first.map(|first| full_time(first.date, live.day, &TimeZone::system()))
                }
                _ => Some("18 Dec".into()),
            };
            let since = since.map(|time| format!("Since {}", time.replace("Today", "today")));
            return (
                join_names(names).unwrap_or_default(),
                since.unwrap_or_default(),
            );
        }
        let Self::Live(live) = self else {
            let files = fixtures::files(&message.key);
            return ("To you".into(), describe_files(&files));
        };
        let key = &message.parts[0].key;
        let store = live.store.lock().unwrap();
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
                    let details = store.lock().unwrap().details(key);
                    let mut files = details.map(|(_, files)| files).unwrap_or_default();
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
                let details = live.store.lock().unwrap().details(&part.key);
                details.map(|(_, files)| files).unwrap_or_default()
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
            Self::Live(live) => live.store.lock().unwrap().account(),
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
            let store = live.store.lock().unwrap();
            let thread = store.thread_of(message).ok()??;
            let listed = store.in_inbox(&thread).ok()?;
            (thread, listed)
        };
        Some((self.message(&thread)?, listed))
    }

    /// Whether images from the web show without asking, by the choice from before the settings.
    pub fn shows_images(&self) -> bool {
        match self {
            Self::Live(live) => live.store.lock().unwrap().shows_images().unwrap_or(false),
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
            Self::Live(live) => live.store.lock().unwrap().has_unsent().unwrap_or(false),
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
                let _ = live.store.lock().unwrap().mark_read(key);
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

/// Opens the mailbox the environment asks for, real mail by default.
pub fn open(cx: &mut Context<Mail>) -> Mailbox {
    if is_demo() {
        return Mailbox::Demo;
    }
    match open_live(cx) {
        Ok(live) => Mailbox::Live(live),
        Err(error) => {
            log::problem("Lens can't start", &error.to_string());
            Mailbox::Broken(error.to_string().into())
        }
    }
}

fn open_live(cx: &mut Context<Mail>) -> mail_core::Result<Live> {
    let fake = fake_gmail();
    let is_fake = fake.is_some();
    let config = match fake {
        Some(config) => config,
        None => {
            let home = std::env::home_dir()
                .ok_or_else(|| mail_core::Error::Other("There is no home folder".into()))?;
            let client = Client::load(&home.join(".config/mail-client/oauth_client.json"))?;
            Config::new(client, settings::folder().join("mail.db"))
        }
    };
    let store = Arc::new(Mutex::new(Store::open(&config.database)?));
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
                    mail.say(why.into(), cx)
                }
                Event::Found { turn, result } => mail.receive_found(turn, result, cx),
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
    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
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
            Status::Syncing { .. } if self.messages.is_empty() && self.search.is_none() => {
                self.first_sync = true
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
        // An earlier try may have failed with the connection.
        if let Mailbox::Live(live) = &mut self.mailbox
            && live.status == Status::UpToDate
        {
            live.synced = Some(clock().into());
            self.want_current_bodies();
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
fn clock() -> String {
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
    match (names(&recipients.to), names(&recipients.cc)) {
        (Some(to), Some(cc)) => format!("To {to}, copied to {cc}"),
        (Some(to), None) => format!("To {to}"),
        (None, Some(cc)) => format!("Copied to {cc}"),
        (None, None) => String::new(),
    }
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
            snippet: part.snippet,
            time: short_time(part.date, today(), &zone),
            full_time: full_time(part.date, today(), &zone),
            key: part.id,
        })
    });
    shown.collect()
}

fn writer<'a>(summary: &'a Summary, me: &str) -> &'a str {
    if summary.address.eq_ignore_ascii_case(me) || summary.label_ids.iter().any(|id| id == "SENT") {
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
    } else if has_newest("CATEGORY_UPDATES") {
        1
    } else {
        0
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
        labels,
        key: newest.thread_id.clone().into(),
        subject: summaries[0].subject.clone().into(),
        snippet: newest.snippet.clone().into(),
        ..Message::default()
    }
    .with_parts(parts)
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
        File, Message, Part, Person, Recipients, TimeZone, Timestamp, YOU, describe_files,
        describe_recipients, full_time, short_time,
    };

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
        assert_eq!((&*alone.people, &*alone.others()), ("Kofi Mensah", ""));
        let two = conversation(&["Kofi Mensah", YOU], &[]);
        assert_eq!((&*two.people, &*two.others()), ("Kofi, you", "and you"));
        // The answer is the user's, but the conversation is with someone.
        assert_eq!(two.sender, "Kofi Mensah");
        let more = conversation(
            &[YOU, "Kofi Mensah", "priya@x.example", "Kofi Mensah"],
            &[2],
        );
        assert_eq!(
            (&*more.people, &*more.others()),
            ("You, Kofi, priya", "and 2 others")
        );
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
