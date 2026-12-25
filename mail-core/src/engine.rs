//! Runs login and sync on a thread of its own, and tells the app what happens.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

use crate::{
    Attachments, Client, Error, Hold as _, Images, Result, Store, Unsubscriber,
    attachments::Connection,
    changes,
    gmail::{self, Endpoints, Gmail},
    oauth::Login,
    outbox::{self, Nudge},
    places::{More, Place},
    search::{self, Ask, Matches},
    session::Session,
    sync,
};

/// How often to ask Gmail for changes when it can and cannot tell us about them itself.
const POLL_WITH_PUSH: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_secs(20);
/// Gmail stops reporting changes after seven days unless it is asked again.
const WATCH_AGAIN: Duration = Duration::from_hours(24);
/// Gmail does not report new and renamed labels, so ask for them now and then.
const LABELS_AGAIN: Duration = Duration::from_secs(300);

/// Google does this on its own, weekly while the app is in testing.
const LOGIN_ENDED: &str = "Google ended the login. Sign in again to get new mail";
const KEYCHAIN_SERVICE: &str = "mail-client";
const KEYCHAIN_ENTRY: &str = "google-login";

/// Where the login is kept between runs.
pub enum TokenStore {
    Keychain,
    /// For tests.
    Memory(Mutex<Option<String>>),
}

impl TokenStore {
    fn entry() -> Result<keyring::v1::Entry> {
        keyring::v1::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ENTRY).map_err(keychain)
    }

    fn load(&self) -> Result<Option<String>> {
        match self {
            Self::Memory(token) => Ok(token.hold().clone()),
            Self::Keychain => match Self::entry()?.get_password() {
                Ok(token) => Ok(Some(token)),
                Err(keyring::v1::Error::NoEntry) => Ok(None),
                Err(error) => Err(keychain(error)),
            },
        }
    }

    fn save(&self, token: &str) -> Result<()> {
        match self {
            Self::Memory(saved) => {
                *saved.hold() = Some(token.into());
                Ok(())
            }
            Self::Keychain => Self::entry()?.set_password(token).map_err(keychain),
        }
    }

    fn delete(&self) -> Result<()> {
        match self {
            Self::Memory(token) => {
                *token.hold() = None;
                Ok(())
            }
            Self::Keychain => match Self::entry()?.delete_credential() {
                Ok(()) | Err(keyring::v1::Error::NoEntry) => Ok(()),
                Err(error) => Err(keychain(error)),
            },
        }
    }
}

fn keychain(error: keyring::v1::Error) -> Error {
    Error::Other(format!("Keychain: {error}"))
}

pub struct Config {
    pub client: Client,
    pub database: PathBuf,
    pub tokens: TokenStore,
    endpoints: Endpoints,
    backoff: Duration,
    /// The first wait before trying a failed sync again; doubles up to a minute.
    retry: Duration,
}

impl Config {
    pub fn new(client: Client, database: PathBuf) -> Self {
        Self {
            client,
            database,
            tokens: TokenStore::Keychain,
            endpoints: Endpoints::google(),
            backoff: Duration::from_secs(1),
            retry: Duration::from_secs(5),
        }
    }

    /// Talks to a fake Gmail and never touches the keychain.
    pub fn fake(origin: &str, database: PathBuf, token: Option<&str>) -> Self {
        Self {
            client: Client {
                client_id: "fake-client".into(),
                client_secret: "fake-secret".into(),
                project_id: "fake-project".into(),
            },
            database,
            tokens: TokenStore::Memory(Mutex::new(token.map(Into::into))),
            endpoints: Endpoints::at(origin),
            backoff: Duration::from_millis(5),
            retry: Duration::from_millis(200),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Starting,
    /// `note` says why, when it was not the user's choice.
    SignedOut {
        note: Option<String>,
    },
    WaitingForBrowser,
    Syncing {
        done: usize,
        total: usize,
    },
    UpToDate,
    /// The last sync failed. It is tried again on its own.
    Failed(String),
}

pub enum Event {
    Status(Status),
    /// The inbox in the database is different now.
    MailChanged,
    /// The text of these messages is here now, as HTML if `true`.
    BodiesArrived(Vec<(String, bool)>),
    /// Unread mail arrived, newest last. Not sent for what a first sync finds. Mail comes a second
    /// time if it turns out to be in the primary tab only after it was reported.
    NewMail(Vec<NewMail>),
    /// Other drafts are here now, or they are saved.
    DraftsChanged,
    /// A mail is on its way, or waits longer.
    OutboxChanged,
    Sent {
        draft: i64,
    },
    /// The mail is a draft again.
    NotSent {
        draft: i64,
        why: String,
    },
    /// Nobody can tell whether this mail was sent. The user has to look.
    Unclear {
        draft: i64,
    },
    /// Gmail will never take a change, so it is undone here. Says why.
    Refused(String),
    /// Show this page in the system browser.
    OpenUrl(String),
    /// What Gmail has for the search of this `turn`, or why there is no answer.
    Found {
        turn: u64,
        result: std::result::Result<Matches, String>,
    },
    /// The next part of this list is here, and whether Gmail has more of it. Or why there is no
    /// answer.
    Listed {
        place: Place,
        result: std::result::Result<bool, String>,
    },
    /// Search knows more of the mail on this Mac now, and all of it if none is left.
    Indexed {
        left: usize,
    },
}

pub struct NewMail {
    pub id: String,
    pub sender: String,
    pub subject: String,
    pub snippet: String,
}

enum Request {
    /// Tell Gmail what was changed here.
    SendChanges,
    /// Look for labels made elsewhere.
    Labels,
    Stop,
    SignIn,
    SignOut,
    Sync,
}

/// Stops when dropped, after what it is doing.
pub struct Engine {
    requests: Sender<Request>,
    wanted: Wanted,
    asks: Asks,
    lists: Lists,
    writes: Writes,
    connection: Connection,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
    }
}

impl Engine {
    pub fn start(config: Config, on_event: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let (requests, inbox) = channel();
        let on_event = Arc::new(on_event);
        let (nudge, nudges) = channel();
        {
            let (database, on_event) = (config.database.clone(), on_event.clone());
            std::thread::Builder::new()
                .name("mail-index".into())
                .spawn(move || search::keep_indexed(&database, &nudges, &*on_event))
                .expect("failed to start the index thread");
        }
        let on_event = Arc::new(move |event| {
            if matches!(
                event,
                Event::MailChanged | Event::BodiesArrived(_) | Event::Listed { .. }
            ) {
                let _ = nudge.send(());
            }
            on_event(event);
        });
        let again = requests.clone();
        let wanted = Wanted::default();
        let worker_wanted = wanted.clone();
        let asks = Asks::default();
        let worker_asks = asks.clone();
        let lists = Lists::default();
        let worker_lists = lists.clone();
        let writes = Writes::default();
        let worker_writes = writes.clone();
        let connection = Connection::default();
        let worker_connection = connection.clone();
        std::thread::Builder::new()
            .name("mail-sync".into())
            .spawn(move || match Store::open(&config.database) {
                Ok(store) => {
                    let mut worker = Worker::new(config, store, on_event, again, worker_wanted);
                    worker.asks = worker_asks;
                    worker.lists = worker_lists;
                    worker.writes = worker_writes;
                    worker.connection = worker_connection;
                    worker.run(&inbox);
                }
                Err(error) => on_event(Event::Status(Status::Failed(error.to_string()))),
            })
            .expect("failed to start the sync thread");
        Self {
            requests,
            wanted,
            asks,
            lists,
            writes,
            connection,
        }
    }

    /// Downloads attachments with this login, and keeps pictures of messages next to the images.
    pub fn attachments(&self, images: &Images) -> Attachments {
        Attachments::new(self.connection.clone(), images.kept())
    }

    /// `anywhere` also allows this computer and its network, for tests.
    pub fn unsubscriber(&self, anywhere: bool) -> Unsubscriber {
        Unsubscriber::new(self.connection.clone(), anywhere)
    }

    /// Also restarts a sign-in that is already waiting for the browser.
    pub fn sign_in(&self) {
        let _ = self.requests.send(Request::SignIn);
    }

    /// Forgets the login and deletes the local copy of the mail.
    pub fn sign_out(&self) {
        let _ = self.requests.send(Request::SignOut);
    }

    pub fn sync(&self) {
        let _ = self.requests.send(Request::Sync);
    }

    /// Tells Gmail about what was changed in the store.
    pub fn send_changes(&self) {
        let _ = self.requests.send(Request::SendChanges);
    }

    /// Looks after drafts and mail to send, because the store has something new. Without a login
    /// they wait for one.
    pub fn send_mail(&self) {
        if let Some(outbox) = &*self.writes.hold() {
            let _ = outbox.send(Nudge::Look);
        }
    }

    /// Gets the names of the labels again.
    pub fn refresh_labels(&self) {
        let _ = self.requests.send(Request::Labels);
    }

    /// Asks Gmail, which answers with `Event::Found`. `false` if nobody is signed in.
    pub fn search(&self, turn: u64, query: &str) -> bool {
        let query = query.into();
        self.ask(Ask::Search { turn, query })
    }

    /// Gets all messages of a conversation that a search found.
    pub fn complete_thread(&self, id: &str) {
        self.ask(Ask::Thread(id.into()));
    }

    fn ask(&self, ask: Ask) -> bool {
        match &*self.asks.hold() {
            Some(asks) => asks.send(ask).is_ok(),
            None => false,
        }
    }

    /// Gets the next part of a list, or what is missing at its `top`. Gmail's answer comes as
    /// `Event::Listed`, unless another list is asked for before that. `false` if nobody is signed
    /// in.
    pub fn list(&self, place: &Place, top: bool) -> bool {
        let place = place.clone();
        match &*self.lists.hold() {
            Some(lists) => lists.send(More { place, top }).is_ok(),
            None => false,
        }
    }

    /// Downloads the text of these messages next, because the user is looking at them.
    pub fn want_bodies(&self, ids: Vec<String>) {
        // Not a request to the worker, which may be busy with a sync.
        if let Some(wanted) = &*self.wanted.hold() {
            let _ = wanted.send(ids);
        }
    }
}

/// Takes the ids of messages to download first, while signed in.
type Wanted = Arc<Mutex<Option<Sender<Vec<String>>>>>;
/// Takes questions for Gmail, while signed in.
type Asks = Arc<Mutex<Option<Sender<Ask>>>>;
/// Takes lists that somebody reached the end of, while signed in.
type Lists = Arc<Mutex<Option<Sender<More>>>>;
/// Told about drafts and mail to send, while signed in.
type Writes = Arc<Mutex<Option<Sender<Nudge>>>>;

struct Worker {
    config: Config,
    store: Store,
    agent: ureq::Agent,
    session: Option<Session>,
    on_event: Arc<dyn Fn(Event) + Send + Sync>,
    /// For the push thread, to ask for a sync.
    requests: Sender<Request>,
    wanted: Wanted,
    asks: Asks,
    lists: Lists,
    writes: Writes,
    connection: Connection,
    /// When to ask Gmail again to tell us about changes.
    watch_at: Option<Instant>,
    failures: u32,
    /// The same for telling Gmail about changes.
    unsent: u32,
    labeled: Option<Instant>,
}

impl Worker {
    fn new(
        config: Config,
        store: Store,
        on_event: Arc<dyn Fn(Event) + Send + Sync>,
        requests: Sender<Request>,
        wanted: Wanted,
    ) -> Self {
        Self {
            config,
            store,
            agent: gmail::agent(),
            session: None,
            on_event,
            requests,
            wanted,
            asks: Asks::default(),
            lists: Lists::default(),
            writes: Writes::default(),
            connection: Connection::default(),
            watch_at: None,
            failures: 0,
            unsent: 0,
            labeled: None,
        }
    }

    fn status(&self, status: Status) {
        (self.on_event)(Event::Status(status));
    }

    fn run(mut self, requests: &Receiver<Request>) {
        match self.config.tokens.load() {
            Ok(Some(token)) => self.connect(self.gmail(token)),
            Ok(None) => self.status(Status::SignedOut { note: None }),
            Err(error) => self.status(Status::SignedOut {
                note: Some(error.to_string()),
            }),
        }
        let mut waiting: VecDeque<_> = self.session.iter().map(|_| Request::Sync).collect();
        loop {
            let request = match waiting.pop_front() {
                Some(request) => request,
                None => match requests.recv_timeout(self.pause()) {
                    Ok(request) => request,
                    Err(RecvTimeoutError::Timeout) => Request::Sync,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            match request {
                Request::Sync => {
                    // One look at Gmail answers everyone who asked for it by now.
                    waiting.extend(requests.try_iter());
                    waiting.retain(|request| !matches!(request, Request::Sync));
                    self.sync();
                }
                // Gmail was out of reach, so first see what happened to that mail.
                Request::SendChanges if self.unsent + self.failures > 0 => {
                    waiting.push_back(Request::Sync);
                }
                Request::SendChanges => {
                    if let Err(error) = self.send_changes() {
                        self.status(Status::Failed(error.to_string()));
                    }
                }
                Request::Labels => self.learn_labels(),
                Request::SignOut => self.sign_out(),
                Request::SignIn => waiting.extend(self.sign_in(requests)),
                Request::Stop => return,
            }
        }
    }

    /// How long to leave Gmail alone if nobody asks for anything.
    fn pause(&self) -> Duration {
        let failures = self.failures.max(self.unsent);
        if failures > 0 {
            let wait = self.config.retry * 2u32.pow(failures.min(5) - 1);
            return wait.min(Duration::from_secs(60));
        }
        let pause = match &self.session {
            Some(session) if session.is_pushed() => POLL_WITH_PUSH,
            _ => POLL,
        };
        // Someone may be waiting to hear about the mail that is not in its tab yet.
        match sync::times_asked(&self.store) {
            Some(times) => pause.min(self.config.retry * 3u32.pow(times.saturating_sub(1))),
            None => pause,
        }
    }

    fn gmail(&self, refresh_token: String) -> Gmail {
        Gmail::new(
            self.agent.clone(),
            self.config.endpoints.clone(),
            self.config.client.clone(),
            refresh_token,
            self.config.backoff,
        )
    }

    fn connect(&mut self, gmail: Gmail) {
        self.watch_at = None;
        self.labeled = None;
        let session = Session::start(
            gmail,
            self.config.database.clone(),
            // A minute, because Gmail's limits are for each minute.
            self.config.backoff * 60,
            self.on_event.clone(),
        );
        *self.wanted.hold() = Some(session.wanted.clone());
        *self.asks.hold() = Some(session.asks.clone());
        *self.lists.hold() = Some(session.lists.clone());
        *self.writes.hold() = Some(session.outbox.clone());
        *self.connection.hold() = Some(session.gmail.clone());
        self.session = Some(session);
    }

    fn disconnect(&mut self) {
        self.session = None;
        *self.wanted.hold() = None;
        *self.asks.hold() = None;
        *self.lists.hold() = None;
        *self.writes.hold() = None;
        *self.connection.hold() = None;
    }

    /// Mail stays readable, and signing in again carries on from here.
    fn end_login(&mut self, note: &str) {
        self.disconnect();
        self.failures = 0;
        self.unsent = 0;
        let _ = self.config.tokens.delete();
        self.status(Status::SignedOut {
            note: Some(note.into()),
        });
    }

    /// What does not get through now goes with the next sync. The login may be over after this;
    /// that is not an error to report.
    fn send_changes(&mut self) -> Result<()> {
        let Some(session) = &self.session else {
            return Ok(());
        };
        let refused = refused(&self.on_event);
        let result = changes::send(&session.gmail, &mut self.store, changes::ALL, &refused);
        match result {
            Ok(()) => self.unsent = 0,
            Err(Error::SignedOut) => self.end_login(LOGIN_ENDED),
            // A login from before the app asked for this permission.
            Err(Error::Gmail {
                status: 403,
                message,
            }) if message.contains("insufficientPermissions") => {
                self.end_login("Sign in again so your changes reach Gmail");
            }
            Err(error) => {
                self.unsent += 1;
                return Err(error);
            }
        }
        Ok(())
    }

    fn learn_labels(&mut self) {
        let Some(session) = &self.session else { return };
        // Not worth a complaint: the names from before are still here.
        if let Ok(labels) = session.gmail.labels() {
            self.labeled = Some(Instant::now());
            let account = self.store.account().unwrap_or_default();
            let changed = self.store.set_label_names(&labels, account.as_deref());
            if changed.unwrap_or(false) {
                (self.on_event)(Event::MailChanged);
            }
        }
    }

    fn sync(&mut self) {
        let Some(session) = &self.session else { return };
        let on_event = &self.on_event;
        let last_change = self.store.last_change().unwrap_or_default();
        let result = sync::sync(&session.gmail, &mut self.store, &|store, done, total| {
            on_event(Event::Status(Status::Syncing { done, total }));
            on_event(Event::MailChanged);
            // A first sync takes minutes. What the user does meanwhile should not wait for it; if
            // it does not get through, it goes at the end. Older changes always do, because
            // it is not known yet what happened to that mail.
            let _ = changes::send(&session.gmail, store, last_change, &refused(on_event));
        });
        match result {
            Ok(outcome) => {
                self.failures = 0;
                if outcome.changed {
                    on_event(Event::MailChanged);
                }
                if !outcome.new.is_empty() {
                    on_event(Event::NewMail(outcome.new));
                }
                session.prefetch();
                let _ = session.outbox.send(Nudge::Synced);
                // After the sync, which tells what is new in a conversation since it was changed.
                let sent = self.send_changes();
                if self.session.is_none() {
                    return;
                }
                if self.labeled.is_none_or(|at| at.elapsed() > LABELS_AGAIN) {
                    self.learn_labels();
                }
                self.status(match sent {
                    Ok(()) => Status::UpToDate,
                    Err(error) => Status::Failed(error.to_string()),
                });
                self.watch();
            }
            Err(Error::SignedOut) => self.end_login(LOGIN_ENDED),
            Err(error) => {
                self.failures += 1;
                self.status(Status::Failed(error.to_string()));
            }
        }
    }

    /// Has Gmail tell us about changes. If it will not, polling still works.
    fn watch(&mut self) {
        let Some(session) = &self.session else { return };
        if self.watch_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        let result = session.gmail.watch();
        let wait = match &result {
            Ok(()) => WATCH_AGAIN,
            Err(Error::Network(_)) => Duration::ZERO,
            // Google may be busy, or somebody is just now giving the permission that is missing.
            Err(_) => self.config.retry * 60,
        };
        self.watch_at = Some(Instant::now() + wait);
        if result.is_ok() && !session.is_listening() {
            let requests = self.requests.clone();
            session.listen(self.config.retry, move || {
                let _ = requests.send(Request::Sync);
            });
        }
    }

    fn sign_out(&mut self) {
        // The last chance: they are deleted with the mail.
        let _ = self.send_changes();
        // Until everything is deleted, or a draft could come in after that.
        let writing = self.session.as_ref().map(|it| it.writing.clone());
        let _writing = writing.as_ref().map(|it| it.hold());
        if let Some(session) = &self.session {
            let _ = outbox::save_all(&session.gmail, &mut self.store);
        }
        self.disconnect();
        self.failures = 0;
        self.unsent = 0;
        // Before the login, because Lens may be closed at any moment: without a login it would
        // say that the user is signed out, with their mail still here.
        let cleared = self.store.clear_drafts().and(self.store.clear());
        if let Ok(Some(token)) = self.config.tokens.load() {
            gmail::revoke(&self.agent, &self.config.endpoints, &token);
        }
        let result = self.config.tokens.delete().and(cleared);
        (self.on_event)(Event::MailChanged);
        self.status(Status::SignedOut {
            note: result.err().map(|error| error.to_string()),
        });
    }

    /// Returns what to do next.
    fn sign_in(&mut self, requests: &Receiver<Request>) -> Vec<Request> {
        self.disconnect();
        let interrupted = Mutex::new(None);
        match self.log_in(requests, &interrupted) {
            Ok(true) => {
                // Asking for the page again is moot now, and would end this login.
                let mut next: Vec<_> = requests.try_iter().collect();
                next.retain(|request| {
                    !matches!(
                        request,
                        Request::SignIn | Request::Sync | Request::SendChanges | Request::Labels
                    )
                });
                next.push(Request::Sync);
                next
            }
            Ok(false) => Vec::from_iter(interrupted.hold().take()),
            Err(error) => {
                self.status(Status::SignedOut {
                    note: Some(error.to_string()),
                });
                vec![]
            }
        }
    }

    fn log_in(
        &mut self,
        requests: &Receiver<Request>,
        interrupted: &Mutex<Option<Request>>,
    ) -> Result<bool> {
        let login = Login::start(&self.config.client, &self.config.endpoints.auth)?;
        self.status(Status::WaitingForBrowser);
        (self.on_event)(Event::OpenUrl(login.url.clone()));
        let code = login.wait(|| match requests.try_recv() {
            Ok(Request::Sync | Request::SendChanges | Request::Labels)
            | Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Ok(request) => {
                *interrupted.hold() = Some(request);
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => true,
        })?;
        let Some(code) = code else { return Ok(false) };
        self.status(Status::Starting);
        let token = gmail::finish_login(
            &self.agent,
            &self.config.endpoints,
            &self.config.client,
            &login,
            &code,
        )
        .map_err(|error| match error {
            Error::SignedOut => {
                Error::Other("Google did not accept the sign-in. Try again.".into())
            }
            other => other,
        })?;
        let gmail = self.gmail(token.clone());
        // Never mix two mailboxes in one database. If it does not say whose mail it has, that can
        // only be a rest of what was signed out of.
        let account = gmail.profile()?.email_address;
        if self.store.account()?.as_ref() != Some(&account) {
            self.store.clear()?;
            (self.on_event)(Event::MailChanged);
        }
        self.config.tokens.save(&token)?;
        // Not before the login is kept, or a late answer could come in with nobody signed in.
        self.store.set_meta("account", &account)?;
        self.connect(gmail);
        Ok(true)
    }
}

/// Takes back here what Gmail refused, and says so.
fn refused(on_event: &Arc<dyn Fn(Event) + Send + Sync>) -> impl Fn(String) + use<> {
    let on_event = on_event.clone();
    move |why| {
        on_event(Event::MailChanged);
        on_event(Event::Refused(why));
    }
}
