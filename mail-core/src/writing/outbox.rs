//! Sends mail, and never twice. A mail goes to Gmail as a draft first, and is then sent with one
//! small request that names the draft. Gmail deletes a draft by sending it, so the same request
//! cannot send another copy later. That a mail is about to be sent is on disk before the request
//! goes out. If the answer gets lost, or Lens ends in between, this looks for the mail among what
//! was sent before it does anything else; and if it cannot tell, it says so and leaves it at that.

use std::{
    path::Path,
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    time::Duration,
};

use rusqlite::{OptionalExtension as _, TransactionBehavior::Immediate};

use crate::{
    Error, Event, Hold as _, Result, Store, compose,
    drafts::{self, Upload, from_now, milliseconds, now, until},
    gmail::Gmail,
    message::Message,
    sync,
    writing::sent::{self, Wanted},
};

/// How long a mail can be taken back.
pub const UNDO_SEND: Duration = Duration::from_secs(10);

/// It can still be taken back.
const WAITING: &str = "waiting";
/// The request may have gone out.
const SENDING: &str = "sending";
/// Nobody knows, and looking did not help.
const UNCLEAR: &str = "unclear";

/// `send_at` is when the user wants a mail to go. `due` is when there is something to do about it,
/// which is later than that after a failure. `stumbles` counts those that say nothing about whether
/// it was sent.
pub(crate) const ADD_SEND_AT: &str = "
ALTER TABLE outbox ADD COLUMN send_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE outbox ADD COLUMN stumbles INTEGER NOT NULL DEFAULT 0;
PRAGMA user_version = 13;
";

/// How often Gmail may fail on one mail before the user hears about it. With the waits between,
/// that takes most of an hour.
const MOST_STUMBLES: i64 = 9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leaving {
    /// Until this time, and then until Gmail can be reached.
    Waiting(i64),
    Sending,
    /// It may have been sent or not.
    Unclear,
}

/// A mail that is on its way.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    pub draft: i64,
    pub to: String,
    pub subject: String,
    pub state: Leaving,
}

pub(crate) enum Nudge {
    /// Something was written, queued or thrown away.
    Look,
    /// Gmail can be reached, and there may be other drafts.
    Synced,
}

impl Store {
    /// Has a draft sent after `wait`. Until then it can be taken back.
    pub fn send_draft(&mut self, id: i64, wait: Duration) -> Result<()> {
        let draft = self.draft(id)?.ok_or_else(gone)?;
        compose::check(&draft)?;
        let change = self.db.transaction_with_behavior(Immediate)?;
        change.execute(
            "UPDATE drafts SET failure = NULL, is_open = 0 WHERE id = ?1",
            [id],
        )?;
        change.execute(
            "INSERT OR IGNORE INTO outbox (draft_id, due, send_at, state)
             VALUES (?1, ?2, ?2, 'waiting')",
            [id, from_now(wait)],
        )?;
        change.commit()?;
        Ok(())
    }

    /// Makes it a draft again. `false` if it is too late.
    pub fn take_back(&mut self, id: i64) -> Result<bool> {
        let sql = "DELETE FROM outbox WHERE draft_id = ?1 AND state = 'waiting'";
        Ok(self.db.execute(sql, [id])? > 0)
    }

    /// What is on its way, the first to go at the start.
    pub fn outbox(&self) -> Result<Vec<Outgoing>> {
        let mut query = self.db.prepare_cached(
            "SELECT o.draft_id, d.to_people, d.subject, o.state, o.due
             FROM outbox o JOIN drafts d ON d.id = o.draft_id
             WHERE d.account IN ('', coalesce((SELECT value FROM meta WHERE key = 'account'), ''))
             ORDER BY o.due, o.draft_id",
        )?;
        let rows = query.query_map([], |row| {
            let state: String = row.get(3)?;
            Ok(Outgoing {
                draft: row.get(0)?,
                to: row.get(1)?,
                subject: row.get(2)?,
                state: match state.as_str() {
                    WAITING => Leaving::Waiting(row.get(4)?),
                    SENDING => Leaving::Sending,
                    _ => Leaving::Unclear,
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Gives mail that waited while Lens was closed the full time again, now that the user can
    /// see it. Not what is to go later than that. To be called once, before the engine starts.
    pub fn wait_again(&self, wait: Duration) -> Result<()> {
        self.db.execute(
            "UPDATE outbox SET due = ?1 WHERE state = 'waiting' AND send_at < ?1",
            [from_now(wait)],
        )?;
        self.set_open_draft(None)
    }

    /// The user looked, and says whether a mail was sent. If not, it is a draft again.
    pub fn settle_unclear(&mut self, id: i64, was_sent: bool) -> Result<()> {
        let change = self.db.transaction_with_behavior(Immediate)?;
        let found = change.execute(
            "DELETE FROM outbox WHERE draft_id = ?1 AND state = 'unclear'",
            [id],
        )?;
        if found > 0 {
            match was_sent {
                true => drop(change.execute("DELETE FROM drafts WHERE id = ?1", [id])?),
                // The old one at Gmail is not to be touched any more. Not later than this, or the
                // next look at Gmail would delete the draft here because it is gone there.
                false => drafts::detach(&change, id)?,
            }
        }
        change.commit()?;
        Ok(())
    }

    /// Only one can have it, and it is on disk after this.
    fn claim(&self, id: i64) -> Result<bool> {
        let now = now();
        let claimed = self.db.execute(
            "UPDATE outbox SET state = 'sending', asked = ?2, tries = tries + 1
             WHERE draft_id = ?1 AND state = 'waiting' AND due <= ?2
             AND EXISTS (SELECT 1 FROM drafts WHERE id = ?1 AND seq = saved_seq
                 AND gmail_draft IS NOT NULL)",
            [id, now],
        )?;
        Ok(claimed == 1)
    }

    fn move_to(&self, id: i64, state: &str, due: i64) -> Result<()> {
        self.db.execute(
            "UPDATE outbox SET state = ?2, due = ?3 WHERE draft_id = ?1",
            rusqlite::params![id, state, due],
        )?;
        Ok(())
    }

    fn give_back(&mut self, id: i64, why: &str) -> Result<()> {
        let change = self.db.transaction_with_behavior(Immediate)?;
        change.execute("DELETE FROM outbox WHERE draft_id = ?1", [id])?;
        change.execute(
            "UPDATE drafts SET failure = ?2 WHERE id = ?1",
            rusqlite::params![id, why],
        )?;
        change.commit()?;
        Ok(())
    }

    /// Its draft is not at Gmail any more, so it is one that Gmail has never seen. All in one go:
    /// a mail that still waits without a trace of the old draft would go out again. `false`, and
    /// nothing changes, if the user has taken it back: then nobody would hear why, and sending it
    /// later has to find out again.
    fn give_back_as_new(&mut self, id: i64, why: &str) -> Result<bool> {
        let change = self.db.transaction_with_behavior(Immediate)?;
        let waited = change.execute(
            "DELETE FROM outbox WHERE draft_id = ?1 AND state = 'waiting'",
            [id],
        )?;
        if waited == 0 {
            return Ok(false);
        }
        drafts::detach(&change, id)?;
        change.execute(
            "UPDATE drafts SET failure = ?2 WHERE id = ?1",
            rusqlite::params![id, why],
        )?;
        change.commit()?;
        Ok(true)
    }

    /// Has `find_out` look for a mail that waits after `tries`. Not for one that the user has taken
    /// back and sent again since, perhaps with other words: that begins at 0.
    fn look_for(&self, id: i64, tries: i64) -> Result<()> {
        self.db.execute(
            "UPDATE outbox SET state = 'sending', due = ?3
             WHERE draft_id = ?1 AND state = 'waiting' AND tries = ?2",
            [id, tries, now()],
        )?;
        Ok(())
    }

    fn next_mail(&self) -> Result<Option<Next>> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT o.draft_id, o.state, o.due, o.tries, o.stumbles, o.asked
                 FROM outbox o JOIN drafts d ON d.id = o.draft_id
                 WHERE o.state != 'unclear'
                 AND d.account IN ('', coalesce((SELECT value FROM meta WHERE key = 'account'), ''))
                 ORDER BY o.due, o.draft_id LIMIT 1",
            )?
            .query_row([], |row| {
                Ok(Next {
                    id: row.get(0)?,
                    is_waiting: row.get::<_, String>(1)? == WAITING,
                    due: row.get(2)?,
                    tries: row.get(3)?,
                    stumbles: row.get(4)?,
                    asked: row.get(5)?,
                })
            })
            .optional()?)
    }
}

struct Next {
    id: i64,
    is_waiting: bool,
    due: i64,
    /// How often it was asked to send it.
    tries: i64,
    stumbles: i64,
    asked: i64,
}

fn gone() -> Error {
    Error::Other("This draft is gone".into())
}

/// What the user can do something about, without Gmail's word for it.
fn why(error: &Error) -> String {
    match error {
        Error::Gmail { message, .. } if message.contains("insufficientPermissions") => {
            "Sign in again so Lens can send".into()
        }
        Error::Gmail { status: 413, .. } => compose::TOO_LARGE.into(),
        Error::Gmail { message, .. } => {
            let message = message.split_once(": ").map_or(message.as_str(), |it| it.1);
            format!("Gmail did not take it: {message}")
        }
        error => error.to_string(),
    }
}

/// Gmail has read the request and will not do it, now or later.
fn is_refusal(error: &Error) -> bool {
    let refused = matches!(
        error,
        Error::Gmail {
            status: 400..=499,
            ..
        }
    );
    refused
        && !error.is_rate_limit()
        && !matches!(
            error,
            Error::Gmail {
                status: 401 | 408,
                ..
            }
        )
}

/// Gmail has an answer, but not a useful one. It may be about this mail or about all of them.
fn is_stumble(error: &Error) -> bool {
    matches!(error, Error::Gmail { .. })
}

pub(crate) struct Post<'a> {
    pub gmail: &'a Gmail,
    pub store: Store,
    /// Gmail's limits are for each minute, and so are most of its bad moments.
    pub minute: Duration,
    pub on_event: &'a dyn Fn(Event),
    /// Drafts may have changed elsewhere.
    look: bool,
    /// There may be mail without what answers need.
    learn: bool,
    /// Nobody asked yet for the addresses to send from.
    meet: bool,
}

/// Works until the other end of `nudges` is dropped. Holds `busy` while it talks to Gmail.
pub(crate) fn run(
    gmail: &Gmail,
    database: &Path,
    minute: Duration,
    on_event: &dyn Fn(Event),
    nudges: &Receiver<Nudge>,
    busy: &std::sync::Mutex<()>,
) {
    let Ok(store) = Store::open(database) else {
        return;
    };
    // Whatever happens to the power: what was about to be sent has to be known after it.
    let _ = store.db.pragma_update(None, "synchronous", "FULL");
    let _ = store.db.pragma_update(None, "fullfsync", true);
    let mut post = Post {
        gmail,
        store,
        minute,
        on_event,
        look: true,
        learn: true,
        meet: true,
    };
    // How long to leave Gmail alone after an error.
    let mut rest = None;
    loop {
        let (wait, failed) = match rest.take() {
            Some(rest) => (rest, true),
            None => {
                let _busy = busy.hold();
                match nudges.try_recv() {
                    Ok(Nudge::Synced) => post.look = true,
                    Err(TryRecvError::Disconnected) => return,
                    _ => {}
                }
                match post.work() {
                    Ok(wait) => (wait, false),
                    Err(Error::SignedOut) => return,
                    // Most likely offline. A sync that works, or a new mail, ends this early.
                    Err(_) => (minute / 6, true),
                }
            }
        };
        let began = std::time::Instant::now();
        match nudges.recv_timeout(wait) {
            Ok(first) => {
                let synced = std::iter::once(first)
                    .chain(nudges.try_iter())
                    .any(|nudge| matches!(nudge, Nudge::Synced));
                post.look |= synced;
                let news = post.store.next_mail().ok().flatten();
                let urgent = news.is_some_and(|next| next.is_waiting && next.due <= now() + 30_000);
                if failed && !synced && !urgent {
                    rest = Some(wait.saturating_sub(began.elapsed()));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Post<'_> {
    /// Does one thing that is due, and says how long there is nothing more to do.
    fn work(&mut self) -> Result<Duration> {
        // Whose they are is known from the first sync on, or from signing in.
        if self.meet
            && let Some(account) = self.store.account()?
        {
            self.meet = false;
            if let Ok(senders) = self.gmail.senders() {
                self.store.set_senders(&senders, &account)?;
            }
        }
        let mut next = now() + 60_000;
        let mut trouble = None;
        let mut stumble = None;
        if let Some(mail) = self.store.next_mail()? {
            if mail.due <= now() || !mail.is_waiting {
                let wait = match mail.is_waiting {
                    true => self.send(&mail)?,
                    false => self.find_out(&mail)?,
                };
                if wait.is_zero() {
                    return Ok(wait);
                }
                next = next.min(from_now(wait));
            } else {
                next = next.min(mail.due);
            }
        }
        if let Some((due, id)) = drafts::next_goodbye(&self.store)? {
            if due <= now() {
                drafts::say_goodbye(self.gmail, &self.store, id)?;
                return Ok(Duration::ZERO);
            }
            next = next.min(due);
        }
        let idle = milliseconds(self.minute / 15);
        for (due, id) in drafts::unsaved(&self.store, idle)? {
            if due > now() {
                next = next.min(due);
                break;
            }
            match self.upload(id, true) {
                // Said when the user sends it: now nobody may be looking.
                Ok(Upload::Sent) => drafts::set_refused(&self.store, id)?,
                Ok(_) => (self.on_event)(Event::DraftsChanged),
                // Sending it will say what is wrong. The others can go on.
                Err(error) if is_refusal(&error) => {
                    drafts::set_refused(&self.store, id)?;
                    trouble = Some(error);
                }
                // Neither can this one, perhaps, but the others.
                Err(error) if is_stumble(&error) => stumble = Some(error),
                Err(error) => return Err(error),
            }
        }
        if let Some(error) = stumble {
            return Err(error);
        }
        if self.look && trouble.is_none() && self.store.account()?.is_some() {
            if drafts::pull(self.gmail, &mut self.store)? {
                (self.on_event)(Event::DraftsChanged);
            }
            self.look = false;
            self.learn = true;
        }
        if self.learn {
            self.learn = drafts::learn_headers(self.gmail, &self.store)?;
            if self.learn {
                return Ok(Duration::ZERO);
            }
        }
        Ok(until(next))
    }

    /// Gmail makes a new message each time a draft is saved, so the old one goes here too. The next
    /// sync would say so, but until then the list would have a draft that is no longer there.
    fn upload(&mut self, id: i64, stays: bool) -> Result<Upload> {
        let before = self.store.place(id)?.and_then(|place| place.message);
        let result = drafts::upload(self.gmail, &mut self.store, id)?;
        let after = self.store.place(id)?.and_then(|place| place.message);
        if let (Some(before), Some(after)) = (before, after)
            && before != after
        {
            if stays && let Some(thread) = self.store.thread_of(&before)? {
                let _ = self.show(&after, &thread);
            }
            self.store.delete(&before)?;
        }
        Ok(result)
    }

    fn send(&mut self, mail: &Next) -> Result<Duration> {
        let id = mail.id;
        match self.upload(id, false) {
            Ok(Upload::Done) => {}
            Ok(Upload::Older) => return Ok(Duration::ZERO),
            Ok(Upload::Sent) => {
                return self.not_there(
                    id,
                    "It was already sent in Gmail. Send it again if it should go out once more",
                );
            }
            Ok(Upload::Gone) if mail.tries == 0 => {
                // Perhaps the user has sent it from another device.
                return self.not_there(
                    id,
                    "It was sent or deleted in Gmail. Send it again if it should go out",
                );
            }
            Ok(Upload::Gone) => {
                // The last try got through after all.
                self.store.look_for(id, mail.tries)?;
                return Ok(Duration::ZERO);
            }
            Err(error) if is_refusal(&error) => return self.returned(id, &why(&error)),
            Err(error) if is_stumble(&error) => return self.later(mail, &error),
            Err(error) => return Err(error),
        }
        if let Some(address) = self.wanted_elsewhere(id)? {
            let why = format!("The sender wants answers at {address}. Check who this goes to");
            return self.returned(id, &why);
        }
        let Some(draft) = self.store.place(id)?.and_then(|place| place.draft) else {
            return Ok(Duration::ZERO);
        };
        // From here on it may be out. Nothing between this and the request may fail quietly.
        if !self.store.claim(id)? {
            return Ok(Duration::ZERO);
        }
        (self.on_event)(Event::OutboxChanged);
        match self.gmail.send_draft(&draft) {
            Ok(sent) => self.done(id, &sent.id, &sent.thread_id),
            Err(error) if error.is_rate_limit() => self.later(mail, &error),
            Err(Error::SignedOut) => {
                // Without a login there was no request.
                self.store.move_to(id, WAITING, now())?;
                Err(Error::SignedOut)
            }
            // The draft was there a moment ago, so something happened to it.
            Err(Error::Gmail { status: 404, .. }) => self.find_out_soon(id),
            Err(error) if is_refusal(&error) => self.returned(id, &why(&error)),
            Err(_) => self.find_out_soon(id),
        }
    }

    /// Someone who could not be asked about when the answer was begun.
    fn wanted_elsewhere(&self, id: i64) -> Result<Option<String>> {
        let Some(draft) = self.store.draft(id)?.filter(|draft| draft.unsure_where) else {
            return Ok(None);
        };
        self.store
            .db
            .execute("UPDATE drafts SET unsure = 0 WHERE id = ?1", [id])?;
        let headers = self.store.place(id)?.and_then(|place| place.headers);
        let wanted = headers.map_or_default(|it| it.reply_to);
        let wanted = compose::read_people(&wanted).unwrap_or_default();
        let written = [&draft.to, &draft.cc, &draft.bcc]
            .into_iter()
            .flat_map(|list| compose::read_people(list).unwrap_or_default())
            .collect::<Vec<_>>();
        let missing = wanted.into_iter().find(|person| {
            let same = |it: &crate::Person| compose::is_same_address(&it.address, &person.address);
            !written.iter().any(same)
        });
        let account = self.store.account()?.unwrap_or_default();
        Ok(missing
            .filter(|person| !compose::is_own_address(&person.address, &account))
            .map(|person| person.address))
    }

    /// It was not sent, and may be later. Until then others can go.
    fn later(&mut self, mail: &Next, error: &Error) -> Result<Duration> {
        if mail.stumbles >= MOST_STUMBLES && !error.is_rate_limit() {
            return self.returned(mail.id, &why(error));
        }
        let wait = (self.minute / 6 * (1 << mail.stumbles.clamp(0, 6))).min(self.minute * 10);
        self.store.db.execute(
            "UPDATE outbox SET stumbles = stumbles + 1 WHERE draft_id = ?1",
            [mail.id],
        )?;
        self.store.move_to(mail.id, WAITING, from_now(wait))?;
        (self.on_event)(Event::OutboxChanged);
        Ok(Duration::ZERO)
    }

    fn find_out_soon(&mut self, id: i64) -> Result<Duration> {
        let wait = self.minute / 20;
        self.store.move_to(id, SENDING, from_now(wait))?;
        Ok(wait)
    }

    fn returned(&mut self, id: i64, why: &str) -> Result<Duration> {
        self.store.give_back(id, why)?;
        (self.on_event)(Event::NotSent {
            draft: id,
            why: why.into(),
        });
        Ok(Duration::ZERO)
    }

    fn not_there(&mut self, id: i64, why: &str) -> Result<Duration> {
        if self.store.give_back_as_new(id, why)? {
            (self.on_event)(Event::NotSent {
                draft: id,
                why: why.into(),
            });
        }
        Ok(Duration::ZERO)
    }

    fn done(&mut self, id: i64, message: &str, thread: &str) -> Result<Duration> {
        let place = self.store.place(id)?;
        let sql = "DELETE FROM drafts WHERE id = ?1";
        self.store.db.execute(sql, [id])?;
        // The draft is not a message any more. The next sync would say so too.
        if let Some(old) = place.and_then(|place| place.message) {
            let _ = self.store.delete(&old);
        }
        (self.on_event)(Event::Sent { draft: id });
        // Not worth failing for: the next sync brings it.
        let _ = self.show(message, thread);
        Ok(Duration::ZERO)
    }

    /// Puts what was sent into its conversation here.
    fn show(&mut self, message: &str, thread: &str) -> Result<()> {
        if !self.store.has_thread(thread)? {
            return Ok(());
        }
        let ids = [message.to_owned()];
        let account = self.store.account()?;
        let moment = self.gmail.moment();
        let sent = self.gmail.summaries(&ids)?;
        let is_fresh = || self.gmail.moment() == moment;
        let account = account.as_deref();
        if !sync::save_if(self.gmail, &mut self.store, &sent, account, &is_fresh)? {
            return Ok(());
        }
        self.store.save_contents(&self.gmail.contents(&ids)?)?;
        (self.on_event)(Event::MailChanged);
        Ok(())
    }

    /// Nobody heard what became of a mail. Looks for it, for as long as it may still be under way.
    fn find_out(&mut self, mail: &Next) -> Result<Duration> {
        if mail.due > now() {
            return Ok(until(mail.due));
        }
        let Some(place) = self.store.place(mail.id)? else {
            return Ok(Duration::ZERO);
        };
        if let Some(sent) = self.find_sent(mail)? {
            return self.done(mail.id, &sent.id, &sent.thread_id);
        }
        let quiet = milliseconds(self.minute) * 2;
        // Or the clock was changed.
        let is_quiet = now() - mail.asked > quiet || mail.asked > now();
        let wait = self.minute / 6;
        if !is_quiet {
            self.store.move_to(mail.id, SENDING, from_now(wait))?;
            return Ok(wait);
        }
        let draft = place.draft.unwrap_or_default();
        if self.gmail.draft(&draft)?.is_some() {
            // Gmail deletes what it sends, so it has not.
            self.store.move_to(mail.id, WAITING, now())?;
        } else if let Some(sent) = self.find_sent(mail)? {
            // Between the two questions.
            return self.done(mail.id, &sent.id, &sent.thread_id);
        } else {
            self.store.move_to(mail.id, UNCLEAR, now())?;
            (self.on_event)(Event::Unclear { draft: mail.id });
        }
        Ok(Duration::ZERO)
    }

    fn find_sent(&self, mail: &Next) -> Result<Option<Message>> {
        let Some((place, draft)) = self.store.place(mail.id)?.zip(self.store.draft(mail.id)?)
        else {
            return Ok(None);
        };
        let wanted = Wanted {
            draft: &draft,
            name: place.message_id.as_deref().unwrap_or_default(),
            thread: place.thread.as_deref(),
            since: mail.asked,
        };
        sent::find(self.gmail, &wanted, || {
            let draft = place.draft.as_deref().unwrap_or_default();
            Ok(self.gmail.draft(draft)?.is_none())
        })
    }
}

/// Saves every draft at Gmail, because the ones here are about to be deleted.
pub(crate) fn save_all(gmail: &Gmail, store: &mut Store) -> Result<()> {
    let mut result = Ok(());
    for (_, id) in drafts::unsaved(store, 0)? {
        result = result.and(drafts::upload(gmail, store, id).map(drop));
    }
    result
}
