//! Mail that is being written. It is saved here at once and at Gmail now and then, so that other
//! devices have it too. Text is never thrown away to solve a conflict: if a draft was changed in
//! two places, there are two drafts after that.

use rusqlite::{Connection, OptionalExtension as _, Row, TransactionBehavior::Immediate, params};
use std::time::Duration;

use crate::{
    Error, Result, Store,
    compose::{
        self, Draft, DraftFile, Envelope, Headers, Kind, Original, Sender, TOO_LARGE, file_kind,
        is_same_address,
    },
    gmail::{Gmail, GmailDraft},
    message::{Person, Source},
    writing::sent::{self, Wanted},
};

/// `seq` counts the changes, `saved_seq` is the last one that Gmail has, and `tried_seq` the last
/// one that it was sent, perhaps without an answer. `headers` ties an answer to its message, and
/// is empty until that is known. A draft with `gone_at` was thrown away, and is kept until then in
/// case that was a mistake, and until Gmail has heard.
pub(crate) const ADD_WRITING: &str = "
CREATE TABLE drafts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    kind TEXT NOT NULL,
    thread_id TEXT,
    answers TEXT,
    sender TEXT,
    to_people TEXT NOT NULL,
    cc_people TEXT NOT NULL,
    bcc_people TEXT NOT NULL,
    subject TEXT NOT NULL,
    body TEXT NOT NULL,
    headers TEXT,
    unsure INTEGER NOT NULL DEFAULT 0,
    failure TEXT,
    edited INTEGER NOT NULL,
    is_open INTEGER NOT NULL DEFAULT 0,
    gone_at INTEGER,
    token TEXT NOT NULL,
    message_id TEXT,
    seq INTEGER NOT NULL DEFAULT 1,
    saved_seq INTEGER NOT NULL DEFAULT 0,
    tried_seq INTEGER NOT NULL DEFAULT 0,
    refused_seq INTEGER NOT NULL DEFAULT 0,
    gmail_draft TEXT,
    gmail_message TEXT,
    gmail_thread TEXT,
    formatted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX drafts_by_thread ON drafts (thread_id);
CREATE TABLE draft_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    draft_id INTEGER NOT NULL REFERENCES drafts (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    size INTEGER NOT NULL,
    bytes BLOB,
    message_id TEXT,
    part TEXT
);
CREATE INDEX draft_files_by_draft ON draft_files (draft_id);
CREATE TABLE outbox (
    draft_id INTEGER PRIMARY KEY REFERENCES drafts (id) ON DELETE CASCADE,
    due INTEGER NOT NULL,
    state TEXT NOT NULL,
    tries INTEGER NOT NULL DEFAULT 0,
    asked INTEGER NOT NULL DEFAULT 0
);
ALTER TABLE messages ADD COLUMN headers TEXT;
";

const SENDERS: &str = "senders";
/// How long a draft that was thrown away can be brought back, in milliseconds.
const REGRET: i64 = 15_000;

/// What a list shows of a draft.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftNote {
    pub id: i64,
    pub thread_id: Option<String>,
    /// The conversation Gmail lists it under, once it is saved there.
    pub listed_in: Option<String>,
    pub to: String,
    pub subject: String,
    /// The start of the text.
    pub start: String,
    pub edited: i64,
    pub failure: Option<String>,
    /// It is on its way, and cannot be changed now.
    pub leaving: bool,
}

/// What is known about a draft beside its text.
pub(crate) struct Place {
    pub seq: i64,
    pub saved: i64,
    pub tried: i64,
    pub token: String,
    pub message_id: Option<String>,
    pub draft: Option<String>,
    pub message: Option<String>,
    pub thread: Option<String>,
    pub headers: Option<Headers>,
}

pub(crate) fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

pub(crate) fn milliseconds(time: Duration) -> i64 {
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

pub(crate) fn from_now(wait: Duration) -> i64 {
    now().saturating_add(milliseconds(wait))
}

/// Nothing if it is over.
pub(crate) fn until(then: i64) -> Duration {
    Duration::from_millis(u64::try_from(then - now()).unwrap_or_default())
}

/// Drafts of another mailbox stay out of sight until it is back.
const MINE: &str =
    "d.account IN ('', coalesce((SELECT value FROM meta WHERE key = 'account'), ''))";

impl Store {
    /// The addresses to send from, with their signatures.
    pub fn senders(&self) -> Result<Vec<Sender>> {
        let known = self.meta(SENDERS)?;
        Ok(known
            .and_then(|known| serde_json::from_str(&known).ok())
            .unwrap_or_default())
    }

    /// Unless this is not the mailbox of that account any more.
    pub(crate) fn set_senders(&self, senders: &[Sender], account: &str) -> Result<()> {
        let senders = serde_json::to_string(senders).expect("plain data");
        self.at_once(
            || match crate::store::is_mailbox_of(&self.db, Some(account))? {
                true => self.set_meta(SENDERS, &senders),
                false => Ok(()),
            },
        )
    }

    /// A message with all that is needed to answer it.
    pub fn original(&self, id: &str) -> Result<Option<Original>> {
        let found = self
            .db
            .prepare_cached(
                "SELECT m.thread_id, m.sender, m.address, m.date, m.subject, m.headers, b.html, b.text
                 FROM messages m LEFT JOIN bodies b ON b.message_id = m.id WHERE m.id = ?1",
            )?
            .query_row([id], |row| {
                Ok(Original {
                    id: id.into(),
                    thread_id: row.get(0)?,
                    from: Person { name: row.get(1)?, address: row.get(2)? },
                    date: row.get(3)?,
                    subject: row.get(4)?,
                    headers: read_headers(row, 5)?,
                    html: row.get(6)?,
                    text: row.get(7)?,
                    ..Original::default()
                })
            })
            .optional()?;
        let Some(mut original) = found else {
            return Ok(None);
        };
        (original.recipients, original.files) = self.details(id)?;
        Ok(Some(original))
    }

    /// Keeps a draft. If it was changed elsewhere since it was read, this becomes another one.
    pub fn save_draft(&mut self, draft: &mut Draft) -> Result<()> {
        let change = self.db.transaction_with_behavior(Immediate)?;
        let known: Option<(i64, bool)> = change
            .query_row(
                "SELECT seq, formatted FROM drafts WHERE id = ?1 AND gone_at IS NULL
                 AND id NOT IN (SELECT draft_id FROM outbox)",
                [draft.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let same = known.filter(|(seq, _)| *seq == draft.seq);
        let edited = now();
        let before = draft.id;
        let id = match same {
            Some((_, formatted)) => {
                let id = draft.id.expect("it was found");
                change.execute("UPDATE drafts SET seq = seq + 1 WHERE id = ?1", [id])?;
                if formatted {
                    // This has only the words of it. The one at Gmail stays as it is.
                    detach(&change, id)?;
                }
                id
            }
            None => {
                change.execute(
                    "INSERT INTO drafts (account, kind, to_people, cc_people, bcc_people, subject,
                         body, edited, token)
                     VALUES (coalesce((SELECT value FROM meta WHERE key = 'account'), ''),
                         '', '', '', '', '', '', 0, ?1)",
                    [compose::random()],
                )?;
                change.last_insert_rowid()
            }
        };
        change.execute(
            "UPDATE drafts SET kind = ?2, thread_id = ?3, answers = ?4, sender = ?5,
                 to_people = ?6, cc_people = ?7, bcc_people = ?8, subject = ?9, body = ?10,
                 unsure = ?11, failure = ?12, edited = ?13,
                 headers = coalesce(headers, (SELECT headers FROM drafts WHERE id = ?14),
                     (SELECT headers FROM messages WHERE id = ?4))
             WHERE id = ?1",
            params![
                id,
                draft.kind.name(),
                draft.thread_id,
                draft.answers,
                draft.from,
                draft.to,
                draft.cc,
                draft.bcc,
                draft.subject,
                draft.body,
                draft.unsure_where,
                draft.failure,
                edited,
                before,
            ],
        )?;
        let mut files = draft.files.clone();
        if same.is_some() {
            let kept: Vec<_> = files.iter().map(|file| file.id).collect();
            change.execute(
                "DELETE FROM draft_files WHERE draft_id = ?1
                 AND id NOT IN (SELECT value FROM json_each(?2))",
                params![id, serde_json::to_string(&kept).expect("plain data")],
            )?;
        }
        for file in &mut files {
            if file.id == 0 {
                let (message, part) = file.source.clone().unzip();
                change.execute(
                    "INSERT INTO draft_files (draft_id, name, kind, size, message_id, part)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, file.name, file.kind, file.bytes as i64, message, part],
                )?;
            } else if same.is_none() {
                change.execute(
                    "INSERT INTO draft_files (draft_id, name, kind, size, bytes, message_id, part)
                     SELECT ?1, name, kind, size, bytes, message_id, part
                     FROM draft_files WHERE id = ?2",
                    [id, file.id],
                )?;
            } else {
                continue;
            }
            file.id = change.last_insert_rowid();
        }
        draft.seq = change.query_row("SELECT seq FROM drafts WHERE id = ?1", [id], |r| r.get(0))?;
        change.commit()?;
        draft.id = Some(id);
        draft.edited = edited;
        draft.files = files;
        Ok(())
    }

    /// Adds a copy of a file, so that it does not matter what happens to the file after this.
    pub fn attach(&mut self, draft: &mut Draft, name: &str, bytes: &[u8]) -> Result<()> {
        let all: u64 = draft.files.iter().map(|file| file.bytes).sum();
        if all + bytes.len() as u64 > compose::MOST_BYTES {
            return Err(Error::Other(TOO_LARGE.into()));
        }
        self.save_draft(draft)?;
        let (name, kind) = (crate::files::safe_name(name), file_kind("", name));
        self.db.execute(
            "INSERT INTO draft_files (draft_id, name, kind, size, bytes) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![draft.id, name, kind, bytes.len() as i64, bytes],
        )?;
        draft.files.push(DraftFile {
            id: self.db.last_insert_rowid(),
            name,
            kind,
            bytes: bytes.len() as u64,
            source: None,
        });
        Ok(())
    }

    pub fn draft(&self, id: i64) -> Result<Option<Draft>> {
        let found = self
            .db
            .prepare_cached(
                "SELECT kind, thread_id, answers, sender, to_people, cc_people, bcc_people, subject,
                        body, failure, edited, unsure, seq
                 FROM drafts WHERE id = ?1 AND gone_at IS NULL",
            )?
            .query_row([id], |row| {
                Ok(Draft {
                    id: Some(id),
                    kind: Kind::named(&row.get::<_, String>(0)?),
                    thread_id: row.get(1)?,
                    answers: row.get(2)?,
                    from: row.get(3)?,
                    to: row.get(4)?,
                    cc: row.get(5)?,
                    bcc: row.get(6)?,
                    subject: row.get(7)?,
                    body: row.get(8)?,
                    failure: row.get(9)?,
                    edited: row.get(10)?,
                    unsure_where: row.get(11)?,
                    seq: row.get(12)?,
                    files: vec![],
                })
            })
            .optional()?;
        let Some(mut draft) = found else {
            return Ok(None);
        };
        let mut query = self.db.prepare_cached(
            "SELECT id, name, kind, size, message_id, part FROM draft_files
             WHERE draft_id = ?1 ORDER BY id",
        )?;
        let files = query.query_map([id], |row| {
            Ok(DraftFile {
                id: row.get(0)?,
                name: row.get(1)?,
                kind: row.get(2)?,
                bytes: u64::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
                source: row.get::<_, Option<String>>(4)?.zip(row.get(5)?),
            })
        })?;
        draft.files = files.collect::<rusqlite::Result<_>>()?;
        Ok(Some(draft))
    }

    /// All drafts, the last changed first, with those that wait to be sent.
    pub fn drafts(&self) -> Result<Vec<DraftNote>> {
        let mut query = self.db.prepare_cached(&format!(
            "SELECT d.id, d.thread_id, d.to_people, d.subject, substr(d.body, 1, 300), d.edited,
                    d.failure, o.draft_id IS NOT NULL, d.gmail_thread
             FROM drafts d LEFT JOIN outbox o ON o.draft_id = d.id
             WHERE d.gone_at IS NULL AND {MINE} ORDER BY d.edited DESC, d.id DESC"
        ))?;
        let found = query.query_map([], |row| {
            let body: String = row.get(4)?;
            // Neither the signature nor the quoted message is what the user wrote.
            let own = body.split("\n-- \n").next().unwrap_or_default();
            let own = own.lines().take_while(|line| {
                let introduces = line.starts_with("On ") && line.ends_with("wrote:");
                !(introduces || line.starts_with('>') || line.starts_with("----------"))
            });
            let own = own.flat_map(str::split_whitespace).collect::<Vec<_>>();
            Ok(DraftNote {
                id: row.get(0)?,
                thread_id: row.get(1)?,
                to: row.get(2)?,
                subject: row.get(3)?,
                start: own.join(" "),
                edited: row.get(5)?,
                failure: row.get(6)?,
                leaving: row.get(7)?,
                listed_in: row.get(8)?,
            })
        })?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }

    /// Says which draft is in the editor, so that nothing else replaces it meanwhile.
    pub fn set_open_draft(&self, id: Option<i64>) -> Result<()> {
        self.db.execute(
            "UPDATE drafts SET is_open = (id IS ?1) WHERE is_open != (id IS ?1)",
            [id],
        )?;
        Ok(())
    }

    /// Reads a draft for the editor. It counts as open from before that, or what a phone wrote could take
    /// the place of the text that the editor is about to show.
    pub fn open_draft(&self, id: i64) -> Result<Option<Draft>> {
        self.set_open_draft(Some(id))?;
        self.draft(id)
    }

    /// Throws a draft away, for good after a while.
    pub fn discard(&self, id: i64) -> Result<()> {
        self.db.execute(
            "UPDATE drafts SET gone_at = ?2, is_open = 0
             WHERE id = ?1 AND id NOT IN (SELECT draft_id FROM outbox)",
            [id, now() + REGRET],
        )?;
        Ok(())
    }

    /// `false` if it is too late.
    pub fn bring_back(&self, id: i64) -> Result<bool> {
        let found = self
            .db
            .execute("UPDATE drafts SET gone_at = NULL WHERE id = ?1", [id])?;
        Ok(found > 0)
    }

    /// Whether there is writing that would be lost without this Mac.
    pub fn has_unsaved_drafts(&self) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM drafts WHERE gone_at IS NULL AND seq != saved_seq)
                 OR EXISTS (SELECT 1 FROM outbox)",
            [],
            |row| row.get(0),
        )?)
    }

    /// People from the mail that is here, the ones to suggest first at the start: those that the
    /// user wrote to, and then those that wrote.
    pub fn people(&self) -> Result<Vec<Person>> {
        #[derive(Default)]
        struct Known {
            person: Person,
            /// The person's own idea of the name, and not that of someone who wrote to them.
            is_own: bool,
            weight: i64,
            date: i64,
        }
        let mut found: std::collections::HashMap<String, Known> = Default::default();
        let mut add = |person: Person, weight: i64, date: i64, is_own: bool| {
            if !person.address.contains('@') {
                return;
            }
            let known = found.entry(person.address.to_lowercase()).or_default();
            known.weight += weight;
            known.date = known.date.max(date);
            let is_named = !person.name.is_empty() && person.name != person.address;
            if known.person.address.is_empty() || is_named && (is_own || !known.is_own) {
                known.is_own = is_own && is_named;
                known.person = person;
            }
        };
        let mut query = self.db.prepare_cached(
            "SELECT m.sender, m.address, m.recipients, m.date,
                    EXISTS (SELECT 1 FROM message_labels l
                            WHERE l.message_id = m.id AND l.label_id = 'SENT')
             FROM messages m WHERE NOT EXISTS (
                 SELECT 1 FROM message_labels l WHERE l.message_id = m.id
                 AND l.label_id IN ('DRAFT', 'SPAM', 'TRASH'))
             ORDER BY m.date",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let (date, sent) = (row.get(3)?, row.get(4)?);
            let recipients: String = row.get(2)?;
            let recipients: crate::Recipients =
                serde_json::from_str(&recipients).unwrap_or_default();
            for person in recipients.to.into_iter().chain(recipients.cc) {
                add(person, if sent { 100 } else { 1 }, date, false);
            }
            add(
                Person {
                    name: row.get(0)?,
                    address: row.get(1)?,
                },
                2,
                date,
                true,
            );
        }
        let mut found: Vec<_> = found.into_values().collect();
        // Nobody reads those.
        let is_machine = |person: &Person| {
            let address = person.address.to_lowercase().replace(['-', '_', '.'], "");
            address.starts_with("noreply") || address.starts_with("donotreply")
        };
        found.sort_by_key(|known| {
            let often = known.weight.min(1000) / 100;
            let person = &known.person;
            (
                is_machine(person),
                -often,
                -known.date,
                person.address.clone(),
            )
        });
        Ok(found.into_iter().map(|known| known.person).collect())
    }

    pub(crate) fn clear_drafts(&mut self) -> Result<()> {
        let change = self.db.transaction_with_behavior(Immediate)?;
        change.execute_batch("DELETE FROM outbox; DELETE FROM drafts;")?;
        change.commit()?;
        Ok(())
    }

    pub(crate) fn place(&self, id: i64) -> Result<Option<Place>> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT seq, saved_seq, tried_seq, token, message_id, gmail_draft, gmail_message,
                        gmail_thread, headers
                 FROM drafts WHERE id = ?1",
            )?
            .query_row([id], |row| {
                Ok(Place {
                    seq: row.get(0)?,
                    saved: row.get(1)?,
                    tried: row.get(2)?,
                    token: row.get(3)?,
                    message_id: row.get(4)?,
                    draft: row.get(5)?,
                    message: row.get(6)?,
                    thread: row.get(7)?,
                    headers: read_headers(row, 8)?,
                })
            })
            .optional()?)
    }

    /// Makes the next save a new draft at Gmail, and leaves the old one there alone.
    fn detach_draft(&self, id: i64) -> Result<()> {
        Ok(detach(&self.db, id)?)
    }

    /// Messages of conversations in the inbox that were stored without what an answer needs.
    fn without_headers(&self, limit: usize) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.id FROM messages m WHERE m.headers IS NULL AND m.stale = 0
             AND m.thread_id IN (
                 SELECT t.thread_id FROM messages t JOIN message_labels l
                 ON l.message_id = t.id AND l.label_id = 'INBOX')
             ORDER BY m.date DESC LIMIT ?1",
        )?;
        let ids = query.query_map([limit as i64], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    fn set_headers(&self, id: &str, headers: &Headers) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET headers = ?2 WHERE id = ?1",
            [id, &write_headers(headers)],
        )?;
        Ok(())
    }
}

pub(crate) fn write_headers(headers: &Headers) -> String {
    serde_json::json!([headers.id, headers.references, headers.reply_to]).to_string()
}

fn read_headers(row: &Row, ix: usize) -> rusqlite::Result<Option<Headers>> {
    let text: Option<String> = row.get(ix)?;
    let parts = text.and_then(|text| serde_json::from_str::<[String; 3]>(&text).ok());
    Ok(parts.map(|[id, references, reply_to]| Headers {
        id,
        references,
        reply_to,
    }))
}

pub(crate) fn detach(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE drafts SET gmail_draft = NULL, gmail_message = NULL, gmail_thread = NULL,
             message_id = NULL, saved_seq = 0, tried_seq = 0, refused_seq = 0, formatted = 0,
             token = ?2
         WHERE id = ?1",
        params![id, compose::random()],
    )?;
    Ok(())
}

// With Gmail. All of this runs on the one thread that also sends, so nothing overlaps.

/// What an upload came to.
#[derive(PartialEq)]
pub(crate) enum Upload {
    Done,
    /// The user has written on meanwhile.
    Older,
    /// It was there and is not any more: deleted, or sent from elsewhere.
    Gone,
    /// The answer to the last try got lost, and what Gmail got has been sent from elsewhere since.
    Sent,
}

/// Names the version of a draft that Gmail is given, to find it again if the answer gets lost.
fn message_id(store: &Store, token: &str, seq: i64) -> Result<String> {
    let account = store.account()?.unwrap_or_default();
    let domain = account.rsplit_once('@').map(|(_, domain)| domain);
    let is_plain = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
    let domain = domain.filter(|domain| !domain.is_empty() && domain.chars().all(is_plain));
    Ok(format!(
        "{token}.{seq}@{}",
        domain.unwrap_or("lens.invalid")
    ))
}

/// Gives Gmail the draft as it is now.
pub(crate) fn upload(gmail: &Gmail, store: &mut Store, id: i64) -> Result<Upload> {
    let (Some(draft), Some(mut place)) = (store.draft(id)?, store.place(id)?) else {
        return Ok(Upload::Gone);
    };
    if place.draft.is_none() && place.tried > 0 {
        // The answer to the last try got lost, but the draft may be there.
        let tried = message_id(store, &place.token, place.tried)?;
        if let Some(found) = gmail.find_draft(&tried)? {
            saved(store, id, place.tried, &tried, &found)?;
            place = store.place(id)?.ok_or_else(changed)?;
        } else if is_sent(gmail, store, &draft, &place)? {
            return Ok(Upload::Sent);
        }
    } else if let Some(known) = &place.draft {
        match gmail.draft(known)? {
            None if place.saved == place.seq => return Ok(Upload::Gone),
            None if is_sent(gmail, store, &draft, &place)? => return Ok(Upload::Sent),
            // What was written here since should not go with it.
            None => {
                store.detach_draft(id)?;
                place = store.place(id)?.ok_or_else(changed)?;
            }
            Some(there) if Some(&there.message.id) != place.message.as_ref() => {
                let tried = message_id(store, &place.token, place.tried)?;
                let headers = gmail.summaries(std::slice::from_ref(&there.message.id))?;
                let ours = headers
                    .first()
                    .is_some_and(|it| it.headers.id.trim_matches(['<', '>']) == tried);
                if ours {
                    saved(store, id, place.tried, &tried, &there)?;
                } else {
                    store.detach_draft(id)?;
                }
                place = store.place(id)?.ok_or_else(changed)?;
            }
            Some(_) => {}
        }
    }
    if place.saved == place.seq {
        return Ok(Upload::Done);
    }

    let headers = match (&place.headers, &draft.answers) {
        (Some(headers), _) => headers.clone(),
        (None, None) => Headers::default(),
        (None, Some(answers)) => {
            let found = gmail.summaries(std::slice::from_ref(answers))?;
            let headers = found.into_iter().next().map(|it| it.headers);
            let headers = headers.unwrap_or_default();
            store.db.execute(
                "UPDATE drafts SET headers = ?2 WHERE id = ?1",
                params![id, write_headers(&headers)],
            )?;
            headers
        }
    };
    let senders = store.senders()?;
    let sender = match &draft.from {
        Some(from) => senders.iter().find(|it| is_same_address(&it.address, from)),
        // Gmail knows the user's own name better if there is none here.
        None => senders.iter().find(|it| it.usual && !it.name.is_empty()),
    };
    let mut files = vec![];
    for file in &draft.files {
        files.push((file.clone(), file_bytes(gmail, store, file)?));
    }
    let name = message_id(store, &place.token, draft.seq)?;
    let message = compose::build(
        &draft,
        &Envelope {
            sender: sender.map(|it| Person {
                name: it.name.clone(),
                address: it.address.clone(),
            }),
            message_id: name.clone(),
            in_reply_to: headers.id,
            references: headers.references,
        },
        &files,
    );
    // Before the request, or a crash would leave a second draft.
    store.db.execute(
        "UPDATE drafts SET tried_seq = ?2 WHERE id = ?1",
        [id, draft.seq],
    )?;
    let thread = draft.thread_id.as_deref();
    let there = match gmail.save_draft(place.draft.as_deref(), thread, &message) {
        // The conversation was deleted, but that is no reason to lose the answer.
        Err(Error::Gmail {
            status: 400 | 404, ..
        }) if place.draft.is_none() && thread.is_some() => gmail.save_draft(None, None, &message),
        result => result,
    }?;
    saved(store, id, draft.seq, &name, &there)?;
    let place = store.place(id)?;
    Ok(match place.is_some_and(|place| place.seq == draft.seq) {
        true => Upload::Done,
        false => Upload::Older,
    })
}

/// Whether the draft as it is now went out from elsewhere. That can only be if Gmail was given it,
/// and is asked when the draft is not there. Without this it would be saved and sent again.
fn is_sent(gmail: &Gmail, store: &Store, draft: &Draft, place: &Place) -> Result<bool> {
    if place.tried != place.seq || draft.seq != place.seq {
        return Ok(false);
    }
    let wanted = Wanted {
        draft,
        name: &message_id(store, &place.token, place.tried)?,
        thread: place.thread.as_deref(),
        since: draft.edited,
    };
    Ok(sent::find(gmail, &wanted, || Ok(true))?.is_some())
}

fn changed() -> Error {
    Error::Other("The draft is gone".into())
}

fn saved(store: &Store, id: i64, seq: i64, name: &str, there: &GmailDraft) -> Result<()> {
    store.db.execute(
        "UPDATE drafts SET saved_seq = ?2, message_id = ?3, gmail_draft = ?4, gmail_message = ?5,
             gmail_thread = ?6
         WHERE id = ?1",
        params![
            id,
            seq,
            name,
            there.id,
            there.message.id,
            there.message.thread_id
        ],
    )?;
    Ok(())
}

/// A file that belongs to a message at Gmail is only fetched when it is needed, and then kept: the
/// message may be a draft, and saving that again makes the old one disappear.
fn file_bytes(gmail: &Gmail, store: &Store, file: &DraftFile) -> Result<Vec<u8>> {
    let here: Option<Vec<u8>> = store.db.query_row(
        "SELECT bytes FROM draft_files WHERE id = ?1",
        [file.id],
        |row| row.get(0),
    )?;
    if let Some(bytes) = here {
        return Ok(bytes);
    }
    let gone = || Error::Gmail {
        status: 404,
        message: format!("“{}” is no longer in Gmail", file.name),
    };
    let (message, part) = file.source.as_ref().ok_or_else(gone)?;
    let mut sources = match gmail.sources(message) {
        Err(Error::Gmail { status: 404, .. }) => return Err(gone()),
        sources => sources?,
    };
    let bytes = match sources.remove(part).ok_or_else(gone)? {
        Source::Here(bytes) => bytes,
        Source::Id(id) => gmail.attachment(message, &id)?,
    };
    store.db.execute(
        "UPDATE draft_files SET bytes = ?2, size = ?3 WHERE id = ?1",
        params![file.id, bytes, bytes.len() as i64],
    )?;
    Ok(bytes)
}

/// Drafts to save at Gmail: when, and which. Not while someone is typing, and rarely if there are
/// large files, because they go along each time.
pub(crate) fn unsaved(store: &Store, idle: i64) -> Result<Vec<(i64, i64)>> {
    let mut query = store.db.prepare_cached(&format!(
        "SELECT d.edited + ?1 * CASE WHEN 1000000 <
                (SELECT coalesce(sum(size), 0) FROM draft_files WHERE draft_id = d.id)
                THEN 10 ELSE 1 END AS due, d.id
         FROM drafts d
         WHERE d.gone_at IS NULL AND d.seq != d.saved_seq AND d.seq != d.refused_seq AND {MINE}
         ORDER BY due"
    ))?;
    let rows = query.query_map([idle], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Gmail will not take it like this, or has it among what was sent. So wait until it is different.
pub(crate) fn set_refused(store: &Store, id: i64) -> Result<()> {
    let sql = "UPDATE drafts SET refused_seq = tried_seq WHERE id = ?1";
    store.db.execute(sql, [id])?;
    Ok(())
}

/// When the next draft goes for good.
pub(crate) fn next_goodbye(store: &Store) -> Result<Option<(i64, i64)>> {
    Ok(store
        .db
        .prepare_cached(&format!(
            "SELECT d.gone_at, d.id FROM drafts d WHERE d.gone_at IS NOT NULL AND {MINE}
             ORDER BY d.gone_at LIMIT 1"
        ))?
        .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?)
}

/// Deletes a draft here and at Gmail, unless it was changed there.
pub(crate) fn say_goodbye(gmail: &Gmail, store: &Store, id: i64) -> Result<()> {
    let Some(mut place) = store.place(id)? else {
        return Ok(());
    };
    if place.draft.is_none() && place.tried > 0 {
        let tried = message_id(store, &place.token, place.tried)?;
        if let Some(found) = gmail.find_draft(&tried)? {
            (place.draft, place.message) = (Some(found.id), Some(found.message.id));
        }
    }
    if let Some(draft) = place.draft
        && let Some(there) = gmail.draft(&draft)?
        && (Some(&there.message.id) == place.message.as_ref() || place.tried > place.saved)
    {
        gmail.delete_draft(&draft)?;
        // Or it would be listed again until the next look at Gmail.
        store.delete(&there.message.id)?;
    }
    let sql = "DELETE FROM drafts WHERE id = ?1 AND gone_at IS NOT NULL";
    if store.db.execute(sql, [id])? == 0 {
        // The user wants it back after all, so it has to be saved at Gmail again.
        store.detach_draft(id)?;
    }
    Ok(())
}

/// Looks for drafts that were made, changed or deleted elsewhere. Tells whether there were any.
pub(crate) fn pull(gmail: &Gmail, store: &mut Store) -> Result<bool> {
    // The mailbox may be another one after the next question.
    let account = store.account()?.unwrap_or_default();
    store.db.execute(
        "UPDATE drafts SET account = ?1 WHERE account = ''",
        [&account],
    )?;
    let (there, all) = gmail.drafts()?;
    let known: Vec<(i64, String, Option<String>, bool)> = store
        .db
        .prepare(&format!(
            "SELECT d.id, d.gmail_draft, d.gmail_message,
                    d.gone_at IS NOT NULL OR d.is_open OR d.seq != d.saved_seq
                    OR d.tried_seq > d.saved_seq
                    OR d.id IN (SELECT draft_id FROM outbox)
             FROM drafts d WHERE d.gmail_draft IS NOT NULL AND {MINE}"
        ))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    // One whose answer got lost would look like one from elsewhere.
    let lost: bool = store.db.query_row(
        "SELECT EXISTS (SELECT 1 FROM drafts
             WHERE gmail_draft IS NULL AND tried_seq > 0 AND tried_seq != refused_seq)",
        [],
        |row| row.get(0),
    )?;
    let mut changed = false;
    for draft in &there {
        let here = known.iter().find(|(_, id, ..)| *id == draft.id);
        match here {
            Some((_, _, message, _)) if message.as_ref() == Some(&draft.message.id) => continue,
            // What is here was not saved yet, so saving it will sort this out.
            Some((.., true)) => continue,
            None if lost => continue,
            _ => {}
        }
        let Some((found, headers, formatted, gmail_id)) = gmail.whole_draft(&draft.id)? else {
            continue;
        };
        import(
            store,
            &account,
            here.map(|(id, ..)| *id),
            draft,
            &found,
            &headers,
            formatted,
            &gmail_id,
        )?;
        changed = true;
    }
    for (id, draft, _, busy) in &known {
        if !all || *busy || there.iter().any(|other| other.id == *draft) {
            continue;
        }
        // The list may be a moment behind.
        if gmail.draft(draft)?.is_none() {
            let gone = store.db.execute(
                "DELETE FROM drafts WHERE id = ?1 AND seq = saved_seq AND NOT is_open
                 AND id NOT IN (SELECT draft_id FROM outbox)",
                [id],
            )?;
            changed |= gone > 0;
        }
    }
    Ok(changed)
}

#[expect(
    clippy::too_many_arguments,
    reason = "used in one place, which has them all"
)]
fn import(
    store: &mut Store,
    account: &str,
    id: Option<i64>,
    there: &GmailDraft,
    found: &Draft,
    headers: &Headers,
    formatted: bool,
    message_id: &str,
) -> Result<()> {
    let change = store.db.transaction_with_behavior(Immediate)?;
    if let Some(id) = id {
        // Unless the user has opened or changed it just now.
        let gone = change.execute(
            "DELETE FROM drafts WHERE id = ?1 AND seq = saved_seq AND NOT is_open
             AND gone_at IS NULL AND id NOT IN (SELECT draft_id FROM outbox)",
            [id],
        )?;
        if gone == 0 {
            return Ok(());
        }
    }
    change.execute(
        "INSERT INTO drafts (id, account, kind, thread_id, sender, to_people, cc_people, bcc_people,
             subject, body, headers, edited, token, message_id, seq, saved_seq, tried_seq,
             gmail_draft, gmail_message, gmail_thread, formatted)
         VALUES (?1, ?18, ?2, ?3, ?4, ?5,
             ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14, ?14, ?15, ?16, ?3, ?17)",
        params![
            id,
            found.kind.name(),
            there.message.thread_id,
            found.from,
            found.to,
            found.cc,
            found.bcc,
            found.subject,
            found.body,
            write_headers(headers),
            found.edited,
            compose::random(),
            message_id,
            // Unlike any that an editor may still have.
            now(),
            there.id,
            there.message.id,
            formatted,
            account,
        ],
    )?;
    let id = change.last_insert_rowid();
    for file in &found.files {
        let (_, part) = file.source.clone().unzip();
        change.execute(
            "INSERT INTO draft_files (draft_id, name, kind, size, message_id, part)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                file.name,
                file.kind,
                file.bytes as i64,
                there.message.id,
                part
            ],
        )?;
    }
    change.commit()?;
    Ok(())
}

/// Gets what answers need for some of the mail that was stored without it. `false` if all have it.
pub(crate) fn learn_headers(gmail: &Gmail, store: &Store) -> Result<bool> {
    let ids = store.without_headers(50)?;
    let found = gmail.summaries(&ids)?;
    // All at once, so that nobody waits for the disk 50 times.
    let change = store.db.unchecked_transaction()?;
    for id in &ids {
        let headers = found
            .iter()
            .find(|it| it.id == *id)
            .map(|it| it.headers.clone());
        store.set_headers(id, &headers.unwrap_or_default())?;
    }
    change.commit()?;
    Ok(!ids.is_empty())
}
