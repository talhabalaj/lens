//! The local copy of the mailbox.

use std::{collections::HashMap, path::Path};

use rusqlite::{
    Connection, OptionalExtension as _, Transaction, TransactionBehavior::Immediate, params,
};

use crate::{
    NewMail, Result, changes, drafts,
    gmail::Label,
    message::{Content, File, Message, Recipients},
    outbox, places, search,
};

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE messages (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL,
    date INTEGER NOT NULL,
    sender TEXT NOT NULL,
    address TEXT NOT NULL,
    subject TEXT NOT NULL,
    snippet TEXT NOT NULL,
    stale INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE bodies (
    message_id TEXT PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    html TEXT,
    text TEXT
);
CREATE TABLE message_labels (
    message_id TEXT NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    label_id TEXT NOT NULL,
    PRIMARY KEY (message_id, label_id)
) WITHOUT ROWID;
CREATE INDEX message_labels_by_label ON message_labels (label_id);
CREATE TABLE labels (id TEXT PRIMARY KEY, name TEXT NOT NULL) WITHOUT ROWID;
PRAGMA user_version = 1;
";
/// Messages opened here that Gmail still has to be told about.
const ADD_READ_HERE: &str = "
CREATE TABLE read_here (
    message_id TEXT PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE
) WITHOUT ROWID;
PRAGMA user_version = 2;
";

/// Recipients and attachments, as JSON. The next sync gets them for mail stored without.
const ADD_DETAILS: &str = "
ALTER TABLE messages ADD COLUMN recipients TEXT NOT NULL DEFAULT '{\"to\":[],\"cc\":[]}';
ALTER TABLE bodies ADD COLUMN files TEXT;
UPDATE messages SET stale = 1;
DELETE FROM meta WHERE key IN ('history', 'complete');
PRAGMA user_version = 3;
";

/// The mail that Gmail shows in its primary tab. The next sync fills this in, and gets the newest
/// mail of every tab; copies from before hold the newest mail of the whole inbox.
const ADD_PRIMARY_TAB: &str = "
CREATE TABLE primary_tab (
    message_id TEXT PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE
) WITHOUT ROWID;
DELETE FROM meta WHERE key = 'complete';
PRAGMA user_version = 4;
";

/// Version 4 got old forum mail without noticing that it belongs in the primary tab.
const DROP_UNSORTED: &str = "
DELETE FROM messages WHERE id NOT IN (SELECT message_id FROM primary_tab)
    AND id IN (SELECT message_id FROM message_labels WHERE label_id = 'CATEGORY_FORUMS');
DELETE FROM meta WHERE key = 'complete';
PRAGMA user_version = 5;
";

/// Conversations of which every message is here, and not only those in the inbox.
const ADD_THREADS: &str = "
CREATE TABLE whole_threads (thread_id TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE INDEX messages_by_thread ON messages (thread_id);
PRAGMA user_version = 6;
";

/// Files were stored without the part of the message they are, and pictures of the text not at all.
/// This gets those messages again; until then they can be read as before.
const ADD_PARTS: &str = "
UPDATE bodies SET files = NULL WHERE files != '[]' OR html LIKE '%cid:%';
PRAGMA user_version = 9;
";

/// Tells which texts are here without going through the texts themselves, which are most of the
/// database.
const ADD_KINDS: &str = "
CREATE INDEX bodies_kind ON bodies (message_id, html IS NOT NULL, files IS NOT NULL);
PRAGMA user_version = 14;
";

/// The messages of the conversations in the inbox. Drafts are not messages yet.
const IN_CONVERSATIONS: &str = "
    m.thread_id IN (
        SELECT t.thread_id FROM messages t
        JOIN message_labels i ON i.message_id = t.id AND i.label_id = 'INBOX'
        WHERE t.id NOT IN (SELECT message_id FROM found WHERE listed = 0)
        AND NOT EXISTS (
            SELECT 1 FROM message_labels g
            WHERE g.message_id = t.id AND g.label_id IN ('SPAM', 'TRASH')))
    AND NOT EXISTS (
        SELECT 1 FROM message_labels h
        WHERE h.message_id = m.id AND h.label_id IN ('DRAFT', 'SPAM', 'TRASH'))";
/// Conversations to download completely, ahead of time: the newest in the inbox. Of mail that the
/// user went looking for, further down, the text follows after all that. Elsewhere only what they
/// stop at is downloaded.
const AHEAD: &str = "
    m.thread_id IN (
        SELECT t.thread_id FROM messages t
        JOIN message_labels i ON i.message_id = t.id AND i.label_id = 'INBOX'
        WHERE t.id NOT IN (SELECT message_id FROM found))";

/// What a list shows of one message.
#[derive(Default)]
pub struct Summary {
    pub id: String,
    pub thread_id: String,
    /// Milliseconds since 1970.
    pub date: i64,
    pub sender: String,
    pub address: String,
    pub subject: String,
    pub snippet: String,
    /// Gmail's own label ids, such as `UNREAD` or `CATEGORY_UPDATES`.
    pub label_ids: Vec<String>,
    /// Gmail shows it in the primary tab, whatever its labels say.
    pub primary: bool,
    /// The names of the labels the user made.
    pub labels: Vec<String>,
    /// The message itself is downloaded after the list.
    pub has_body: bool,
    pub has_html: bool,
    /// New messages in its conversation stay out of the inbox.
    pub muted: bool,
}

pub struct Store {
    pub(crate) db: Connection,
}

/// Whether the mail here is of this account. Nobody's never is.
pub(crate) fn is_mailbox_of(db: &Connection, account: Option<&str>) -> rusqlite::Result<bool> {
    let now: Option<String> = db
        .query_row("SELECT value FROM meta WHERE key = 'account'", [], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(now.is_some() && now.as_deref() == account)
}

/// Saves messages as Gmail has them, except for what waits to change them there.
pub(crate) fn put(change: &Connection, messages: &[Message], listed: bool) -> rusqlite::Result<()> {
    let mut new = vec![];
    for message in messages {
        if listed {
            change.execute("DELETE FROM found WHERE message_id = ?1", [&message.id])?;
        }
        let is_new = !change
            .prepare_cached("SELECT 1 FROM messages WHERE id = ?1")?
            .exists([&message.id])?;
        if is_new {
            new.push(&*message.id);
        }
        // Not a replacement: the body stays, and a message's text never changes.
        change.execute(
            "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet, recipients,
                 headers)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (id) DO UPDATE SET stale = 0, recipients = excluded.recipients,
                 headers = excluded.headers",
            params![
                message.id,
                message.thread_id,
                message.date,
                message.sender,
                message.address,
                message.subject,
                message.snippet,
                serde_json::to_string(&message.recipients).expect("plain data"),
                drafts::write_headers(&message.headers),
            ],
        )?;
        change.execute(
            "DELETE FROM message_labels WHERE message_id = ?1",
            [&message.id],
        )?;
        insert_labels(change, &message.id, &message.labels)?;
        if !listed && is_new && message.labels.iter().any(|label| label == "INBOX") {
            change.execute("INSERT INTO found (message_id) VALUES (?1)", [&message.id])?;
        }
    }
    let ids: Vec<_> = messages.iter().map(|message| &*message.id).collect();
    changes::keep(change, &ids)?;
    changes::keep_muted(change, &new)?;
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let failed = |error: std::io::Error| {
            crate::Error::Other(format!("Can't open {}: {error}", path.display()))
        };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(failed)?;
            // SQLite gives its side files the same access as the folder and database allow.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
                    .map_err(failed)?;
            }
        }
        Self::prepare(Connection::open(path)?)
    }

    pub(crate) fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        // Deleted mail should not linger in the file.
        db.pragma_update(None, "secure_delete", true)?;
        // Immediate, so that two connections opening at once do not both create the tables.
        let create = db.transaction_with_behavior(Immediate)?;
        let version: i64 = create.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            create.execute_batch(SCHEMA)?;
        }
        if version < 2 {
            create.execute_batch(ADD_READ_HERE)?;
        }
        if version < 3 {
            create.execute_batch(ADD_DETAILS)?;
        }
        if version < 4 {
            create.execute_batch(ADD_PRIMARY_TAB)?;
        }
        if version < 5 {
            create.execute_batch(DROP_UNSORTED)?;
        }
        if version < 6 {
            create.execute_batch(ADD_THREADS)?;
        }
        if version < 7 {
            create.execute_batch(changes::ADD_CHANGES)?;
        }
        if version < 8 {
            create.execute_batch(search::ADD_SEARCH)?;
            create.pragma_update(None, "user_version", 8)?;
        }
        if version < 9 {
            create.execute_batch(ADD_PARTS)?;
        }
        if version < 10 {
            create.execute_batch(changes::ADD_MUTED)?;
        }
        if version < 11 {
            create.execute_batch(places::ADD_PLACES)?;
        }
        if version < 12 {
            create.execute_batch(drafts::ADD_WRITING)?;
            create.pragma_update(None, "user_version", 12)?;
        }
        if version < 13 {
            create.execute_batch(outbox::ADD_SEND_AT)?;
        }
        if version < 14 {
            create.execute_batch(ADD_KINDS)?;
            create.execute_batch(search::ADD_PREFIXES)?;
        }
        create.commit()?;
        Ok(Self { db })
    }

    /// The messages in the inbox, newest first.
    pub fn inbox(&self) -> Result<Vec<Summary>> {
        self.summaries(
            "m.id IN (SELECT message_id FROM message_labels WHERE label_id = 'INBOX')
             AND m.id NOT IN (SELECT message_id FROM found WHERE listed = 0)",
            [],
        )
    }

    /// The conversations in the inbox, the one with the newest message first. Each has all its
    /// messages that are here, oldest first.
    pub fn conversations(&self) -> Result<Vec<Vec<Summary>>> {
        let mut found: Vec<Vec<Summary>> = vec![];
        let mut places: HashMap<String, usize> = HashMap::new();
        for summary in self.summaries(IN_CONVERSATIONS, [])? {
            let place = *places.entry(summary.thread_id.clone()).or_insert_with(|| {
                found.push(vec![]);
                found.len() - 1
            });
            found[place].push(summary);
        }
        for conversation in &mut found {
            conversation.reverse();
        }
        Ok(found)
    }

    /// One conversation, oldest message first. Also if it is not in the inbox.
    pub fn conversation(&self, thread_id: &str) -> Result<Vec<Summary>> {
        self.conversation_in(thread_id, places::Shelf::Mail)
    }

    /// The conversation that a message is in, if it is here.
    pub fn thread_of(&self, message_id: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .prepare_cached("SELECT thread_id FROM messages WHERE id = ?1")?
            .query_row([message_id], |row| row.get(0))
            .optional()?)
    }

    /// Whether the list of the inbox has this conversation.
    pub fn in_inbox(&self, thread_id: &str) -> Result<bool> {
        // The same as `IN_CONVERSATIONS`, without going through the whole inbox. `CROSS` has it
        // begin with the conversation, which is small.
        Ok(self
            .db
            .prepare_cached(
                "SELECT 1 FROM messages t
                 CROSS JOIN message_labels i ON i.message_id = t.id AND i.label_id = 'INBOX'
                 WHERE t.thread_id = ?1
                 AND t.id NOT IN (SELECT message_id FROM found WHERE listed = 0)
                 AND NOT EXISTS (
                     SELECT 1 FROM message_labels g
                     WHERE g.message_id = t.id AND g.label_id IN ('SPAM', 'TRASH'))
                 AND EXISTS (
                     SELECT 1 FROM messages m WHERE m.thread_id = ?1
                     AND NOT EXISTS (
                         SELECT 1 FROM message_labels h
                         WHERE h.message_id = m.id AND h.label_id IN ('DRAFT', 'SPAM', 'TRASH')))",
            )?
            .exists([thread_id])?)
    }

    pub(crate) fn summaries(
        &self,
        which: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<Summary>> {
        let mut query = self.db.prepare_cached(&format!(
            // Each of the others is looked up for its message. Joining them had SQLite sort the texts
            // along, which took nearly all of the time.
            "SELECT m.id, m.date, m.sender, m.address, m.subject, m.snippet,
                    (SELECT group_concat(l.label_id, char(31)) FROM message_labels l
                     WHERE l.message_id = m.id),
                    (SELECT group_concat(n.name, char(31)) FROM message_labels l
                     CROSS JOIN labels n ON n.id = l.label_id WHERE l.message_id = m.id),
                    (SELECT b.html IS NOT NULL FROM bodies b INDEXED BY bodies_kind
                     WHERE b.message_id = m.id),
                    EXISTS (SELECT 1 FROM primary_tab p WHERE p.message_id = m.id),
                    m.thread_id, m.thread_id IN (SELECT thread_id FROM muted)
             FROM messages m
             WHERE {which}
             ORDER BY m.date DESC, m.id DESC",
        ))?;
        let split = |joined: Option<String>| -> Vec<String> {
            joined.map_or_default(|joined| joined.split('\u{1f}').map(Into::into).collect())
        };
        let rows = query.query_map(params, |row| {
            let has_html: Option<bool> = row.get(8)?;
            Ok(Summary {
                id: row.get(0)?,
                date: row.get(1)?,
                sender: row.get(2)?,
                address: row.get(3)?,
                subject: row.get(4)?,
                snippet: row.get(5)?,
                label_ids: split(row.get(6)?),
                labels: split(row.get(7)?),
                has_body: has_html.is_some(),
                has_html: has_html.unwrap_or_default(),
                primary: row.get(9)?,
                thread_id: row.get(10)?,
                muted: row.get(11)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn has_thread(&self, thread_id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM messages WHERE thread_id = ?1")?
            .exists([thread_id])?)
    }

    /// Conversations in the inbox that may have more messages than are here, newest first.
    pub(crate) fn partial_threads(&self, limit: usize) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.thread_id FROM messages m
             JOIN message_labels l ON l.message_id = m.id AND l.label_id = 'INBOX'
             WHERE m.thread_id NOT IN (SELECT thread_id FROM whole_threads)
             AND m.id NOT IN (SELECT message_id FROM found)
             GROUP BY m.thread_id ORDER BY max(m.date) DESC LIMIT ?1",
        )?;
        let ids = query.query_map([limit as i64], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Every message of this conversation is here.
    pub fn is_whole(&self, thread_id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM whole_threads WHERE thread_id = ?1")?
            .exists([thread_id])?)
    }

    /// Unless they are gone.
    pub(crate) fn set_whole(&mut self, threads: &[String]) -> Result<()> {
        let change = self.db.transaction()?;
        for thread in threads {
            change
                .prepare_cached(
                    "INSERT OR IGNORE INTO whole_threads
                     SELECT ?1 WHERE EXISTS (SELECT 1 FROM messages WHERE thread_id = ?1)",
                )?
                .execute([thread])?;
        }
        change.commit()?;
        Ok(())
    }

    /// The HTML and plain text versions of a message. `None` if it is not stored.
    pub fn body(&self, id: &str) -> Result<Option<(Option<String>, Option<String>)>> {
        Ok(self
            .db
            .prepare_cached("SELECT html, text FROM bodies WHERE message_id = ?1")?
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?)
    }

    /// Who a message went to and what is attached, as far as it is downloaded.
    pub fn details(&self, id: &str) -> Result<(Recipients, Vec<File>)> {
        let found: Option<(String, Option<String>)> = self
            .db
            .prepare_cached(
                "SELECT m.recipients, b.files FROM messages m
                 LEFT JOIN bodies b ON b.message_id = m.id WHERE m.id = ?1",
            )?
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let (recipients, files) = found.unwrap_or_default();
        Ok((
            serde_json::from_str(&recipients).unwrap_or_default(),
            files
                .and_then(|files| serde_json::from_str(&files).ok())
                .unwrap_or_default(),
        ))
    }

    /// The address of the mailbox this is a copy of.
    pub fn account(&self) -> Result<Option<String>> {
        self.meta("account")
    }

    pub(crate) fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub(crate) fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            [key, value],
        )?;
        Ok(())
    }

    /// Whether images from the web show without asking. The app keeps this choice with its settings
    /// now, and asks here only for one from before.
    pub fn shows_images(&self) -> Result<bool> {
        Ok(self.meta("images")?.is_some())
    }

    pub fn set_shows_images(&self, shown: bool) -> Result<()> {
        match shown {
            true => self.set_meta("images", "always"),
            false => self.clear_meta("images"),
        }
    }

    pub(crate) fn clear_meta(&self, key: &str) -> Result<()> {
        self.db.execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    /// How many rows this connection has written, to compare with later.
    pub(crate) fn total_changes(&self) -> u64 {
        self.db.total_changes()
    }

    /// Stored, and not waiting to be downloaded again.
    pub(crate) fn is_current(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM messages WHERE id = ?1 AND stale = 0")?
            .exists([id])?)
    }

    /// The same, and part of the list that a sync made.
    pub(crate) fn is_listed(&self, id: &str) -> Result<bool> {
        let found = "SELECT 1 FROM found WHERE message_id = ?1 AND listed = 0";
        Ok(self.is_current(id)? && !self.db.prepare_cached(found)?.exists([id])?)
    }

    pub(crate) fn has_message(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM messages WHERE id = ?1")?
            .exists([id])?)
    }

    pub(crate) fn save(&mut self, messages: &[Message]) -> Result<()> {
        self.save_from(messages, true, None, &|| true).map(drop)
    }

    /// Asks `is_fresh` when nobody else can write any more, and saves nothing if it says no. An
    /// answer from before a change would undo the change here once it is no longer in the queue.
    /// Like everything that runs beside the sync, this has to say whose mail it is: the user may
    /// have signed out since, and then nothing is saved.
    pub(crate) fn save_if(
        &mut self,
        messages: &[Message],
        account: Option<&str>,
        is_fresh: &dyn Fn() -> bool,
    ) -> Result<bool> {
        self.save_from(messages, true, Some(account), is_fresh)
    }

    /// Saves what a search brought here. The list of the inbox stays as it is, because a single
    /// message from years ago would leave a gap in it.
    pub(crate) fn save_found(
        &mut self,
        messages: &[Message],
        account: Option<&str>,
        is_fresh: &dyn Fn() -> bool,
    ) -> Result<bool> {
        self.save_from(messages, false, Some(account), is_fresh)
    }

    fn save_from(
        &mut self,
        messages: &[Message],
        listed: bool,
        account: Option<Option<&str>>,
        is_fresh: &dyn Fn() -> bool,
    ) -> Result<bool> {
        // Immediate, because it reads before it writes, and others may write in between.
        let change = self.db.transaction_with_behavior(Immediate)?;
        if !is_fresh() {
            return Ok(false);
        }
        if let Some(account) = account
            && !is_mailbox_of(&change, account)?
        {
            return Ok(true);
        }
        put(&change, messages, listed)?;
        change.commit()?;
        Ok(true)
    }

    /// Does all of this at once, or nothing if it fails. Others neither see half of it nor write
    /// in between.
    pub(crate) fn at_once<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let change = Transaction::new_unchecked(&self.db, Immediate)?;
        let done = work()?;
        change.commit()?;
        Ok(done)
    }

    /// Notes what is in Gmail's primary tab, from a list of its newest mail. `all` says that the
    /// list has everything; otherwise mail older than the list stays as it was. Tells whether
    /// anything moved.
    pub(crate) fn set_primary(&mut self, ids: &[String], all: bool) -> Result<bool> {
        // Immediate, because it reads before it writes, and others may write in between.
        let change = self.db.transaction_with_behavior(Immediate)?;
        change.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS listed (id TEXT PRIMARY KEY) WITHOUT ROWID;
             DELETE FROM listed;",
        )?;
        for id in ids {
            change
                .prepare_cached("INSERT OR IGNORE INTO listed VALUES (?1)")?
                .execute([id])?;
        }
        let since: Option<i64> = match all {
            true => Some(i64::MIN),
            false => change.query_row(
                "SELECT min(date) FROM messages WHERE id IN (SELECT id FROM listed)",
                [],
                |row| row.get(0),
            )?,
        };
        let left = change.execute(
            "DELETE FROM primary_tab WHERE message_id NOT IN (SELECT id FROM listed)
             AND message_id IN (SELECT id FROM messages WHERE date >= ?1)",
            [since],
        )?;
        let joined = change.execute(
            "INSERT OR IGNORE INTO primary_tab
             SELECT id FROM messages WHERE id IN (SELECT id FROM listed)",
            [],
        )?;
        change.commit()?;
        Ok(left + joined > 0)
    }

    /// Does nothing for messages that were deleted, or signed out of, in the meantime.
    pub(crate) fn save_contents(&mut self, contents: &[Content]) -> Result<()> {
        let change = self.db.transaction()?;
        for content in contents {
            change.execute(
                "INSERT OR REPLACE INTO bodies (message_id, html, text, files)
                 SELECT id, ?2, ?3, ?4 FROM messages WHERE id = ?1",
                params![
                    content.id,
                    content.html,
                    content.text,
                    serde_json::to_string(&content.files).expect("plain data")
                ],
            )?;
        }
        change.commit()?;
        Ok(())
    }

    /// Messages to show whose text or attachments are not here yet, newest first.
    pub(crate) fn without_body(&self, limit: usize) -> Result<Vec<String>> {
        self.without_body_in(AHEAD, limit)
    }

    /// The same for the rest of the inbox list. Without its text a message opens only as fast as
    /// Gmail answers.
    pub(crate) fn older_without_body(&self, limit: usize) -> Result<Vec<String>> {
        self.without_body_in("1", limit)
    }

    fn without_body_in(&self, which: &str, limit: usize) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(&format!(
            "SELECT m.id FROM messages m
             WHERE NOT EXISTS (
                 SELECT 1 FROM bodies b INDEXED BY bodies_kind
                 WHERE b.message_id = m.id AND b.files IS NOT NULL)
             AND {IN_CONVERSATIONS} AND {which}
             ORDER BY m.date DESC, m.id DESC LIMIT ?1",
        ))?;
        let ids = query.query_map([limit as i64], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether the conversation of this message is in the primary tab.
    pub(crate) fn is_primary(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT 1 FROM messages o JOIN primary_tab p ON p.message_id = o.id
                 WHERE o.thread_id = (SELECT thread_id FROM messages WHERE id = ?1)",
            )?
            .exists([id])?)
    }

    /// Those of these messages that the user should hear about.
    pub(crate) fn news(&self, ids: &[String]) -> Result<Vec<NewMail>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, sender, subject, snippet FROM messages
             WHERE id = ?1
             AND thread_id NOT IN (SELECT thread_id FROM muted)
             AND EXISTS (SELECT 1 FROM message_labels WHERE message_id = ?1 AND label_id = 'INBOX')
             AND EXISTS (SELECT 1 FROM message_labels WHERE message_id = ?1 AND label_id = 'UNREAD')",
        )?;
        let mut news = vec![];
        for id in ids {
            let found = query.query_row([id], |row| {
                Ok(NewMail {
                    id: row.get(0)?,
                    sender: row.get(1)?,
                    subject: row.get(2)?,
                    snippet: row.get(3)?,
                })
            });
            news.extend(found.optional()?);
        }
        Ok(news)
    }

    /// What Gmail says happened to a message. What the user did here since counts more.
    pub(crate) fn add_labels(&self, id: &str, labels: &[String]) -> Result<()> {
        if labels.iter().any(|label| label == "INBOX") {
            // Back in the inbox, so it belongs in the list like new mail.
            self.db
                .execute("DELETE FROM found WHERE message_id = ?1", [id])?;
        }
        for label in labels {
            self.db.execute(
                "INSERT OR IGNORE INTO message_labels (message_id, label_id)
                 SELECT ?1, ?2 WHERE NOT EXISTS (
                     SELECT 1 FROM changes WHERE message_id = ?1 AND label_id = ?2)",
                [id, label],
            )?;
        }
        Ok(())
    }

    pub(crate) fn remove_labels(&self, id: &str, labels: &[String]) -> Result<()> {
        for label in labels {
            self.db.execute(
                "DELETE FROM message_labels WHERE message_id = ?1 AND label_id = ?2
                 AND NOT EXISTS (
                     SELECT 1 FROM changes WHERE message_id = ?1 AND label_id = ?2)",
                [id, label],
            )?;
        }
        Ok(())
    }

    pub(crate) fn knows_label(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM labels WHERE id = ?1")?
            .exists([id])?)
    }

    pub(crate) fn delete(&self, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM messages WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Keeps everything readable, but has the next full sync download or drop it.
    pub(crate) fn mark_all_stale(&self) -> Result<()> {
        self.db.execute_batch(
            "UPDATE messages SET stale = 1;
             DELETE FROM whole_threads;
             DELETE FROM places;",
        )?;
        Ok(())
    }

    /// Keeps what has a change that Gmail does not know yet, or the change would go with it. Also
    /// what is muted, which is not in the inbox, so that the user can still find and unmute it.
    pub(crate) fn delete_stale(&self) -> Result<()> {
        self.db.execute(
            "DELETE FROM messages WHERE stale = 1
             AND id NOT IN (SELECT message_id FROM changes)
             AND thread_id NOT IN (SELECT thread_id FROM muted)",
            [],
        )?;
        Ok(())
    }

    /// Remembers the names of the labels the user made; Gmail's own are known by id. Tells
    /// whether any is different. Labels that Gmail does not have yet stay. Does nothing if the mail
    /// of this account was deleted meanwhile, by signing out.
    pub(crate) fn set_label_names(
        &mut self,
        labels: &[Label],
        account: Option<&str>,
    ) -> Result<bool> {
        let change = self.db.transaction_with_behavior(Immediate)?;
        if !is_mailbox_of(&change, account)? {
            return Ok(false);
        }
        let known = |db: &Connection| -> rusqlite::Result<Vec<(String, String)>> {
            let mut query = db.prepare_cached("SELECT id, name FROM labels ORDER BY id")?;
            let labels = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            labels.collect()
        };
        let before = known(&change)?;
        change.execute("DELETE FROM labels WHERE id NOT LIKE 'new:%'", [])?;
        for label in labels
            .iter()
            .filter(|label| label.kind.as_deref() == Some("user"))
        {
            change.execute(
                "INSERT INTO labels (id, name) VALUES (?1, ?2)",
                [&label.id, &label.name],
            )?;
        }
        let changed = known(&change)? != before;
        change.commit()?;
        Ok(changed)
    }

    /// Labels whose names are their ids.
    pub(crate) fn name_labels(&self, names: &[String]) -> Result<()> {
        for name in names {
            self.db
                .execute("INSERT OR IGNORE INTO labels VALUES (?1, ?1)", [name])?;
        }
        Ok(())
    }

    /// Forgets the whole mailbox. Drafts have to go on their own, because signing in to another
    /// mailbox should not lose any.
    pub(crate) fn clear(&mut self) -> Result<()> {
        // What is deleted is also overwritten, whatever becomes of the cleaning below.
        self.db.pragma_update(None, "secure_delete", true)?;
        let change = self.db.transaction_with_behavior(Immediate)?;
        change.execute_batch(&format!(
            "{}
             DELETE FROM messages;
             DELETE FROM whole_threads;
             DELETE FROM muted;
             DELETE FROM places;
             DELETE FROM labels;
             DELETE FROM meta;",
            search::CLEAR
        ))?;
        change.commit()?;
        // The mail is gone. A reader can delay these two, which only make the file small and empty
        // the log; closing the app finishes the job.
        let _ = self.db.execute_batch("VACUUM");
        let _ = self
            .db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        Ok(())
    }
}

fn insert_labels(db: &Connection, id: &str, labels: &[String]) -> rusqlite::Result<()> {
    let mut insert = db.prepare_cached(
        "INSERT OR IGNORE INTO message_labels (message_id, label_id) VALUES (?1, ?2)",
    )?;
    for label in labels {
        insert.execute([id, label])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_from_an_older_version_stays_readable_and_is_completed() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(ADD_READ_HERE).unwrap();
        db.execute_batch(
            "INSERT INTO messages VALUES ('a', 't', 1, 'Bo', 'bo@x.example', 'Hi', 'Hello', 0);
             INSERT INTO message_labels VALUES ('a', 'INBOX');
             INSERT INTO bodies VALUES ('a', NULL, 'Hello there');
             INSERT INTO read_here VALUES ('a');
             INSERT INTO meta VALUES ('history', '7'), ('account', 'me@x.example');",
        )
        .unwrap();
        let store = Store::prepare(db).unwrap();
        assert!(store.inbox().unwrap()[0].has_body);
        assert_eq!(store.body("a").unwrap().unwrap().1.unwrap(), "Hello there");
        assert_eq!(store.details("a").unwrap(), Default::default());
        // Both the list and the text are asked for again.
        assert_eq!(store.meta("history").unwrap(), None);
        assert!(!store.is_current("a").unwrap());
        assert_eq!(store.without_body(9).unwrap(), ["a"]);
        // Gmail still has to hear that it was read.
        assert!(store.has_unsent().unwrap());
        store.add_labels("a", &["UNREAD".into()]).unwrap();
        assert_eq!(store.inbox().unwrap()[0].label_ids, ["INBOX"]);
    }

    #[test]
    fn what_gmail_says_does_not_undo_a_change_that_waits() {
        let mut store = Store::prepare(Connection::open_in_memory().unwrap()).unwrap();
        let as_gmail_has_it = [Message {
            id: "a".into(),
            thread_id: "t".into(),
            date: 1,
            sender: String::new(),
            address: String::new(),
            subject: String::new(),
            snippet: String::new(),
            labels: vec!["INBOX".into()],
            ..Message::default()
        }];
        // An answer from before a change that was sent meanwhile.
        assert!(!store.save_if(&as_gmail_has_it, None, &|| false).unwrap());
        store.save(&as_gmail_has_it).unwrap();
        store.change("t", &crate::Act::Star(true)).unwrap();
        let undo = store.change("t", &crate::Act::Archive).unwrap();
        // Downloaded again, and from the history.
        store.save(&as_gmail_has_it).unwrap();
        store.add_labels("a", &["INBOX".into()]).unwrap();
        assert!(store.conversations().unwrap().is_empty());
        store.undo(&undo).unwrap();
        store
            .remove_labels("a", &["INBOX".into(), "STARRED".into()])
            .unwrap();
        assert_eq!(store.inbox().unwrap()[0].label_ids, ["INBOX", "STARRED"]);
    }

    #[test]
    fn files_from_an_older_version_are_described_again() {
        let db = Connection::open_in_memory().unwrap();
        let steps = [
            SCHEMA,
            ADD_READ_HERE,
            ADD_DETAILS,
            ADD_PRIMARY_TAB,
            DROP_UNSORTED,
            ADD_THREADS,
        ];
        db.execute_batch(&steps.concat()).unwrap();
        for (id, html, files) in [
            ("files", "", r#"[{"name":"a.pdf","bytes":1}]"#),
            ("picture", "<img src='CID:a'>", "[]"),
            ("neither", "<b>", "[]"),
        ] {
            db.execute(
                "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
                 VALUES (?1, ?1, 1, '', '', '', '')",
                [id],
            )
            .unwrap();
            insert_labels(&db, id, &["INBOX".into()]).unwrap();
            db.execute(
                "INSERT INTO bodies (message_id, html, files) VALUES (?1, ?2, ?3)",
                [id, html, files],
            )
            .unwrap();
        }
        let store = Store::prepare(db).unwrap();
        assert_eq!(store.without_body(9).unwrap(), ["picture", "files"]);
        assert!(store.body("files").unwrap().is_some());
    }

    #[test]
    fn lists_start_out_unknown_in_a_copy_from_before_there_were_places() {
        let db = Connection::open_in_memory().unwrap();
        let steps = [
            SCHEMA,
            ADD_READ_HERE,
            ADD_DETAILS,
            ADD_PRIMARY_TAB,
            DROP_UNSORTED,
            ADD_THREADS,
            changes::ADD_CHANGES,
            search::ADD_SEARCH,
            ADD_PARTS,
        ];
        db.execute_batch(&steps.concat()).unwrap();
        for (date, id, label) in [
            (1, "old", "INBOX"),
            (2, "sent", "SENT"),
            (3, "new", "INBOX"),
        ] {
            db.execute(
                "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
                 VALUES (?1, ?1, ?2, '', '', '', '')",
                params![id, date],
            )
            .unwrap();
            insert_labels(&db, id, &[label.into()]).unwrap();
        }
        db.execute_batch(
            "INSERT INTO found VALUES ('old');
             INSERT INTO meta VALUES ('history', '7'), ('complete', '1');",
        )
        .unwrap();
        let store = Store::prepare(db).unwrap();
        // What a search found is still not in the inbox list, and nothing is downloaded again.
        assert_eq!(store.inbox().unwrap().len(), 1);
        assert_eq!(store.conversations().unwrap()[0][0].id, "new");
        assert_eq!(store.without_body(9).unwrap(), ["new"]);
        assert_eq!(store.meta("history").unwrap().unwrap(), "7");
        assert!(store.is_current("old").unwrap());
        let sent = store.listing(&places::Place::Sent, 9, false).unwrap();
        assert!(sent.unknown && sent.loose && sent.rows.len() == 1);
    }

    #[test]
    fn a_short_list_of_the_primary_tab_leaves_older_mail_alone() {
        let mut store = Store::prepare(Connection::open_in_memory().unwrap()).unwrap();
        for (date, id) in ["old", "mid", "new"].iter().enumerate() {
            store
                .db
                .execute(
                    "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
                     VALUES (?1, 't', ?2, '', '', '', '')",
                    params![id, date as i64],
                )
                .unwrap();
            insert_labels(&store.db, id, &["INBOX".into()]).unwrap();
        }
        let primary = |store: &Store| -> Vec<String> {
            let inbox = store.inbox().unwrap().into_iter();
            inbox.filter(|row| row.primary).map(|row| row.id).collect()
        };
        let ids = |ids: &[&str]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert!(
            store
                .set_primary(&ids(&["new", "old", "unknown"]), true)
                .unwrap()
        );
        assert_eq!(primary(&store), ["new", "old"]);
        assert!(store.set_primary(&ids(&["mid"]), false).unwrap());
        assert_eq!(primary(&store), ["mid", "old"]);
        assert!(!store.set_primary(&ids(&["mid"]), false).unwrap());
        assert!(store.set_primary(&[], true).unwrap());
        assert!(primary(&store).is_empty());
    }

    /// `in_inbox` asks about one conversation in another way than the list is made, only to be faster.
    #[test]
    fn a_conversation_is_in_the_inbox_exactly_if_the_list_has_it() {
        let store = Store::in_memory().unwrap();
        let labels = ["INBOX", "DRAFT", "SPAM", "TRASH"];
        let mut threads = vec![];
        for combination in 0..256 * 3 {
            let thread = format!("t{combination}");
            for message in 0..2 {
                let id = format!("{thread}-{message}");
                let insert =
                    "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
                              VALUES (?1, ?2, ?3, '', '', '', '')";
                store
                    .db
                    .execute(insert, params![id, thread, message as i64])
                    .unwrap();
                let has = |(ix, _): &(usize, &&str)| combination >> (message * 4 + ix) & 1 == 1;
                let has = labels.iter().enumerate().filter(has);
                let has: Vec<String> = has.map(|(_, label)| (*label).to_owned()).collect();
                insert_labels(&store.db, &id, &has).unwrap();
            }
            // As it is, brought by a search, or brought by a search and listed since.
            if let listed @ 0..=1 = combination / 256 {
                let found = "INSERT INTO found (message_id, listed) VALUES (?1, ?2)";
                store
                    .db
                    .execute(found, params![format!("{thread}-0"), listed])
                    .unwrap();
            }
            threads.push(thread);
        }
        let list = store.conversations().unwrap();
        let list: std::collections::HashSet<_> = list
            .iter()
            .map(|parts| parts[0].thread_id.as_str())
            .collect();
        assert!(list.len() > 50 && list.len() < threads.len());
        for thread in &threads {
            let is_in = store.in_inbox(thread).unwrap();
            assert_eq!(is_in, list.contains(thread.as_str()), "{thread}");
        }
    }
}
