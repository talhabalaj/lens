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
    Error, Event, Result, Store,
    compose::{self, message_ids},
    drafts::{self, Upload, now},
    gmail::Gmail,
    message::Message,
    sync,
};

/// How long a mail can be taken back.
pub const UNDO_SEND: Duration = Duration::from_secs(10);

/// It can still be taken back.
const WAITING: &str = "waiting";
/// The request may have gone out.
const SENDING: &str = "sending";
/// Nobody knows, and looking did not help.
const UNCLEAR: &str = "unclear";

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
            "INSERT OR IGNORE INTO outbox (draft_id, due, state) VALUES (?1, ?2, 'waiting')",
            [id, now() + wait.as_millis() as i64],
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
    /// see it. To be called once, before the engine starts.
    pub fn wait_again(&self, wait: Duration) -> Result<()> {
        self.db.execute(
            "UPDATE outbox SET due = ?1 WHERE state = 'waiting'",
            [now() + wait.as_millis() as i64],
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
        if found > 0 && was_sent {
            change.execute("DELETE FROM drafts WHERE id = ?1", [id])?;
        }
        change.commit()?;
        if found > 0 && !was_sent {
            // The old one at Gmail is not to be touched any more.
            self.detach_draft(id)?;
        }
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

    fn next_mail(&self) -> Result<Option<Next>> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT o.draft_id, o.state, o.due, o.tries, o.asked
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
                    asked: row.get(4)?,
                })
            })
            .optional()?)
    }
}

struct Next {
    id: i64,
    is_waiting: bool,
    due: i64,
    tries: i64,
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
    };
    if let Ok(senders) = gmail.senders() {
        let _ = post.store.set_senders(&senders);
    }
    // How long to leave Gmail alone after an error.
    let mut rest = None;
    loop {
        let (wait, failed) = match rest.take() {
            Some(rest) => (rest, true),
            None => {
                let _busy = busy.lock().unwrap();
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
        let mut next = now() + 60_000;
        let mut trouble = None;
        if let Some(mail) = self.store.next_mail()? {
            if mail.due <= now() || !mail.is_waiting {
                let wait = match mail.is_waiting {
                    true => self.send(&mail)?,
                    false => self.find_out(&mail)?,
                };
                if wait.is_zero() {
                    return Ok(wait);
                }
                next = next.min(now() + wait.as_millis() as i64);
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
        let idle = (self.minute / 15).as_millis() as i64;
        for (due, id) in drafts::unsaved(&self.store, idle)? {
            if due > now() {
                next = next.min(due);
                break;
            }
            match self.upload(id, true) {
                Ok(_) => (self.on_event)(Event::DraftsChanged),
                // Sending it will say what is wrong. The others can go on.
                Err(error) if is_refusal(&error) => {
                    drafts::set_refused(&self.store, id)?;
                    trouble = Some(error);
                }
                Err(error) => return Err(error),
            }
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
        Ok(Duration::from_millis((next - now()).max(0) as u64))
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
            Ok(Upload::Gone) if mail.tries == 0 => {
                // Perhaps the user has sent it from another device.
                self.store.detach_draft(id)?;
                return self.returned(
                    id,
                    "It was sent or deleted in Gmail. Send it again if it should go out",
                );
            }
            Ok(Upload::Gone) => {
                // The last try got through after all.
                self.store.move_to(id, SENDING, now())?;
                return Ok(Duration::ZERO);
            }
            Err(error) if is_refusal(&error) => return self.returned(id, &why(&error)),
            Err(error) if error.is_rate_limit() => return self.later(mail),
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
            Err(error) if error.is_rate_limit() => self.later(mail),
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
        let wanted = headers.map(|it| it.reply_to).unwrap_or_default();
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
            .filter(|person| !compose::is_same_address(&person.address, &account))
            .map(|person| person.address))
    }

    fn later(&mut self, mail: &Next) -> Result<Duration> {
        let wait =
            (self.minute / 6 * 2u32.pow(mail.tries.clamp(0, 6) as u32)).min(self.minute * 10);
        self.store
            .move_to(mail.id, WAITING, now() + wait.as_millis() as i64)?;
        (self.on_event)(Event::OutboxChanged);
        Ok(Duration::ZERO)
    }

    fn find_out_soon(&mut self, id: i64) -> Result<Duration> {
        let wait = self.minute / 20;
        self.store
            .move_to(id, SENDING, now() + wait.as_millis() as i64)?;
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
        let changes = self.gmail.changes_sent();
        let sent = self.gmail.summaries(&ids)?;
        let is_fresh = || self.gmail.changes_sent() == changes;
        if !sync::save_if(self.gmail, &mut self.store, &sent, &is_fresh)? {
            return Ok(());
        }
        self.store.save_contents(&self.gmail.contents(&ids)?)?;
        (self.on_event)(Event::MailChanged);
        Ok(())
    }

    /// Nobody heard what became of a mail. Looks for it, for as long as it may still be under way.
    fn find_out(&mut self, mail: &Next) -> Result<Duration> {
        if mail.due > now() {
            return Ok(Duration::from_millis((mail.due - now()) as u64));
        }
        let Some(place) = self.store.place(mail.id)? else {
            return Ok(Duration::ZERO);
        };
        if let Some(sent) = self.find_sent(mail)? {
            return self.done(mail.id, &sent.id, &sent.thread_id);
        }
        let quiet = self.minute.as_millis() as i64 * 2;
        // Or the clock was changed.
        let is_quiet = now() - mail.asked > quiet || mail.asked > now();
        let wait = self.minute / 6;
        if !is_quiet {
            self.store
                .move_to(mail.id, SENDING, now() + wait.as_millis() as i64)?;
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

    /// By the id that this gave it. In case Gmail gave it another one, also by what it says, in
    /// the conversation where it would be.
    fn find_sent(&self, mail: &Next) -> Result<Option<Message>> {
        let Some((place, draft)) = self.store.place(mail.id)?.zip(self.store.draft(mail.id)?)
        else {
            return Ok(None);
        };
        let id = place.message_id.unwrap_or_default();
        let (matches, _) = self.gmail.search(&format!("rfc822msgid:{id}"), 10)?;
        let ids: Vec<_> = matches.into_iter().map(|(id, _)| id).collect();
        let mut found = self.gmail.summaries(&ids)?;
        found.extend(self.gmail.threads(place.thread.as_slice())?);
        let people = |list: &str| {
            let people = compose::read_people(list).unwrap_or_default().into_iter();
            let mut people: Vec<_> = people.map(|it| it.address.to_lowercase()).collect();
            people.sort();
            people
        };
        let (to, cc) = (people(&draft.to), people(&draft.cc));
        let addresses = |people: &[crate::Person]| {
            let mut people: Vec<_> = people.iter().map(|it| it.address.to_lowercase()).collect();
            people.sort();
            people
        };
        let name = format!("<{id}>");
        let has = |message: &Message, label: &str| message.labels.iter().any(|it| it == label);
        Ok(found.into_iter().find(|message| {
            let same_id = message_ids(&message.headers.id).contains(&name)
                || message_ids(&message.original_id).contains(&name);
            let subject = message.subject.trim();
            let same_text = message.date >= mail.asked - 60_000
                && subject.trim_start_matches("(no subject)") == draft.subject.trim()
                && addresses(&message.recipients.to) == to
                && addresses(&message.recipients.cc) == cc;
            has(message, "SENT") && !has(message, "DRAFT") && (same_id || same_text)
        }))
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
