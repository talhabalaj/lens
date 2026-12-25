//! What the user changed and Gmail does not know yet. Changes take effect in the local copy at
//! once, wait on disk, and go to Gmail when it can be reached.
//!
//! What waits is not a list of steps but the label state that each message should end up with, so
//! the last wish counts, and sending one twice does no harm. While a change waits, a sync cannot
//! take it back here.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    hash::Hash,
};

use rusqlite::{Connection, params};

use crate::{
    Error, Result,
    gmail::{Gmail, Label},
    message::Message,
    store::{self, Store},
    sync,
};

/// `whole` marks a change to a whole conversation, not only to messages that are here. `seq`
/// counts up, so that sending an old wish does not clear a newer one.
pub(crate) const ADD_CHANGES: &str = "
CREATE TABLE changes (
    message_id TEXT NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    label_id TEXT NOT NULL,
    added INTEGER NOT NULL,
    whole INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    PRIMARY KEY (message_id, label_id)
) WITHOUT ROWID;
INSERT INTO changes SELECT message_id, 'UNREAD', 0, 0, 1 FROM read_here;
DROP TABLE read_here;
INSERT OR REPLACE INTO meta VALUES ('change', '1');
PRAGMA user_version = 7;
";

/// Muted conversations. Not tied to the messages, which a new full sync may drop.
pub(crate) const ADD_MUTED: &str = "
CREATE TABLE muted (thread_id TEXT PRIMARY KEY) WITHOUT ROWID;
PRAGMA user_version = 10;
";

const INBOX: &str = "INBOX";
const TRASH: &str = "TRASH";
const SPAM: &str = "SPAM";
const UNREAD: &str = "UNREAD";
const STARRED: &str = "STARRED";

/// Names a label made here until Gmail gives it an id of its own.
const NEW_LABEL: &str = "new:";
/// The most messages that Gmail changes in one request.
const MOST_MESSAGES: usize = 1000;
/// What can be done to a conversation.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Archive,
    Trash,
    Spam,
    /// Out of the trash or the spam: what was received goes to the inbox, the rest to where it was.
    PutBack,
    /// Like in Gmail, a star goes on the newest message, and comes off all of them.
    Star(bool),
    /// The same for marking as unread and as read.
    Unread(bool),
    /// Makes the label if there is none with this name.
    Label {
        name: String,
        on: bool,
    },
    /// Out of the inbox, and new messages in it stay out. Gmail's API knows nothing of this, so it
    /// is this copy that keeps them out, as they arrive here.
    Mute(bool),
}

/// How to take back what an act changed, and nothing else.
#[derive(Debug, Default)]
pub struct Undo {
    seq: i64,
    conversations: Vec<Before>,
}

/// One conversation as it was.
#[derive(Debug, Default)]
struct Before {
    thread: String,
    /// The message, the label, and whether it had that label.
    labels: Vec<(String, String, bool)>,
    /// What the act asked for though it was like that already: the message, the label, and whether
    /// a change of the whole conversation waited for that before.
    same: Vec<(String, String, bool)>,
    /// All messages of the conversation that were here.
    known: Vec<String>,
    /// Labels to take back from messages of the conversation that are not here, too. Without
    /// this they would stay in the trash.
    whole: Vec<String>,
    primary: Vec<String>,
    /// Whether it was muted, if that was changed.
    muted: Option<bool>,
}

#[derive(Clone, Debug)]
struct Row {
    message: String,
    thread: String,
    label: String,
    added: bool,
    seq: i64,
}

/// One request to Gmail. It names each message, and never a conversation: that could have got an
/// answer that nobody has seen, which must not be archived or deleted with the others.
#[derive(Clone, Debug)]
pub(crate) struct Delivery {
    pub messages: Vec<String>,
    pub add: Vec<String>,
    pub remove: Vec<String>,
    rows: Vec<Row>,
}

impl Delivery {
    fn new(rows: Vec<Row>) -> Self {
        let labels = |added: bool| {
            let rows = rows.iter().filter(|row| row.added == added);
            let mut labels: Vec<_> = rows.map(|row| row.label.clone()).collect();
            labels.sort();
            labels.dedup();
            labels
        };
        let mut seen = HashSet::new();
        let messages = rows.iter().map(|row| &row.message);
        let messages = messages.filter(|id| seen.insert(*id)).cloned().collect();
        Self {
            messages,
            add: labels(true),
            remove: labels(false),
            rows,
        }
    }

    /// The same in smaller requests, so that one bad label or message does not stop the rest.
    fn split(&self) -> Vec<Self> {
        for key in [
            |row: &Row| row.label.clone(),
            |row: &Row| row.message.clone(),
        ] {
            let parts = group(self.rows.iter().cloned(), key);
            if parts.len() > 1 {
                return parts.into_iter().map(Self::new).collect();
            }
        }
        vec![]
    }
}

/// Puts what has the same key together, in the order of the first of each.
fn group<T, K: Eq + Hash>(
    items: impl IntoIterator<Item = T>,
    key: impl Fn(&T) -> K,
) -> Vec<Vec<T>> {
    let mut places = HashMap::new();
    let mut groups: Vec<Vec<T>> = vec![];
    for item in items {
        let place = *places.entry(key(&item)).or_insert(groups.len());
        match groups.get_mut(place) {
            Some(group) => group.push(item),
            None => groups.push(vec![item]),
        }
    }
    groups
}

/// Trash has requests of its own. It goes last, because putting a message in the inbox may take
/// it out of the trash.
fn phase(row: &Row) -> u8 {
    match (row.label.as_str(), row.added) {
        (TRASH, false) => 0,
        (TRASH, true) => 2,
        _ => 1,
    }
}

/// Puts a label on a message here, or takes it off, and has Gmail told. Does nothing for messages
/// that are gone.
fn set(
    db: &Connection,
    message: &str,
    label: &str,
    added: bool,
    whole: bool,
    seq: i64,
) -> rusqlite::Result<()> {
    let sql = match added {
        true => "INSERT OR IGNORE INTO message_labels SELECT id, ?2 FROM messages WHERE id = ?1",
        false => "DELETE FROM message_labels WHERE message_id = ?1 AND label_id = ?2",
    };
    db.prepare_cached(sql)?.execute([message, label])?;
    db.prepare_cached(
        "INSERT OR REPLACE INTO changes SELECT id, ?2, ?3, ?4, ?5 FROM messages WHERE id = ?1",
    )?
    .execute(params![message, label, added, whole, seq])?;
    Ok(())
}

/// Whether a change of this label waits for Gmail that is for a whole conversation.
fn waits_for_whole(db: &Connection, message: &str, label: &str) -> rusqlite::Result<bool> {
    db.prepare_cached(
        "SELECT 1 FROM changes WHERE message_id = ?1 AND label_id = ?2 AND whole = 1",
    )?
    .exists([message, label])
}

fn next_seq(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row(
        "INSERT INTO meta VALUES ('change', '1')
         ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + 1
         RETURNING CAST(value AS INTEGER)",
        [],
        |row| row.get(0),
    )
}

fn set_muted(db: &Connection, thread_id: &str, muted: bool) -> rusqlite::Result<()> {
    let sql = match muted {
        true => "INSERT OR IGNORE INTO muted VALUES (?1)",
        false => "DELETE FROM muted WHERE thread_id = ?1",
    };
    db.prepare_cached(sql)?.execute([thread_id])?;
    Ok(())
}

/// Takes messages that just came in out of the inbox if their conversation is muted.
pub(crate) fn keep_muted(db: &Connection, new: &[&str]) -> rusqlite::Result<()> {
    let mut seq = None;
    for id in new {
        let is_muted = db
            .prepare_cached(
                "SELECT 1 FROM messages m
                 JOIN muted ON muted.thread_id = m.thread_id
                 JOIN message_labels l ON l.message_id = m.id AND l.label_id = 'INBOX'
                 WHERE m.id = ?1",
            )?
            .exists([id])?;
        if is_muted {
            let seq = match seq {
                Some(seq) => seq,
                None => *seq.insert(next_seq(db)?),
            };
            set(db, id, INBOX, false, false, seq)?;
        }
    }
    Ok(())
}

fn forget(db: &Connection, rows: &[Row]) -> rusqlite::Result<()> {
    for row in rows {
        db.prepare_cached(
            "DELETE FROM changes WHERE message_id = ?1 AND label_id = ?2 AND seq = ?3",
        )?
        .execute(params![row.message, row.label, row.seq])?;
    }
    Ok(())
}

fn label_id(db: &Connection, name: &str) -> rusqlite::Result<Option<String>> {
    // SQLite only ignores the case of plain English letters.
    let mut query = db.prepare_cached("SELECT id, name FROM labels")?;
    let labels = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let labels = labels.collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    let mut same = labels
        .into_iter()
        .filter(|(_, other)| same_name(other, name))
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    same.sort_by_key(|id| id.starts_with(NEW_LABEL));
    Ok(same.into_iter().next())
}

impl Store {
    pub(crate) fn label_named(&self, name: &str) -> Result<Option<String>> {
        Ok(label_id(&self.db, name)?)
    }
}

fn same_name(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

/// Repeats what waits on messages that were just saved as Gmail has them. Older messages of a
/// conversation that was changed as a whole join in; newer ones are news, and stay as they are.
pub(crate) fn keep(db: &Connection, saved: &[&str]) -> rusqlite::Result<()> {
    for id in saved {
        db.prepare_cached(
            "INSERT OR IGNORE INTO changes
             SELECT ?1, c.label_id, c.added, 1, max(c.seq)
             FROM messages new
             JOIN messages m ON m.thread_id = new.thread_id AND m.id != new.id
             JOIN changes c ON c.message_id = m.id AND c.whole = 1
             WHERE new.id = ?1
             GROUP BY c.label_id HAVING max(m.date) >= max(new.date)",
        )?
        .execute([id])?;
        db.prepare_cached(
            "DELETE FROM message_labels WHERE message_id = ?1 AND label_id IN (
                 SELECT label_id FROM changes WHERE message_id = ?1 AND added = 0)",
        )?
        .execute([id])?;
        db.prepare_cached(
            "INSERT OR IGNORE INTO message_labels
             SELECT message_id, label_id FROM changes WHERE message_id = ?1 AND added = 1",
        )?
        .execute([id])?;
    }
    Ok(())
}

/// Messages of a conversation that were not here when it was changed, but were part of it. Newer
/// ones are not among them.
fn joined(db: &Connection, before: &Before) -> rusqlite::Result<Vec<String>> {
    let mut query =
        db.prepare_cached("SELECT id FROM messages WHERE thread_id = ?1 ORDER BY date, id")?;
    let ids = query.query_map([&before.thread], |row| row.get(0))?;
    let mut ids = ids.collect::<rusqlite::Result<Vec<String>>>()?;
    let newest = ids.iter().rposition(|id| before.known.contains(id));
    ids.truncate(newest.unwrap_or_default());
    ids.retain(|id| !before.known.contains(id));
    Ok(ids)
}

/// Does to one conversation what an act asks for, which is `steps` for its messages, and what
/// depends on where they are.
fn change_one(
    db: &Connection,
    thread_id: &str,
    act: &Act,
    steps: &[(String, bool)],
    seq: i64,
) -> rusqlite::Result<Before> {
    let messages: Vec<(String, Vec<String>, bool)> = db
        .prepare_cached(
            "SELECT m.id, coalesce(group_concat(l.label_id, char(31)), ''),
                    m.id IN (SELECT message_id FROM primary_tab)
             FROM messages m LEFT JOIN message_labels l ON l.message_id = m.id
             WHERE m.thread_id = ?1 GROUP BY m.id ORDER BY m.date, m.id",
        )?
        .query_map([thread_id], |row| {
            let labels: String = row.get(1)?;
            let labels = labels.split('\u{1f}').map(Into::into).collect();
            Ok((row.get(0)?, labels, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let has = |labels: &[String], label: &str| labels.iter().any(|other| other == label);
    let mut before = Before {
        thread: thread_id.into(),
        known: messages.iter().map(|(id, ..)| id.clone()).collect(),
        primary: messages
            .iter()
            .filter(|(.., primary)| *primary)
            .map(|(id, ..)| id.clone())
            .collect(),
        ..Before::default()
    };

    let is_any = |label: &str| messages.iter().any(|(_, labels, _)| has(labels, label));
    let mut steps = steps.to_vec();
    match act {
        Act::Spam if is_any(TRASH) => steps.insert(0, (TRASH.into(), false)),
        Act::PutBack => {
            let out = [TRASH, SPAM].into_iter().filter(|label| is_any(label));
            steps.extend(out.map(|label| (label.to_owned(), false)));
            if !steps.is_empty() {
                steps.push((INBOX.into(), true));
            }
        }
        Act::Trash => {
            // Gmail's documentation does not say what the trash does to these labels, so
            // undoing puts them back in any case. Until then nothing should.
            for (id, labels, _) in &messages {
                for label in [INBOX, SPAM] {
                    if has(labels, label) {
                        before.labels.push((id.clone(), label.into(), true));
                    }
                }
                db.prepare_cached(
                    "DELETE FROM changes WHERE message_id = ?1 AND label_id = 'INBOX'
                     AND added = 1",
                )?
                .execute([id])?;
            }
        }
        Act::Mute(on) => {
            let was = db
                .prepare_cached("SELECT 1 FROM muted WHERE thread_id = ?1")?
                .exists([thread_id])?;
            before.muted = Some(was);
            set_muted(db, thread_id, *on)?;
        }
        _ => {}
    }
    // For what goes on a single message.
    let one = match act {
        Act::Star(true) | Act::Unread(true) => {
            let hidden = ["DRAFT", SPAM, TRASH];
            // In the trash and the spam there is nothing else.
            let all = messages
                .iter()
                .all(|(_, labels, _)| hidden.iter().any(|label| has(labels, label)));
            let mut shown = messages
                .iter()
                .rev()
                .filter(|(_, labels, _)| all || !hidden.iter().any(|label| has(labels, label)));
            let newest = shown.next();
            let received = newest
                .into_iter()
                .chain(shown)
                .find(|(_, labels, _)| !has(labels, "SENT"));
            let one = match act {
                Act::Unread(_) => received.or(newest),
                _ => newest,
            };
            Some(one.map(|(id, ..)| id))
        }
        _ => None,
    };
    for (label, added) in &steps {
        let own = [INBOX, UNREAD, STARRED].contains(&label.as_str());
        if !own
            && messages
                .iter()
                .all(|(_, labels, _)| has(labels, label) != *added)
        {
            before.whole.push(label.clone());
        }
        for (id, labels, _) in &messages {
            if one.is_some_and(|one| one != Some(id)) {
                continue;
            }
            let back = *act == Act::PutBack && label == INBOX;
            let was_out = has(labels, TRASH) || has(labels, SPAM);
            if back && (!was_out || has(labels, "SENT") || has(labels, "DRAFT")) {
                continue;
            }
            let had = has(labels, label);
            if had == *added {
                let whole = waits_for_whole(db, id, label)?;
                before.same.push((id.clone(), label.clone(), whole));
            } else {
                before.labels.push((id.clone(), label.clone(), had));
            }
            // Also for messages that need no change here, so that it counts as whole.
            set(db, id, label, *added, one.is_none() && !back, seq)?;
        }
    }
    Ok(before)
}

impl Store {
    /// Takes effect here at once. The engine tells Gmail when it can.
    pub fn change(&mut self, thread_id: &str, act: &Act) -> Result<Undo> {
        self.change_all(&[thread_id], act)
    }

    /// The same for several conversations. All of them change or none, and one undo takes it back.
    pub fn change_all(&mut self, threads: &[impl AsRef<str>], act: &Act) -> Result<Undo> {
        // Immediate, because it reads before it writes, and a sync may write in between.
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let seq = next_seq(&change)?;
        let steps: Vec<(String, bool)> = match act {
            Act::Archive | Act::Mute(true) => vec![(INBOX.into(), false)],
            // Putting back depends on where each message is.
            Act::Mute(false) | Act::PutBack => vec![],
            Act::Spam => vec![(SPAM.into(), true), (INBOX.into(), false)],
            Act::Trash => vec![(TRASH.into(), true)],
            Act::Star(on) => vec![(STARRED.into(), *on)],
            Act::Unread(on) => vec![(UNREAD.into(), *on)],
            Act::Label { name, on } => match label_id(&change, name)? {
                Some(id) => vec![(id, *on)],
                None if *on => {
                    let id = format!("{NEW_LABEL}{name}");
                    change.execute("INSERT INTO labels (id, name) VALUES (?1, ?2)", [&id, name])?;
                    vec![(id, true)]
                }
                None => vec![],
            },
        };
        let mut undo = Undo {
            seq,
            conversations: vec![],
        };
        for thread in threads {
            let before = change_one(&change, thread.as_ref(), act, &steps, seq)?;
            undo.conversations.push(before);
        }
        change.commit()?;
        Ok(undo)
    }

    /// Works the same whether Gmail knows about the change or not.
    pub fn undo(&mut self, undo: &Undo) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let seq = next_seq(&change)?;
        // Gmail may have given a label its id since.
        let current = |label: &String| match label.strip_prefix(NEW_LABEL) {
            Some(name) => label_id(&change, name),
            None => Ok(Some(label.clone())),
        };
        // What was like that already stays, and Gmail is told in any case: the same may have waited
        // before the act, or a sync may have left it alone since because of the act.
        for (message, label, whole) in undo.conversations.iter().flat_map(|it| &it.same) {
            let Some(id) = current(label)? else { continue };
            change
                .prepare_cached(
                    "UPDATE changes SET whole = ?3, seq = ?4
                     WHERE message_id = ?1 AND label_id = ?2 AND seq = ?5",
                )?
                .execute(params![message, id, whole, seq, undo.seq])?;
        }
        // Also what older messages joined that came in since.
        change.execute("DELETE FROM changes WHERE seq = ?1", [undo.seq])?;
        for before in &undo.conversations {
            // Older messages that came in since and joined the change, or still will.
            let joined = joined(&change, before)?;
            for label in &before.whole {
                let Some(id) = current(label)? else { continue };
                let had = before.labels.iter().find(|(_, other, _)| other == label);
                let had = had.is_some_and(|(.., had)| *had);
                for message in &joined {
                    set(&change, message, &id, had, true, seq)?;
                }
            }
            for (message, label, had) in &before.labels {
                if let Some(id) = current(label)? {
                    let whole = before.whole.contains(label);
                    set(&change, message, &id, *had, whole, seq)?;
                }
            }
            for id in &before.primary {
                change
                    .prepare_cached(
                        "INSERT OR IGNORE INTO primary_tab SELECT id FROM messages WHERE id = ?1",
                    )?
                    .execute([id])?;
            }
            if let Some(was) = before.muted {
                set_muted(&change, &before.thread, was)?;
            }
        }
        change.commit()?;
        Ok(())
    }

    /// The conversations whose new messages stay out of the inbox.
    pub fn muted(&self) -> Result<HashSet<String>> {
        let mut query = self.db.prepare_cached("SELECT thread_id FROM muted")?;
        let threads = query.query_map([], |row| row.get(0))?;
        Ok(threads.collect::<rusqlite::Result<_>>()?)
    }

    /// The same for one message, because it was opened.
    pub fn mark_read(&mut self, id: &str) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let unread = change
            .prepare_cached(
                "SELECT 1 FROM message_labels WHERE message_id = ?1 AND label_id = 'UNREAD'",
            )?
            .exists([id])?;
        if unread {
            set(&change, id, UNREAD, false, false, next_seq(&change)?)?;
        }
        change.commit()?;
        Ok(())
    }

    /// The names of the labels the user made, in Gmail or here.
    pub fn label_names(&self) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached("SELECT name FROM labels")?;
        let names = query.query_map([], |row| row.get(0))?;
        let mut names = names.collect::<rusqlite::Result<Vec<String>>>()?;
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup_by(|one, other| same_name(one, other));
        Ok(names)
    }

    /// Whether anything waits for Gmail.
    pub fn has_unsent(&self) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM changes)
                 OR EXISTS (SELECT 1 FROM labels WHERE id LIKE 'new:%')",
            [],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn last_change(&self) -> Result<i64> {
        let last = self.meta("change")?;
        Ok(last.and_then(|last| last.parse().ok()).unwrap_or_default())
    }

    /// Conversations that were changed as a whole, though not all of their messages may be here.
    fn incomplete(&self, after: i64) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT DISTINCT m.thread_id FROM changes c JOIN messages m ON m.id = c.message_id
             WHERE c.whole = 1 AND c.seq > ?1
             AND m.thread_id NOT IN (SELECT thread_id FROM whole_threads)",
        )?;
        let threads = query.query_map([after], |row| row.get(0))?;
        Ok(threads.collect::<rusqlite::Result<_>>()?)
    }

    /// What waits, in as few requests as possible.
    fn deliveries(&self, after: i64) -> Result<Vec<Delivery>> {
        let mut query = self.db.prepare_cached(
            "SELECT c.message_id, m.thread_id, c.label_id, c.added, c.seq
             FROM changes c JOIN messages m ON m.id = c.message_id
             WHERE c.seq > ?1 AND c.label_id NOT LIKE 'new:%'
             ORDER BY c.seq, m.date, c.label_id",
        )?;
        let rows = query.query_map([after], |row| {
            Ok(Row {
                message: row.get(0)?,
                thread: row.get(1)?,
                label: row.get(2)?,
                added: row.get(3)?,
                seq: row.get(4)?,
            })
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        // Everything that one message needs, and then the messages that need the same.
        let messages = group(rows, |row| (phase(row), row.message.clone()));
        let alike = group(messages, |rows| {
            let labels = rows.iter().map(|row| (row.label.clone(), row.added));
            let mut labels: Vec<_> = labels.collect();
            labels.sort();
            (phase(&rows[0]), labels)
        });
        let mut found: Vec<Delivery> = alike
            .iter()
            .flat_map(|messages| messages.chunks(MOST_MESSAGES))
            .map(|messages| Delivery::new(messages.concat()))
            .collect();
        found.sort_by_key(|delivery| (phase(&delivery.rows[0]), delivery.rows[0].seq));
        Ok(found)
    }

    /// Unless the user has changed their mind meanwhile.
    fn forget(&mut self, rows: &[Row]) -> Result<()> {
        let change = self.db.transaction()?;
        forget(&change, rows)?;
        change.commit()?;
        Ok(())
    }

    /// Forgets what Gmail refused and saves how it is there, both or nothing: nobody would look at
    /// this mail again.
    fn put_right(&mut self, refused: &[Row], truth: &[Message]) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        forget(&change, refused)?;
        store::put(&change, truth, true)?;
        change.commit()?;
        Ok(())
    }

    fn new_labels(&self) -> Result<Vec<(String, String)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, name FROM labels WHERE id LIKE 'new:%'")?;
        let labels = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(labels.collect::<rusqlite::Result<_>>()?)
    }

    /// Replaces a label made here by the one that Gmail has now, or drops it.
    fn settle_label(&mut self, id: &str, label: Option<&Label>) -> Result<()> {
        let change = self.db.transaction()?;
        change.execute("DELETE FROM labels WHERE id = ?1", [id])?;
        match label {
            Some(label) => {
                change.execute(
                    "INSERT OR REPLACE INTO labels (id, name) VALUES (?1, ?2)",
                    [&label.id, &label.name],
                )?;
                for table in ["message_labels", "changes"] {
                    change.execute(
                        &format!("UPDATE OR REPLACE {table} SET label_id = ?1 WHERE label_id = ?2"),
                        [&label.id, id],
                    )?;
                }
            }
            None => {
                for table in ["message_labels", "changes"] {
                    change.execute(&format!("DELETE FROM {table} WHERE label_id = ?1"), [id])?;
                }
            }
        }
        change.commit()?;
        Ok(())
    }
}

/// Tells Gmail what waits and is newer than `after`. Stops at an error that may pass; what did
/// not get through stays. Calls `refused` with what Gmail will never take, after putting the
/// copy here right.
pub(crate) fn send(
    gmail: &Gmail,
    store: &mut Store,
    after: i64,
    refused: &dyn Fn(String),
) -> Result<()> {
    for (id, name) in store.new_labels()? {
        let label = match gmail.create_label(&name) {
            Ok(label) => Some(label),
            // It may be there already: made elsewhere, or by a request whose answer got lost.
            Err(error) if is_final(&error) => gmail.labels()?.into_iter().find(|label| {
                label.kind.as_deref() == Some("user") && same_name(&label.name, &name)
            }),
            Err(error) => return Err(error),
        };
        store.settle_label(&id, label.as_ref())?;
        if label.is_none() {
            refused(format!("Gmail did not accept the label {name}"));
        }
    }
    let incomplete = store.incomplete(after)?;
    sync::complete(gmail, store, &incomplete, false)?;
    let mut waiting = VecDeque::from(store.deliveries(after)?);
    // What Gmail will never take. Put right at the end, because until then the rest of the same
    // conversation still waits, and what waits there would take effect on these again.
    let mut hopeless: Vec<Row> = vec![];
    let mut is_news = false;
    while let Some(delivery) = waiting.pop_front() {
        let error = match gmail.change(&delivery) {
            Ok(()) => {
                store.forget(&delivery.rows)?;
                continue;
            }
            Err(error) if is_final(&error) => error,
            Err(error) => return Err(error),
        };
        let parts = delivery.split();
        if !parts.is_empty() {
            for part in parts.into_iter().rev() {
                waiting.push_front(part);
            }
            continue;
        }
        hopeless.extend(delivery.rows);
        // What was deleted at Gmail is no news: the next sync removes it here too.
        is_news |= !matches!(error, Error::Gmail { status: 404, .. });
    }
    if !hopeless.is_empty() {
        let threads: HashSet<_> = hopeless.iter().map(|row| row.thread.clone()).collect();
        let threads = Vec::from_iter(threads);
        let mut truth = vec![];
        for threads in threads.chunks(sync::BATCH) {
            truth.extend(gmail.threads(threads)?);
        }
        sync::learn_labels_here(gmail, store, &truth)?;
        store.put_right(&hopeless, &truth)?;
    }
    if is_news {
        refused("Gmail did not accept the change".into());
    }
    Ok(())
}

/// Trying again would end the same.
fn is_final(error: &Error) -> bool {
    matches!(
        error,
        Error::Gmail {
            status: 400 | 404 | 409,
            ..
        }
    )
}

/// Sends everything that waits.
pub(crate) const ALL: i64 = i64::MIN;
