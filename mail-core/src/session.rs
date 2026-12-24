//! What runs beside the sync while signed in: downloading message bodies, and waiting for
//! Gmail to say that something changed. Each has its own thread and database connection, so
//! that a long download never holds up new mail.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

use crate::{
    Error, Event, Result, Store,
    gmail::Gmail,
    outbox::{self, Nudge},
    places::{self, More},
    quota,
    search::{self, Ask},
    sync,
};

type OnEvent = Arc<dyn Fn(Event) + Send + Sync>;

/// How long one background download should take. Longer would waste a slow line when the
/// user opens something else, shorter would waste a fast one on waiting.
const IDEAL_BATCH: Duration = Duration::from_secs(2);
const MAX_BATCH: usize = 25;

/// Its threads stop when this is dropped, after the request they are in.
pub struct Session {
    pub gmail: Arc<Gmail>,
    prefetch: Sender<()>,
    /// Downloads the bodies of the messages given here before any other.
    pub wanted: Sender<Vec<String>>,
    pub asks: Sender<Ask>,
    /// Gets parts of lists.
    pub lists: Sender<More>,
    pub outbox: Sender<Nudge>,
    /// Held by whoever talks to Gmail about drafts.
    pub writing: Arc<Mutex<()>>,
    /// Gmail tells us about changes, so there is little need to ask.
    pushed: Arc<AtomicBool>,
    listening: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

impl Session {
    /// `pause` is how long to wait after an error before downloading goes on.
    pub fn start(gmail: Gmail, database: PathBuf, pause: Duration, on_event: OnEvent) -> Self {
        let gmail = Arc::new(gmail);
        let (prefetch, start_prefetch) = channel();
        let (wanted, wants) = channel();
        let (asks, questions) = channel();
        let (lists, parts) = channel();
        let (outbox, nudges) = channel();
        let writing = Arc::new(Mutex::new(()));
        {
            let (gmail, database) = (gmail.clone(), database.clone());
            let (on_event, writing) = (on_event.clone(), writing.clone());
            spawn("mail-outbox", move || {
                outbox::run(&gmail, &database, pause, &*on_event, &nudges, &writing);
            });
        }
        {
            let (gmail, database) = (gmail.impatient(), database.clone());
            let on_event = on_event.clone();
            spawn("mail-search", move || {
                search::answer(&gmail, &database, pause / 12, &*on_event, &questions);
            });
        }
        {
            let (gmail, database) = (gmail.impatient(), database.clone());
            let (on_event, prefetch) = (on_event.clone(), prefetch.clone());
            // The texts of what is new in a list follow by themselves.
            let on_event = move |event| {
                on_event(event);
                let _ = prefetch.send(());
            };
            spawn("mail-places", move || {
                places::fill(&gmail, &database, &on_event, &parts);
            });
        }
        {
            let (gmail, database, on_event) = (gmail.clone(), database.clone(), on_event.clone());
            spawn("mail-prefetch", move || {
                prefetch_bodies(&gmail, &database, pause, &on_event, &start_prefetch);
            });
        }
        {
            let gmail = gmail.clone();
            spawn("mail-body", move || {
                fetch_wanted(&gmail, &database, &on_event, &wants);
            });
        }
        Self {
            gmail,
            prefetch,
            wanted,
            asks,
            lists,
            outbox,
            writing,
            pushed: Default::default(),
            listening: Default::default(),
            closed: Default::default(),
        }
    }

    /// Downloads the bodies that are missing and completes conversations, newest first.
    pub fn prefetch(&self) {
        let _ = self.prefetch.send(());
    }

    pub fn is_pushed(&self) -> bool {
        self.pushed.load(Ordering::Relaxed)
    }

    /// Whether `listen` is still at work. It gives up if Gmail will not have it.
    pub fn is_listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }

    /// Calls `changed` whenever Gmail reports a change, from now on.
    pub fn listen(&self, retry: Duration, changed: impl Fn() + Send + 'static) {
        let gmail = self.gmail.clone();
        let (pushed, closed) = (self.pushed.clone(), self.closed.clone());
        let listening = self.listening.clone();
        listening.store(true, Ordering::Relaxed);
        spawn("mail-push", move || {
            while !closed.load(Ordering::Relaxed) {
                match gmail.wait_for_change() {
                    Ok(change) => {
                        // Something may have happened while there was no connection.
                        let was_deaf = !pushed.swap(true, Ordering::Relaxed);
                        if (change || was_deaf) && !closed.load(Ordering::Relaxed) {
                            changed();
                        }
                    }
                    // No permission, or no subscription: asking again would not help.
                    Err(
                        Error::SignedOut
                        | Error::Gmail {
                            status: 400..=428, ..
                        },
                    ) => {
                        pushed.store(false, Ordering::Relaxed);
                        listening.store(false, Ordering::Relaxed);
                        return;
                    }
                    Err(_) => {
                        pushed.store(false, Ordering::Relaxed);
                        std::thread::sleep(retry);
                    }
                }
            }
        });
    }
}

fn spawn(name: &str, run: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .expect("failed to start a thread");
}

fn download(gmail: &Gmail, store: &mut Store, on_event: &OnEvent, ids: &[String]) -> Result<()> {
    let mut contents = gmail.contents(ids)?;
    // Deleted at Gmail. The next sync removes them; until then, do not ask again.
    for id in ids {
        if !contents.iter().any(|content| content.id == *id) {
            contents.push(crate::message::Content {
                id: id.clone(),
                ..Default::default()
            });
        }
    }
    store.save_contents(&contents)?;
    on_event(Event::BodiesArrived(
        contents
            .into_iter()
            .map(|content| (content.id, content.html.is_some()))
            .collect(),
    ));
    Ok(())
}

fn prefetch_bodies(
    gmail: &Gmail,
    database: &Path,
    pause: Duration,
    on_event: &OnEvent,
    start: &Receiver<()>,
) {
    let Ok(mut store) = Store::open(database) else {
        return;
    };
    let mut size = 2;
    // Mostly by the limit that Gmail has for each minute.
    let mut interrupted = false;
    loop {
        if interrupted {
            if let Err(RecvTimeoutError::Disconnected) = start.recv_timeout(pause) {
                return;
            }
        } else if start.recv().is_err() {
            return;
        }
        interrupted = true;
        loop {
            let first = store.without_body(size);
            let next = |ids: Vec<String>| match ids.is_empty() {
                true => store.older_without_body(size),
                false => Ok(ids),
            };
            let Ok(ids) = first.and_then(next) else {
                break;
            };
            if !ids.is_empty() {
                let units = quota::units(60, ids.len());
                let minute = gmail.meter.minute();
                gmail.meter.make_room(units, quota::BACKGROUND, minute);
                let began = Instant::now();
                if download(gmail, &mut store, on_event, &ids).is_err() {
                    size = 2;
                    break;
                }
                let took = began.elapsed();
                if took < IDEAL_BATCH / 2 {
                    size = (size * 2).min(MAX_BATCH);
                } else if took > IDEAL_BATCH * 2 {
                    size = (size / 2).max(1);
                }
            }
            match sync::complete_threads(gmail, &mut store, MAX_BATCH) {
                Ok(Some(true)) => on_event(Event::MailChanged),
                Ok(Some(false)) => {}
                Ok(None) if ids.is_empty() => {
                    interrupted = false;
                    break;
                }
                Ok(None) => {}
                Err(_) => break,
            }
            // Everything that asked meanwhile is served by this loop; a hangup ends it.
            loop {
                match start.try_recv() {
                    Ok(()) => {}
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                }
            }
        }
    }
}

fn fetch_wanted(gmail: &Gmail, database: &Path, on_event: &OnEvent, wants: &Receiver<Vec<String>>) {
    let Ok(mut store) = Store::open(database) else {
        return;
    };
    while let Ok(ids) = wants.recv() {
        // Someone skimming the list only wants the conversation they stopped at.
        let mut ids = wants.try_iter().last().unwrap_or(ids);
        let mut here = vec![];
        ids.retain(|id| match store.body(id) {
            Ok(Some((html, _))) => {
                here.push((id.clone(), html.is_some()));
                false
            }
            Ok(None) => true,
            Err(_) => false,
        });
        // Whoever asks does not know about these: their list was read before the text came.
        if !here.is_empty() {
            on_event(Event::BodiesArrived(here));
        }
        if !ids.is_empty() {
            let _ = download(gmail, &mut store, on_event, &ids);
        }
    }
}
