//! The mailbox beyond its newest inbox mail: Sent, Starred, labels and the others, and the older
//! part of the inbox. Nothing of it comes by itself. A list is filled a small part at a time, when
//! someone looks at it and reaches its end.
//!
//! For each list the store notes down to which date it is complete. Mail below that may be here
//! too, brought by a search or a conversation, but with holes, so it only counts while nothing
//! better can be had.

use std::{
    collections::HashSet,
    path::Path,
    sync::mpsc::{Receiver, RecvTimeoutError},
};

use rusqlite::{OptionalExtension as _, Row, TransactionBehavior, params};

use crate::{
    Error, Event, Result, Store, gmail::Gmail, message::Message, quota, store::Summary, sync,
};

/// `listed` marks mail that belongs in the inbox list although only its text is downloaded, and after all else.
/// `since` is the date in milliseconds down to which a list is complete.
pub(crate) const ADD_PLACES: &str = "
ALTER TABLE found ADD COLUMN listed INTEGER NOT NULL DEFAULT 0;
CREATE TABLE places (place TEXT PRIMARY KEY, since INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX messages_by_date ON messages (date);
PRAGMA user_version = 11;
";

/// Asked for, but nothing is certain yet.
const NOT_YET: i64 = i64::MAX;
/// Down to the first message there ever was.
const ALL_OF_IT: i64 = i64::MIN;

/// How many messages one part has at most. With the list that is 505 of the 6,000 units that Gmail
/// allows in a minute.
const PART: usize = 25;
/// How many lists of 500 to go through for one part, if most of it is here already.
const LISTS: usize = 4;
/// More relabeled mail than this at once is not worth downloading one by one. The lists it may be
/// in start over instead.
const MOST_RELABELED: usize = 100;

const ALL: &str = "ALL";

/// The inbox tabs in the order of the app, as Gmail's search knows them. Mail that is also in the
/// primary tab counts for that one only.
const TABS: [&str; 4] = [
    "in:inbox category:primary",
    "in:inbox category:updates -category:primary",
    "in:inbox category:promotions -category:primary",
    "in:inbox {category:social category:forums} -category:primary",
];

/// A list of mail.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// The inbox: primary, updates, promotions, or social with forums.
    Tab(usize),
    Starred,
    Sent,
    Drafts,
    All,
    Spam,
    Trash,
    /// One of the user's labels, by its name.
    Label(String),
}

impl Default for Place {
    fn default() -> Self {
        Self::Tab(0)
    }
}

impl Place {
    /// Which messages of a conversation show here.
    pub fn shelf(&self) -> Shelf {
        match self {
            Self::Drafts => Shelf::Drafts,
            Self::Spam => Shelf::Spam,
            Self::Trash => Shelf::Trash,
            _ => Shelf::Mail,
        }
    }
}

/// Drafts, spam and trash are never mixed with other mail, also not in the same conversation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shelf {
    #[default]
    Mail,
    Drafts,
    Spam,
    Trash,
}

impl Shelf {
    fn condition(self) -> &'static str {
        match self {
            Self::Mail => {
                "NOT EXISTS (SELECT 1 FROM message_labels h WHERE h.message_id = m.id
                     AND h.label_id IN ('DRAFT', 'SPAM', 'TRASH'))"
            }
            Self::Drafts => {
                // Those thrown away are out at once. The message here may still be the one from
                // before the last save, so the conversation counts too if no other draft is in it.
                "EXISTS (SELECT 1 FROM message_labels h WHERE h.message_id = m.id
                     AND h.label_id = 'DRAFT')
                 AND NOT EXISTS (SELECT 1 FROM message_labels h WHERE h.message_id = m.id
                     AND h.label_id IN ('SPAM', 'TRASH'))
                 AND NOT EXISTS (SELECT 1 FROM drafts d WHERE d.gone_at IS NOT NULL
                     AND (d.gmail_message = m.id OR d.gmail_thread = m.thread_id
                         AND NOT EXISTS (SELECT 1 FROM drafts o
                             WHERE o.gmail_thread = d.gmail_thread AND o.gone_at IS NULL)))"
            }
            // Gmail's trash wins over its spam.
            Self::Spam => {
                "EXISTS (SELECT 1 FROM message_labels h WHERE h.message_id = m.id
                     AND h.label_id = 'SPAM')
                 AND NOT EXISTS (SELECT 1 FROM message_labels h WHERE h.message_id = m.id
                     AND h.label_id = 'TRASH')"
            }
            Self::Trash => {
                "EXISTS (SELECT 1 FROM message_labels h WHERE h.message_id = m.id
                     AND h.label_id = 'TRASH')"
            }
        }
    }
}

/// The top of a list, as far as it is on this Mac.
#[derive(Default)]
pub struct Listing {
    /// Conversations with the date they are listed by, which is that of their newest message in
    /// this place. Each has its oldest message first.
    pub rows: Vec<(i64, Vec<Summary>)>,
    /// More of them are here than were asked for.
    pub cut: bool,
    /// Mail may be missing in between, not only at the end.
    pub loose: bool,
    /// Gmail has nothing else in this place.
    pub whole: bool,
    /// Gmail was never asked for this place.
    pub unknown: bool,
}

impl Store {
    /// What Gmail and the notes about lists call a place. `None` for a label that is only here.
    fn place_id(&self, place: &Place) -> Result<Option<String>> {
        Ok(Some(match place {
            Place::Tab(ix) => format!("tab {ix}"),
            Place::Starred => "STARRED".into(),
            Place::Sent => "SENT".into(),
            Place::Drafts => "DRAFT".into(),
            Place::All => ALL.into(),
            Place::Spam => "SPAM".into(),
            Place::Trash => "TRASH".into(),
            Place::Label(name) => return self.label_named(name),
        }))
    }

    fn reach(&self, id: &str) -> Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT since FROM places WHERE place = ?1")?
            .query_row([id], |row| row.get(0))
            .optional()?)
    }

    /// Which messages are in a place that is not a part of the inbox, apart from the shelf.
    fn member(id: &str) -> &'static str {
        match id {
            ALL => "?1 = ?1",
            _ => {
                "EXISTS (SELECT 1 FROM message_labels l
                     WHERE l.message_id = m.id AND l.label_id = ?1)"
            }
        }
    }

    /// The newest conversations in a place, at most this many. With `loose` also what is known to
    /// have holes, which a place that was never asked for always is.
    pub fn listing(&self, place: &Place, most: usize, loose: bool) -> Result<Listing> {
        let nothing = Listing {
            loose: true,
            unknown: true,
            ..Listing::default()
        };
        let Some(id) = self.place_id(place)? else {
            return Ok(nothing);
        };
        let reach = self.reach(&id)?;
        let unknown = reach.is_none_or(|since| since == NOT_YET);
        let since = reach.filter(|_| !unknown).unwrap_or(ALL_OF_IT);
        let from = if loose { ALL_OF_IT } else { since };
        let shelf = place.shelf().condition();
        // In a place with little mail that is found first and sorted. In the others SQLite goes
        // back from today, and stops as soon as there is enough.
        let many = id == ALL
            || self
                .db
                .prepare_cached(
                    "SELECT count(*) > 5000 FROM
                         (SELECT 1 FROM message_labels WHERE label_id = ?1 LIMIT 5001)",
                )?
                .query_row([&id], |row| row.get(0))?;
        let sql = match many {
            true => format!(
                "SELECT m.thread_id, m.date FROM messages m INDEXED BY messages_by_date
                 WHERE m.date >= ?2 AND {} AND {shelf} ORDER BY m.date DESC",
                Self::member(&id)
            ),
            false => format!(
                "SELECT m.thread_id, m.date FROM message_labels l
                 CROSS JOIN messages m ON m.id = l.message_id
                 WHERE l.label_id = ?1 AND m.date >= ?2 AND {shelf} ORDER BY m.date DESC"
            ),
        };
        let mut query = self.db.prepare_cached(&sql)?;
        let mut messages = query.query(params![id, from])?;
        let mut threads: Vec<(String, i64)> = vec![];
        let mut known = HashSet::new();
        let mut cut = false;
        while let Some(row) = messages.next()? {
            let thread: String = row.get(0)?;
            if known.contains(&thread) {
                continue;
            }
            if threads.len() == most {
                cut = true;
                break;
            }
            known.insert(thread.clone());
            threads.push((thread, row.get(1)?));
        }
        let loose = threads.last().is_some_and(|(_, date)| *date < since);
        let ids: Vec<_> = threads.iter().map(|(id, _)| id).collect();
        let ids = serde_json::to_string(&ids).expect("plain data");
        let mut parts = std::collections::HashMap::<String, Vec<Summary>>::new();
        let which = format!("m.thread_id IN (SELECT value FROM json_each(?1)) AND {shelf}");
        for summary in self.summaries(&which, [ids])? {
            let thread = parts.entry(summary.thread_id.clone()).or_default();
            thread.push(summary);
        }
        let rows = threads.into_iter().filter_map(|(thread, date)| {
            let mut parts = parts.remove(&thread)?;
            parts.reverse();
            Some((date, parts))
        });
        Ok(Listing {
            rows: rows.collect(),
            cut,
            loose: loose || unknown,
            whole: !unknown && since == ALL_OF_IT,
            unknown,
        })
    }

    /// The date that a conversation is listed by in a place. `None` if it is not there.
    pub fn listed_by(&self, place: &Place, thread_id: &str) -> Result<Option<i64>> {
        if let Place::Tab(_) = place {
            return Ok(None);
        }
        let Some(id) = self.place_id(place)? else {
            return Ok(None);
        };
        let sql = format!(
            "SELECT max(m.date) FROM messages m WHERE m.thread_id = ?2 AND {} AND {}",
            Self::member(&id),
            place.shelf().condition()
        );
        let date = |row: &Row| row.get(0);
        Ok(self
            .db
            .prepare_cached(&sql)?
            .query_row([&*id, thread_id], date)?)
    }

    /// The messages of a conversation that show on one shelf, oldest first.
    pub fn conversation_in(&self, thread_id: &str, shelf: Shelf) -> Result<Vec<Summary>> {
        let which = format!("m.thread_id = ?1 AND {}", shelf.condition());
        let mut found = self.summaries(&which, [thread_id])?;
        found.reverse();
        Ok(found)
    }

    /// Nothing will download the rest of this conversation unless someone asks for it.
    pub fn is_left_alone(&self, thread_id: &str) -> Result<bool> {
        Ok(!self.is_whole(thread_id)?
            && !self
                .db
                .prepare_cached(
                    // `CROSS`, or SQLite begins with the whole inbox.
                    "SELECT 1 FROM messages m
                     CROSS JOIN message_labels i ON i.message_id = m.id AND i.label_id = 'INBOX'
                     WHERE m.thread_id = ?1 AND m.id NOT IN (SELECT message_id FROM found)",
                )?
                .exists([thread_id])?)
    }

    fn date(&self, id: &str) -> Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT date FROM messages WHERE id = ?1")?
            .query_row([id], |row| row.get(0))
            .optional()?)
    }

    /// Notes how far a list goes, unless this is another mailbox by now.
    fn set_reach(&mut self, id: &str, since: i64, account: Option<&str>) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO places SELECT ?1, ?2
             WHERE EXISTS (SELECT 1 FROM meta WHERE key = 'account' AND value = ?3)",
            params![id, since, account],
        )?;
        Ok(())
    }

    /// These follow on the inbox list without a gap, so it shows them from now on.
    fn join_inbox(&mut self, ids: &[String], primary: bool) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let tab = match primary {
            true => "INSERT OR IGNORE INTO primary_tab SELECT id FROM messages WHERE id = ?1",
            false => "DELETE FROM primary_tab WHERE message_id = ?1",
        };
        for id in ids {
            change.prepare_cached(tab)?.execute([id])?;
            change
                .prepare_cached("UPDATE found SET listed = 1 WHERE message_id = ?1")?
                .execute([id])?;
        }
        change.commit()?;
        Ok(())
    }
}

/// The lists outside the inbox that someone looked at, and down to where new mail and changes have
/// to be kept for them.
pub(crate) struct Followed(Vec<(String, i64)>);

impl Followed {
    pub fn new(store: &Store) -> Result<Self> {
        let mut query = store
            .db
            .prepare_cached("SELECT place, since FROM places WHERE place NOT LIKE 'tab %'")?;
        let places = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(Self(places.collect::<rusqlite::Result<_>>()?))
    }

    /// A list would have a hole without this message.
    pub fn covers(&self, message: &Message) -> bool {
        let has = |label: &str| message.labels.iter().any(|other| other == label);
        self.0.iter().any(|(place, since)| {
            (*since == NOT_YET || message.date >= *since)
                && match place.as_str() {
                    ALL => !has("SPAM") && !has("TRASH"),
                    label => has(label),
                }
        })
    }

    /// The same as far as labels tell, for a message that is not here.
    pub fn may_cover(&self, added: &[String], removed: &[String]) -> bool {
        let out = ["SPAM", "TRASH"];
        let is_back = removed.iter().any(|label| out.contains(&&**label));
        let mut places = self.0.iter();
        places.any(|(place, _)| is_back || added.contains(place))
    }

    /// Gets the messages of a followed list that something happened to and that are not here.
    pub fn get(&self, gmail: &Gmail, store: &mut Store, ids: &[String]) -> Result<()> {
        if ids.len() > MOST_RELABELED {
            // Whoever looks at a list again finds what is missing.
            store
                .db
                .execute("DELETE FROM places WHERE place NOT LIKE 'tab %'", [])?;
            return Ok(());
        }
        let account = store.account()?;
        for batch in ids.chunks(PART) {
            let wanted = |message: &Message| self.covers(message);
            get(gmail, store, batch, account.as_deref(), &wanted)?;
        }
        Ok(())
    }
}

/// Gets messages and saves those that are wanted. Unlike what a sync saves, this leaves the inbox
/// list as it is.
fn get(
    gmail: &Gmail,
    store: &mut Store,
    ids: &[String],
    account: Option<&str>,
    is_wanted: &dyn Fn(&Message) -> bool,
) -> Result<()> {
    loop {
        let changes = gmail.changes_sent();
        let mut messages = gmail.summaries(ids)?;
        messages.retain(is_wanted);
        let labels: Vec<_> = messages.iter().flat_map(|it| it.labels.clone()).collect();
        sync::learn_labels(gmail, store, &labels)?;
        // Otherwise this may be from before a change, and would undo it here.
        if store.save_found(&messages, account, &|| gmail.changes_sent() == changes)? {
            return Ok(());
        }
    }
}

/// Gets the next part of a list, or with `top` what is new or missing at its start. Tells whether
/// Gmail has more.
pub(crate) fn load(gmail: &Gmail, store: &mut Store, place: &Place, top: bool) -> Result<bool> {
    let Some(id) = store.place_id(place)? else {
        return Ok(false);
    };
    let account = store.account()?;
    let account = account.as_deref();
    let reach = store.reach(&id)?;
    if reach == Some(ALL_OF_IT) && !top {
        return Ok(false);
    }
    if reach.is_none() {
        // From now on the sync keeps what arrives for this list. Before the question, or something
        // could arrive between the answer and the note below.
        store.set_reach(&id, NOT_YET, account)?;
    }
    let reach = reach.filter(|since| *since != NOT_YET);

    let (label, mut search) = match place {
        Place::Tab(ix) => (None, TABS[*ix].to_owned()),
        // Old chats are messages to Gmail.
        Place::All => (None, "-in:chats".to_owned()),
        _ => (Some(id.as_str()), String::new()),
    };
    if let Some(since) = reach.filter(|_| !top) {
        // The whole second again, because others of the same second may be missing.
        search = format!("{search} before:{}", since.div_euclid(1000) + 1);
    }
    let is_tab = matches!(place, Place::Tab(_));
    let mut news = false;
    let (mut passed, mut missing) = (vec![], vec![]);
    let (mut cut, mut ended) = (false, false);
    let mut page = None;
    for _ in 0..LISTS {
        let list = gmail.list(label, search.trim(), page.as_deref())?;
        for message in list.messages {
            if !store.is_current(&message.id)? {
                if missing.len() == PART {
                    cut = true;
                    break;
                }
                missing.push(message.id.clone());
            }
            // The inbox leaves out what is here from other places until its list gets there.
            news |= is_tab && !store.is_listed(&message.id)?;
            passed.push(message.id);
        }
        page = list.next_page_token;
        ended = page.is_none() && !cut;
        news |= !missing.is_empty();
        if top || cut || ended || news {
            break;
        }
    }
    if !missing.is_empty() {
        let units = quota::units(20, missing.len());
        // Not forever: during a first sync there is never any room.
        let most = gmail.meter.minute() / 6;
        gmail.meter.make_room(units, quota::LISTS, most);
        get(gmail, store, &missing, account, &|_| true)?;
    }
    if is_tab {
        store.join_inbox(&passed, *place == Place::Tab(0))?;
    }
    let mut last = None;
    for id in passed.iter().rev() {
        last = store.date(id)?;
        if last.is_some() {
            break;
        }
    }
    let since = match (reach, last) {
        _ if ended => ALL_OF_IT,
        // Too much is missing at the top, so the rest of the list hangs in the air.
        (_, Some(last)) if top && cut => last,
        (Some(since), Some(last)) => since.min(last),
        (since, last) => since.or(last).unwrap_or(NOT_YET),
    };
    store.set_reach(&id, since, account)?;
    Ok(since != ALL_OF_IT)
}

/// Asks for a part of a list.
pub(crate) struct More {
    pub place: Place,
    pub top: bool,
}

/// Fills lists until nobody is left to look at them.
pub(crate) fn fill(
    gmail: &Gmail,
    database: &Path,
    on_event: &dyn Fn(Event),
    asks: &Receiver<More>,
) {
    let Ok(mut store) = Store::open(database) else {
        return;
    };
    let mut next = None;
    loop {
        let Some(first) = next.take().or_else(|| asks.recv().ok()) else {
            return;
        };
        // Only the last list is still in front of anyone.
        let ask = asks.try_iter().last().unwrap_or(first);
        let mut tries = 0;
        let result = loop {
            let result = load(gmail, &mut store, &ask.place, ask.top);
            tries += 1;
            match &result {
                Err(error) if error.is_rate_limit() && tries < 4 => {
                    match asks.recv_timeout(gmail.meter.minute() / 12 * tries) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                        Ok(other) => {
                            next = Some(other);
                            break result;
                        }
                    }
                }
                _ => break result,
            }
        };
        on_event(Event::Listed {
            place: ask.place,
            result: result.map_err(|error| match error {
                Error::SignedOut => "Signed out".into(),
                error if error.is_rate_limit() => "Gmail is busy".into(),
                error => error.to_string(),
            }),
        });
    }
}
