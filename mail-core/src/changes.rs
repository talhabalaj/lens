//! What the user changed and Gmail does not know yet. Changes take effect in the local copy at
//! once, wait on disk, and go to Gmail when it can be reached.
//!
//! What waits is not a list of steps but the label state that each message should end up with, so
//! the last wish counts, and sending one twice does no harm. While a change waits, a sync cannot
//! take it back here.

use std::collections::{HashMap, VecDeque};

use rusqlite::{Connection, params};

use crate::{
    Error, Result,
    gmail::{Gmail, Label},
    store::Store,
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
}

/// How to take back what an act changed, and nothing else.
#[derive(Debug, Default)]
pub struct Undo {
    seq: i64,
    /// The message, the label, and whether it had that label.
    before: Vec<(String, String, bool)>,
    /// All messages of the conversation that were here.
    known: Vec<String>,
    /// Labels to take back from messages of the conversation that are not here, too. Without
    /// this they would stay in the trash.
    whole: Vec<String>,
    primary: Vec<String>,
}

/// One request to Gmail.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Target {
    Thread(String),
    Messages(Vec<String>),
}

#[derive(Clone, Debug)]
struct Row {
    message: String,
    thread: String,
    label: String,
    added: bool,
    whole: bool,
    seq: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct Delivery {
    pub target: Target,
    pub add: Vec<String>,
    pub remove: Vec<String>,
    rows: Vec<Row>,
}

impl Delivery {
    fn new(target: Target, rows: Vec<Row>) -> Self {
        let labels = |added: bool| {
            let rows = rows.iter().filter(|row| row.added == added);
            let mut labels: Vec<_> = rows.map(|row| row.label.clone()).collect();
            labels.sort();
            labels.dedup();
            labels
        };
        Self {
            add: labels(true),
            remove: labels(false),
            target,
            rows,
        }
    }

    /// The same in smaller requests, so that one bad label or message does not stop the rest.
    fn split(&self) -> Vec<Self> {
        let by = |key: fn(&Row) -> &String| {
            let mut groups: Vec<Vec<Row>> = vec![];
            for row in &self.rows {
                match groups.iter_mut().find(|group| key(&group[0]) == key(row)) {
                    Some(group) => group.push(row.clone()),
                    None => groups.push(vec![row.clone()]),
                }
            }
            groups
        };
        let by_label = by(|row| &row.label);
        if by_label.len() > 1 {
            let part = |rows| Self::new(self.target.clone(), rows);
            return by_label.into_iter().map(part).collect();
        }
        match &self.target {
            Target::Messages(ids) if ids.len() > 1 => by(|row| &row.message)
                .into_iter()
                .map(|rows| Self::new(Target::Messages(vec![rows[0].message.clone()]), rows))
                .collect(),
            _ => vec![],
        }
    }

    fn threads(&self) -> Vec<String> {
        let mut threads: Vec<_> = self.rows.iter().map(|row| row.thread.clone()).collect();
        threads.sort();
        threads.dedup();
        threads
    }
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

fn next_seq(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row(
        "INSERT INTO meta VALUES ('change', '1')
         ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + 1
         RETURNING CAST(value AS INTEGER)",
        [],
        |row| row.get(0),
    )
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

impl Store {
    /// Takes effect here at once. The engine tells Gmail when it can.
    pub fn change(&mut self, thread_id: &str, act: &Act) -> Result<Undo> {
        // Immediate, because it reads before it writes, and a sync may write in between.
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let messages: Vec<(String, Vec<String>, bool)> = change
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
        let seq = next_seq(&change)?;
        let mut undo = Undo {
            seq,
            known: messages.iter().map(|(id, ..)| id.clone()).collect(),
            primary: messages
                .iter()
                .filter(|(.., primary)| *primary)
                .map(|(id, ..)| id.clone())
                .collect(),
            ..Undo::default()
        };

        let steps: Vec<(String, bool)> = match act {
            Act::Archive => vec![(INBOX.into(), false)],
            Act::Spam => {
                let trashed = messages.iter().any(|(_, labels, _)| has(labels, TRASH));
                let out = trashed.then(|| (TRASH.into(), false));
                let spam = [(SPAM.into(), true), (INBOX.into(), false)];
                out.into_iter().chain(spam).collect()
            }
            Act::PutBack => {
                let out = [TRASH, SPAM].into_iter().filter(|label| {
                    let mut all = messages.iter();
                    all.any(|(_, labels, _)| has(labels, label))
                });
                let mut steps: Vec<_> = out.map(|label| (label.to_owned(), false)).collect();
                if !steps.is_empty() {
                    steps.push((INBOX.into(), true));
                }
                steps
            }
            Act::Trash => {
                // Gmail's documentation does not say what the trash does to these labels, so
                // undoing puts them back in any case. Until then nothing should.
                for (id, labels, _) in &messages {
                    for label in [INBOX, SPAM] {
                        if has(labels, label) {
                            undo.before.push((id.clone(), label.into(), true));
                        }
                    }
                    change.execute(
                        "DELETE FROM changes WHERE message_id = ?1 AND label_id = 'INBOX'
                         AND added = 1",
                        [id],
                    )?;
                }
                vec![(TRASH.into(), true)]
            }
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
                undo.whole.push(label.clone());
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
                if had != *added {
                    undo.before.push((id.clone(), label.clone(), had));
                }
                // Also for messages that need no change here, so that it counts as whole.
                set(&change, id, label, *added, one.is_none() && !back, seq)?;
            }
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
        let whole: Vec<_> = undo
            .whole
            .iter()
            .map(current)
            .collect::<rusqlite::Result<_>>()?;
        // Older messages that came in since, and joined the change.
        let joined: Vec<(String, String, bool)> = change
            .prepare_cached("SELECT message_id, label_id, added FROM changes WHERE seq = ?1")?
            .query_map([undo.seq], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        // Also what the act asked of messages where it made no difference.
        change.execute("DELETE FROM changes WHERE seq = ?1", [undo.seq])?;
        for (message, label, added) in joined {
            if !undo.known.contains(&message) && whole.contains(&Some(label.clone())) {
                set(&change, &message, &label, !added, true, seq)?;
            }
        }
        for (message, label, had) in &undo.before {
            if let Some(id) = current(label)? {
                let whole = undo.whole.contains(label);
                set(&change, message, &id, *had, whole, seq)?;
            }
        }
        for id in &undo.primary {
            change.execute(
                "INSERT OR IGNORE INTO primary_tab SELECT id FROM messages WHERE id = ?1",
                [id],
            )?;
        }
        change.commit()?;
        Ok(())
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

    /// What waits, in as few requests as possible.
    fn deliveries(&self, after: i64) -> Result<Vec<Delivery>> {
        let mut query = self.db.prepare_cached(
            "SELECT c.message_id, m.thread_id, c.label_id, c.added, c.whole, c.seq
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
                whole: row.get(4)?,
                seq: row.get(5)?,
            })
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut alike: HashMap<(&str, &str, bool), usize> = HashMap::new();
        for row in rows.iter().filter(|row| row.whole) {
            *alike
                .entry((&row.thread, &row.label, row.added))
                .or_default() += 1;
        }
        let mut sizes: HashMap<&str, usize> = HashMap::new();
        for row in &rows {
            if !sizes.contains_key(&*row.thread) {
                let size: i64 = self
                    .db
                    .prepare_cached("SELECT count(*) FROM messages WHERE thread_id = ?1")?
                    .query_row([&row.thread], |row| row.get(0))?;
                sizes.insert(&row.thread, size as usize);
            }
        }
        // A conversation that got a message since is changed message by message: the user has not
        // seen the new one, so it must not be archived with the others.
        let is_whole = |row: &Row| {
            alike.get(&(&*row.thread, &*row.label, row.added)) == sizes.get(&*row.thread)
        };

        let mut threads: Vec<(u8, Vec<Row>)> = vec![];
        let mut messages: Vec<(u8, Vec<Row>)> = vec![];
        for row in &rows {
            let whole = is_whole(row);
            let groups = if whole { &mut threads } else { &mut messages };
            let same = |other: &Row| match whole {
                true => other.thread == row.thread,
                false => other.message == row.message,
            };
            let group = groups
                .iter_mut()
                .find(|(at, group)| *at == phase(row) && same(&group[0]));
            match group {
                Some((_, group)) => group.push(row.clone()),
                None => groups.push((phase(row), vec![row.clone()])),
            }
        }
        let mut found: Vec<(u8, Delivery)> = threads
            .into_iter()
            .map(|(phase, rows)| {
                let target = Target::Thread(rows[0].thread.clone());
                (phase, Delivery::new(target, rows))
            })
            .collect();
        // Messages that need the same go together.
        let mut merged: Vec<(u8, Delivery)> = vec![];
        for (phase, rows) in messages {
            let id = rows[0].message.clone();
            let single = Delivery::new(Target::Messages(vec![id.clone()]), rows);
            let same = merged.iter_mut().find(|(at, other)| {
                let room =
                    matches!(&other.target, Target::Messages(ids) if ids.len() < MOST_MESSAGES);
                room && *at == phase && other.add == single.add && other.remove == single.remove
            });
            match same {
                Some((_, other)) => {
                    other.rows.extend(single.rows);
                    if let Target::Messages(ids) = &mut other.target {
                        ids.push(id);
                    }
                }
                None => merged.push((phase, single)),
            }
        }
        found.extend(merged);
        found.sort_by_key(|(phase, delivery)| (*phase, delivery.rows[0].seq));
        Ok(found.into_iter().map(|(_, delivery)| delivery).collect())
    }

    /// Unless the user has changed their mind meanwhile.
    fn forget(&mut self, rows: &[Row]) -> Result<()> {
        let change = self.db.transaction()?;
        for row in rows {
            change
                .prepare_cached(
                    "DELETE FROM changes WHERE message_id = ?1 AND label_id = ?2 AND seq = ?3",
                )?
                .execute(params![row.message, row.label, row.seq])?;
        }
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
    let mut waiting = VecDeque::from(store.deliveries(after)?);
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
        let truth = gmail.threads(&delivery.threads())?;
        store.forget(&delivery.rows)?;
        sync::save(gmail, store, &truth)?;
        // What was deleted at Gmail is no news: the next sync removes it here too.
        if !matches!(error, Error::Gmail { status: 404, .. }) {
            refused("Gmail did not accept the change".into());
        }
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
