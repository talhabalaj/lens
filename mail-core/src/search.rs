//! Finds mail: what is typed, the index over the mail on this Mac, and the same question to Gmail.
//!
//! Triggers note every message that changed in `search_queue`, whoever changed it, and a thread of
//! its own brings the index up to date from there. The index has no copy of the text, and none of
//! FTS5's own for prefixes: that would more than double its size to speed up one-letter searches.

#![expect(
    clippy::string_slice,
    reason = "the places come from the same text, and a test tries hostile ones"
)]

use std::{
    ops::Range,
    path::Path,
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    time::{Duration, Instant},
};

use jiff::{Span, civil::Date, tz::TimeZone};
use rusqlite::{TransactionBehavior, params_from_iter, types::Value};

use crate::{
    Error, Event, Recipients, Result, Store,
    gmail::Gmail,
    message::{Content, Message, Person},
    store::Summary,
    sync,
};

pub(crate) const ADD_SEARCH: &str = "
CREATE TABLE search_docs (
    docid INTEGER PRIMARY KEY,
    message_id TEXT NOT NULL UNIQUE REFERENCES messages (id) ON DELETE CASCADE,
    has_files INTEGER NOT NULL
);
CREATE VIRTUAL TABLE search_index USING fts5 (
    sender, recipients, subject, body,
    content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TABLE search_queue (
    message_id TEXT PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE
) WITHOUT ROWID;
-- Mail that only a search brought here, from further down the inbox than Lens lists.
CREATE TABLE found (
    message_id TEXT PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TRIGGER search_new AFTER INSERT ON messages BEGIN
    INSERT OR IGNORE INTO search_queue VALUES (NEW.id);
END;
CREATE TRIGGER search_changed AFTER UPDATE ON messages
WHEN (OLD.sender, OLD.address, OLD.subject, OLD.snippet, OLD.recipients)
    IS NOT (NEW.sender, NEW.address, NEW.subject, NEW.snippet, NEW.recipients) BEGIN
    INSERT OR IGNORE INTO search_queue VALUES (NEW.id);
END;
CREATE TRIGGER search_body AFTER INSERT ON bodies BEGIN
    INSERT OR IGNORE INTO search_queue VALUES (NEW.message_id);
END;
CREATE TRIGGER search_body_changed AFTER UPDATE ON bodies BEGIN
    INSERT OR IGNORE INTO search_queue VALUES (NEW.message_id);
END;
CREATE TRIGGER search_gone BEFORE DELETE ON messages BEGIN
    DELETE FROM search_index
        WHERE rowid = (SELECT docid FROM search_docs WHERE message_id = OLD.id);
    INSERT OR REPLACE INTO meta VALUES ('search_tidy', '1');
END;
INSERT INTO search_queue SELECT id FROM messages;
";

/// Empties the index at once. Row by row would leave the words in it for a while.
pub(crate) const CLEAR: &str = "
INSERT INTO search_index (search_index) VALUES ('delete-all');
DELETE FROM search_docs;
DELETE FROM search_queue;
";

/// The index still has words of deleted mail, until its parts are merged.
const TIDY: &str = "search_tidy";
/// How long the index may keep others from writing, and how long it then leaves them alone.
const WRITE: Duration = Duration::from_millis(25);
const REST: Duration = Duration::from_millis(15);
/// More text than this in one message is a log file, not a letter.
const MOST_TEXT: usize = 256 * 1024;
/// Longer than anything worth typing.
const MOST_TYPED: usize = 500;
const DEEPEST: usize = 20;
/// A match in the sender or the subject counts like mail that is this much newer, so that a
/// passing mention does not bury it.
const HEADLINE: i64 = 90 * 24 * 3_600_000;

/// How many messages to ask Gmail for. The list costs the same for any number up to 500.
const LISTED: usize = 100;
/// The most conversations to download for one search. Each costs 20 of the 6,000 units that
/// Gmail allows in a minute.
const MOST_NEW: usize = 25;

// What is typed

#[derive(Clone, Debug, PartialEq)]
enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
    Text {
        columns: &'static str,
        words: String,
        /// Only whole words, for what is in quotes.
        whole: bool,
    },
    /// From or to the user.
    Me {
        from: bool,
    },
    Label(String),
    Attachment,
    Muted,
    /// In milliseconds since 1970.
    Since(i64),
    Before(i64),
}

/// What someone typed, with the same meaning as in Gmail. Any text is fine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    root: Option<Node>,
    gmail: String,
    /// What only Gmail can answer. With any of it there are no results from this Mac.
    pub only_gmail: Vec<String>,
    /// It asks for what is muted here, which Gmail does not know.
    only_here: bool,
    /// Dates that make no sense, which are left out.
    pub unclear: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Any,
    From,
    To,
    Subject,
}

impl Field {
    fn columns(self) -> &'static str {
        match self {
            Self::Any => "",
            Self::From => "{sender} : ",
            Self::To => "{recipients} : ",
            Self::Subject => "{subject} : ",
        }
    }
}

/// Gmail's other operators. Anything else with a colon in it is only text.
const GMAIL_ONLY: &[&str] = &[
    "cc",
    "bcc",
    "in",
    "category",
    "filename",
    "list",
    "deliveredto",
    "rfc822msgid",
    "size",
    "larger",
    "smaller",
    "older",
    "newer",
];

struct Parser<'a> {
    text: &'a str,
    at: usize,
    now: jiff::Timestamp,
    zone: TimeZone,
    /// Parts of the text that Gmail should get in other words.
    changes: Vec<(Range<usize>, String)>,
    query: Query,
}

impl Query {
    pub fn new(text: &str) -> Self {
        Self::at(text, jiff::Timestamp::now(), TimeZone::system())
    }

    fn at(text: &str, now: jiff::Timestamp, zone: TimeZone) -> Self {
        let end = text
            .char_indices()
            .nth(MOST_TYPED)
            .map_or(text.len(), |(at, _)| at);
        // A zero byte would end the text for SQLite.
        let text = text[..end].replace(char::is_control, " ");
        let mut parser = Parser {
            text: &text,
            at: 0,
            now,
            zone,
            changes: vec![],
            query: Self::default(),
        };
        let mut found = vec![];
        while parser.at < text.len() {
            found.extend(parser.all(Field::Any, 0));
            // A bracket that closes nothing.
            parser.at += parser.peek().map_or(0, char::len_utf8);
        }
        let Parser {
            changes, mut query, ..
        } = parser;
        query.root = join(found, Node::All);
        let mut gmail = text.clone();
        for (range, new) in changes.into_iter().rev() {
            gmail.replace_range(range, &new);
        }
        query.gmail = gmail.split_whitespace().collect::<Vec<_>>().join(" ");
        query
    }

    /// There is nothing to look for, on this Mac or in Gmail.
    pub fn is_empty(&self) -> bool {
        self.root.is_none() && self.only_gmail.is_empty()
    }

    /// The question for Gmail. `None` if it is not worth asking yet.
    pub fn for_gmail(&self) -> Option<&str> {
        // A letter or two would only find what nobody meant, except where they are a word.
        let enough = self.gmail.chars().count() > 2 || !self.gmail.is_ascii();
        (!self.is_empty() && !self.only_here && enough).then_some(&self.gmail)
    }

    /// The typed words that would stand out in a sender or a subject.
    fn headline(&self) -> Option<String> {
        let plain = |node: &&Node| matches!(node, Node::Text { columns: "", .. });
        let words: Vec<_> = match self.root.as_ref()? {
            Node::All(nodes) => nodes.iter().filter(plain).filter_map(as_match).collect(),
            node => Some(node)
                .filter(plain)
                .and_then(as_match)
                .into_iter()
                .collect(),
        };
        (!words.is_empty()).then(|| format!("{{sender subject}} : ({})", words.join(" AND ")))
    }
}

fn join(mut nodes: Vec<Node>, how: fn(Vec<Node>) -> Node) -> Option<Node> {
    match nodes.len() {
        0 | 1 => nodes.pop(),
        _ => Some(how(nodes)),
    }
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Everything up to a closing bracket. `OR` binds its neighbours tighter than a space does.
    fn all(&mut self, field: Field, depth: usize) -> Option<Node> {
        let mut nodes: Vec<Node> = vec![];
        let mut or = false;
        loop {
            let space = self.rest().len() - self.rest().trim_start().len();
            self.at += space;
            match self.peek() {
                None | Some(')' | '}') => break,
                Some('|') => {
                    self.at += 1;
                    or = true;
                    continue;
                }
                _ => {}
            }
            let ends = |rest: &str| rest.is_empty() || rest.starts_with([' ', '(', '{', ')', '}']);
            let joint = ["OR", "AND"]
                .into_iter()
                .find(|joint| self.rest().strip_prefix(joint).is_some_and(ends));
            if let Some(joint) = joint {
                self.at += joint.len();
                or = joint == "OR";
                continue;
            }
            let Some(node) = self.one(field, depth) else {
                continue;
            };
            match nodes.pop() {
                Some(Node::Any(mut others)) if or => {
                    others.push(node);
                    nodes.push(Node::Any(others));
                }
                Some(other) if or => nodes.push(Node::Any(vec![other, node])),
                other => nodes.extend(other.into_iter().chain([node])),
            }
            or = false;
        }
        join(nodes, Node::All)
    }

    /// One word, phrase, group or operator. Always moves on.
    fn one(&mut self, field: Field, depth: usize) -> Option<Node> {
        match self.peek()? {
            '-' => {
                self.at += 1;
                // On its own it is only a dash.
                if self.peek().is_none_or(char::is_whitespace) || depth > DEEPEST {
                    return None;
                }
                if matches!(self.peek(), Some(')' | '}')) {
                    return None;
                }
                return self
                    .one(field, depth + 1)
                    .map(|node| Node::Not(node.into()));
            }
            open @ ('(' | '{') => {
                self.at += 1;
                if depth > DEEPEST {
                    return None;
                }
                let inside = self.all(field, depth + 1);
                if matches!(self.peek(), Some(')' | '}')) {
                    self.at += 1;
                }
                return match inside {
                    Some(Node::All(nodes)) if open == '{' => Some(Node::Any(nodes)),
                    inside => inside,
                };
            }
            '"' => {
                let (words, closed) = self.phrase();
                return text(field, words, closed);
            }
            _ => {}
        }
        let start = self.at;
        let end = self.rest().find([' ', '(', ')', '{', '}', '"', '|']);
        // At least one character, or this would go on forever.
        let first = self.peek().map_or(0, char::len_utf8);
        self.at += end.unwrap_or(self.rest().len()).max(first);
        let word = &self.text[start..self.at];
        if let Some((name, value)) = word.split_once(':') {
            let name = name.to_lowercase();
            if let Some(node) = self.operator(&name, value, start, depth) {
                return node;
            }
        }
        match word.strip_prefix('+') {
            Some(word) => text(field, word.into(), true),
            None => text(field, word.into(), false),
        }
    }

    /// What is in quotes, and whether the closing one is there.
    fn phrase(&mut self) -> (String, bool) {
        self.at += 1;
        let end = self.rest().find('"');
        let words = self.rest()[..end.unwrap_or(self.rest().len())].to_owned();
        self.at += words.len() + usize::from(end.is_some());
        (words, end.is_some())
    }

    /// Nothing at all if this is no operator, and `Some(None)` if it says nothing yet.
    fn operator(
        &mut self,
        name: &str,
        value: &str,
        start: usize,
        depth: usize,
    ) -> Option<Option<Node>> {
        let field = match name {
            "from" => Some(Field::From),
            "to" => Some(Field::To),
            "subject" => Some(Field::Subject),
            _ => None,
        };
        let known = matches!(
            name,
            "has" | "is" | "label" | "before" | "after" | "older_than" | "newer_than"
        );
        if field.is_none() && !known && !GMAIL_ONLY.contains(&name) {
            return None;
        }
        let value = value.to_owned();
        if let Some(field) = field.filter(|_| value.is_empty()) {
            if matches!(self.peek(), Some('(' | '{' | '"')) {
                return Some(self.one(field, depth + 1));
            }
            self.change(start, String::new());
            return Some(None);
        }
        let value = match (value.as_str(), self.peek()) {
            ("", Some('"')) => self.phrase().0,
            ("", Some('(' | '{')) => {
                // Read for its end only: Gmail gets it as it is.
                self.one(Field::Any, depth + 1);
                self.text[start + name.len() + 1..self.at].to_owned()
            }
            _ => value,
        };
        if value.trim().is_empty() {
            self.change(start, String::new());
            return Some(None);
        }
        let lower = value.to_lowercase();
        let node = match (name, lower.as_str()) {
            ("from" | "to", "me") => Node::Me {
                from: name == "from",
            },
            ("from" | "to" | "subject", _) => return Some(text(field?, value, false)),
            ("is", "unread") => Node::Label("unread".into()),
            ("is", "read") => Node::Not(Node::Label("unread".into()).into()),
            ("is", "starred") => Node::Label("starred".into()),
            ("is", "muted") => {
                self.query.only_here = true;
                Node::Muted
            }
            ("has", "attachment") => Node::Attachment,
            ("label", _) if !value.starts_with(['(', '{']) => Node::Label(label_key(&value)),
            ("before" | "after", _) => {
                let Some(day) = self.day(&value) else {
                    return Some(self.unclear(start));
                };
                // Gmail would take the day to start at midnight in California.
                self.change(start, format!("{name}:{}", day.div_euclid(1000)));
                match name {
                    "before" => Node::Before(day),
                    _ => Node::Since(day),
                }
            }
            ("older_than" | "newer_than", _) => {
                let Some(then) = self.ago(&lower) else {
                    return Some(self.unclear(start));
                };
                match name {
                    "older_than" => Node::Before(then),
                    _ => Node::Since(then),
                }
            }
            _ => {
                self.query
                    .only_gmail
                    .push(self.text[start..self.at].to_owned());
                return Some(None);
            }
        };
        Some(Some(node))
    }

    fn change(&mut self, start: usize, new: String) {
        // Whatever it had inside goes with it.
        self.changes.retain(|(range, _)| range.end <= start);
        self.changes.push((start..self.at, new));
    }

    fn unclear(&mut self, start: usize) -> Option<Node> {
        self.query
            .unclear
            .push(self.text[start..self.at].to_owned());
        self.change(start, String::new());
        None
    }

    /// When a day begins here. Also takes a year or a month, and Gmail's seconds since 1970.
    fn day(&self, value: &str) -> Option<i64> {
        let numbers: Vec<i64> = value
            .trim_end_matches(['/', '-'])
            .split(['/', '-'])
            .map(|part| part.parse().ok().filter(|number| *number >= 0))
            .collect::<Option<_>>()?;
        let (year, month, day) = match numbers[..] {
            [seconds] if value.len() > 8 => return seconds.checked_mul(1000),
            [year] => (year, 1, 1),
            [year, month] => (year, month, 1),
            [year, month, day] if year > 999 => (year, month, day),
            [month, day, year] => (year, month, day),
            _ => return None,
        };
        // While a year is still being typed, it is not the year 20.
        let year = i16::try_from(year).ok().filter(|year| *year > 999)?;
        let date = Date::new(year, month.try_into().ok()?, day.try_into().ok()?).ok()?;
        let start = date.to_zoned_datetime(self.zone.clone()).ok()?;
        Some(start.timestamp().as_millisecond())
    }

    /// The moment `2d`, `3m` or `1y` ago.
    fn ago(&self, value: &str) -> Option<i64> {
        let (count, unit) = value.split_at_checked(value.len().checked_sub(1)?)?;
        let count: i64 = count.parse().ok().filter(|count| *count >= 0)?;
        let span = match unit {
            "d" => Span::new().try_days(count),
            "m" => Span::new().try_months(count),
            "y" => Span::new().try_years(count),
            _ => return None,
        };
        let now = self.now.to_zoned_datetime(self.zone.clone());
        let then = now.checked_sub(span.ok()?).ok()?;
        Some(then.timestamp().as_millisecond())
    }
}

fn text(field: Field, words: String, whole: bool) -> Option<Node> {
    // The index has no signs, so on their own they would match nothing.
    words
        .chars()
        .any(char::is_alphanumeric)
        .then(|| Node::Text {
            columns: field.columns(),
            words,
            whole,
        })
}

/// Gmail writes `label:follow-up` for the label "Follow up".
fn label_key(name: &str) -> String {
    let same = |c: char| if c.is_alphanumeric() { c } else { '-' };
    name.trim().to_lowercase().chars().map(same).collect()
}

/// A part that the index alone can answer, in the words of FTS5.
fn as_match(node: &Node) -> Option<String> {
    let several = |nodes: &[Node], between: &str| {
        let parts: Option<Vec<_>> = nodes.iter().map(as_match).collect();
        Some(format!("({})", parts?.join(between)))
    };
    match node {
        Node::Text {
            columns,
            words,
            whole,
        } => {
            let any_end = if *whole { "" } else { " *" };
            Some(format!(
                "{columns}\"{}\"{any_end}",
                words.replace('"', "\"\"")
            ))
        }
        Node::All(nodes) => several(nodes, " AND "),
        Node::Any(nodes) => several(nodes, " OR "),
        _ => None,
    }
}

// The index

/// Some of the conversations that match, the best first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Matches {
    pub threads: Vec<String>,
    /// There are others.
    pub more: bool,
}

/// A made-up message, for a mailbox that is not Gmail's.
pub struct Sample {
    pub id: String,
    pub thread_id: String,
    /// Milliseconds since 1970.
    pub date: i64,
    pub sender: String,
    pub address: String,
    pub to: Vec<Person>,
    pub subject: String,
    pub html: Option<String>,
    pub text: Option<String>,
    /// Gmail's own label ids, or the names of others.
    pub labels: Vec<String>,
    pub muted: bool,
}

/// The condition for one part of a query, and what goes in its gaps.
struct Condition {
    sql: String,
    values: Vec<Value>,
}

impl Condition {
    fn bind(&mut self, value: impl Into<Value>) {
        self.values.push(value.into());
        self.sql += &format!("?{}", self.values.len());
    }

    fn matches(&mut self, words: String) {
        self.sql += "m.id IN (SELECT d.message_id FROM search_index
            CROSS JOIN search_docs d ON d.docid = search_index.rowid WHERE search_index MATCH ";
        self.bind(words);
        self.sql += ")";
    }

    fn labeled(&mut self, ids: impl IntoIterator<Item = String>) {
        self.sql += "m.id IN (SELECT message_id FROM message_labels WHERE label_id IN (NULL";
        for id in ids {
            self.sql += ", ";
            self.bind(id);
        }
        self.sql += "))";
    }

    fn add(&mut self, node: &Node, store: &Store) -> Result<()> {
        if let Some(words) = as_match(node) {
            self.matches(words);
            return Ok(());
        }
        match node {
            Node::All(nodes) => {
                // One question to the index for all the words is faster than one for each.
                let (words, others): (Vec<_>, Vec<_>) =
                    nodes.iter().partition(|node| as_match(node).is_some());
                let words: Vec<_> = words.into_iter().filter_map(as_match).collect();
                self.sql += "(1";
                if !words.is_empty() {
                    self.sql += " AND ";
                    self.matches(words.join(" AND "));
                }
                for node in others {
                    self.sql += " AND ";
                    self.add(node, store)?;
                }
                self.sql += ")";
            }
            Node::Any(nodes) => {
                self.sql += "(0";
                for node in nodes {
                    self.sql += " OR ";
                    self.add(node, store)?;
                }
                self.sql += ")";
            }
            Node::Not(node) => {
                self.sql += "NOT ";
                self.add(node, store)?;
            }
            Node::Me { from: true } => {
                let me = store.account()?.unwrap_or_default();
                self.sql += "(m.address = ";
                self.bind(me);
                self.sql += " COLLATE NOCASE OR ";
                self.labeled(["SENT".into()]);
                self.sql += ")";
            }
            Node::Me { from: false } => {
                let me = store.account()?.unwrap_or_default();
                match text(Field::To, me, true).as_ref().and_then(as_match) {
                    Some(words) => self.matches(words),
                    None => self.sql += "0",
                }
            }
            Node::Label(name) => self.labeled(store.label_ids(name)?),
            Node::Muted => self.sql += "m.thread_id IN (SELECT thread_id FROM muted)",
            Node::Attachment => {
                self.sql += "m.id IN (SELECT message_id FROM search_docs WHERE has_files)";
            }
            Node::Since(then) => {
                self.sql += "m.date >= ";
                self.bind(*then);
            }
            Node::Before(then) => {
                self.sql += "m.date < ";
                self.bind(*then);
            }
            Node::Text { .. } => {}
        }
        Ok(())
    }
}

impl Store {
    /// A mailbox in memory with these messages, ready to search.
    pub fn of_samples(samples: Vec<Sample>) -> Result<Self> {
        let mut store = Self::in_memory()?;
        let mut names = vec![];
        let (mut messages, mut contents) = (vec![], vec![]);
        for sample in samples {
            if sample.muted {
                store.db.execute(
                    "INSERT OR IGNORE INTO muted VALUES (?1)",
                    [&sample.thread_id],
                )?;
            }
            for label in &sample.labels {
                if label.to_uppercase() != *label && !names.contains(label) {
                    names.push(label.clone());
                }
            }
            contents.push(Content {
                id: sample.id.clone(),
                html: sample.html,
                text: sample.text,
                files: vec![],
            });
            messages.push(Message {
                id: sample.id,
                thread_id: sample.thread_id,
                date: sample.date,
                sender: sample.sender,
                address: sample.address,
                subject: sample.subject,
                snippet: String::new(),
                labels: sample.labels,
                recipients: Recipients {
                    to: sample.to,
                    cc: vec![],
                },
                ..Message::default()
            });
        }
        store.save(&messages)?;
        store.save_contents(&contents)?;
        store.name_labels(&names)?;
        while store.index_some(Duration::MAX)? > 0 {}
        Ok(store)
    }

    /// The ids of the labels that a search means by this name.
    fn label_ids(&self, key: &str) -> Result<Vec<String>> {
        let system = match key {
            "inbox" | "unread" | "starred" | "important" | "sent" => Some(key.to_uppercase()),
            _ => None,
        };
        let mut query = self.db.prepare_cached("SELECT id, name FROM labels")?;
        let labels = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let labels: Vec<(String, String)> = labels.collect::<rusqlite::Result<_>>()?;
        let named = labels
            .into_iter()
            .filter(|(_, name)| label_key(name) == key)
            .map(|(id, _)| id);
        Ok(system.into_iter().chain(named).collect())
    }

    /// Conversations on this Mac with a message that matches.
    pub fn search(&self, query: &Query, most: usize) -> Result<Matches> {
        let Some(root) = query.root.as_ref().filter(|_| query.only_gmail.is_empty()) else {
            return Ok(Matches::default());
        };
        let mut condition = Condition {
            sql: "SELECT m.thread_id, max(m.date".into(),
            values: vec![],
        };
        if let Some(words) = query.headline() {
            condition.sql += " + CASE WHEN ";
            condition.matches(words);
            condition.sql += &format!(" THEN {HEADLINE} ELSE 0 END");
        }
        condition.sql += ") AS place FROM messages m WHERE ";
        condition.add(root, self)?;
        condition.sql += " AND m.id NOT IN (SELECT message_id FROM message_labels
                WHERE label_id IN ('DRAFT', 'SPAM', 'TRASH'))
            GROUP BY m.thread_id ORDER BY place DESC, m.thread_id DESC LIMIT ";
        condition.bind(most as i64 + 1);
        let mut search = self.db.prepare(&condition.sql)?;
        let threads = search.query_map(params_from_iter(condition.values), |row| row.get(0))?;
        let mut threads: Vec<String> = threads.collect::<rusqlite::Result<_>>()?;
        let more = threads.len() > most;
        threads.truncate(most);
        Ok(Matches { threads, more })
    }

    /// These conversations in this order, each with its oldest message first. Leaves out those
    /// that have nothing to show.
    pub fn threads(&self, ids: &[String]) -> Result<Vec<Vec<Summary>>> {
        let mut found = vec![];
        for id in ids {
            let conversation = self.conversation(id)?;
            if !conversation.is_empty() {
                found.push(conversation);
            }
        }
        Ok(found)
    }

    /// How many messages search does not know well yet.
    pub fn to_index(&self) -> Result<usize> {
        let count: i64 = self
            .db
            .query_row("SELECT count(*) FROM search_queue", [], |row| row.get(0))?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    /// Brings the index up to date for about this long. Tells how many messages are left.
    pub(crate) fn index_some(&mut self, time: Duration) -> Result<usize> {
        let start = Instant::now();
        let change = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            // `CROSS` keeps SQLite from going through all messages to find one that waits.
            let mut next = change.prepare_cached(
                "SELECT m.id, m.sender, m.address, m.subject, m.snippet, m.recipients,
                        b.html, b.text, coalesce(b.files, '[]') <> '[]'
                 FROM search_queue q CROSS JOIN messages m ON m.id = q.message_id
                 LEFT JOIN bodies b ON b.message_id = m.id LIMIT 1",
            )?;
            let mut note = change.prepare_cached(
                "INSERT INTO search_docs (message_id, has_files) VALUES (?1, ?2)
                 ON CONFLICT (message_id) DO UPDATE SET has_files = excluded.has_files
                 RETURNING docid",
            )?;
            let mut index = change.prepare_cached(
                "INSERT OR REPLACE INTO search_index (rowid, sender, recipients, subject, body)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut done =
                change.prepare_cached("DELETE FROM search_queue WHERE message_id = ?1")?;
            while start.elapsed() < time {
                let mut rows = next.query([])?;
                let Some(row) = rows.next()? else { break };
                let id: String = row.get(0)?;
                let (sender, address): (String, String) = (row.get(1)?, row.get(2)?);
                let (subject, snippet): (String, String) = (row.get(3)?, row.get(4)?);
                let recipients: String = row.get(5)?;
                let (html, text): (Option<String>, Option<String>) = (row.get(6)?, row.get(7)?);
                let has_files: bool = row.get(8)?;
                drop(rows);
                let mut body = match (html, text) {
                    (Some(html), _) => text_of(&html),
                    (None, Some(text)) => text,
                    // The start of it, until the rest is here.
                    (None, None) => snippet,
                };
                body.truncate(body.floor_char_boundary(MOST_TEXT));
                let recipients: Recipients = serde_json::from_str(&recipients).unwrap_or_default();
                let people = recipients.to.iter().chain(&recipients.cc);
                let recipients: Vec<_> = people.map(|to| named(&to.name, &to.address)).collect();
                let docid: i64 =
                    note.query_row(rusqlite::params![id, has_files], |row| row.get(0))?;
                index.execute(rusqlite::params![
                    docid,
                    named(&sender, &address),
                    recipients.join("\n"),
                    subject,
                    body
                ])?;
                done.execute([&id])?;
            }
        }
        change.commit()?;
        self.to_index()
    }

    /// Merges a bit of the index, which drops the words of deleted mail. Tells whether that was
    /// the last of it.
    fn tidy_some(&self, all: bool) -> Result<bool> {
        let before = self.db.total_changes();
        // Fewer than none asks for everything in one piece, even if that is little gain.
        let pages = if all { -64 } else { 64 };
        self.db.execute(
            "INSERT INTO search_index (search_index, rank) VALUES ('merge', ?1)",
            [pages],
        )?;
        // SQLite's own sign that there was nothing to do.
        Ok(self.db.total_changes() - before < 2)
    }

    fn tidy(&self, rest: impl Fn()) -> Result<()> {
        let mut first = true;
        while !self.tidy_some(first)? {
            first = false;
            rest();
        }
        self.clear_meta(TIDY)
    }
}

fn named(name: &str, address: &str) -> String {
    if name == address {
        name.into()
    } else {
        format!("{name} {address}")
    }
}

/// Follows the changes to the mail until nobody is left to `nudge`.
pub(crate) fn keep_indexed(database: &Path, nudges: &Receiver<()>, on_event: impl Fn(Event)) {
    let Ok(mut store) = Store::open(database) else {
        return;
    };
    let mut told = Instant::now();
    loop {
        let mut worked = false;
        let failed = loop {
            match store.to_index() {
                Ok(0) => break false,
                Ok(_) => {}
                Err(_) => break true,
            }
            let Ok(left) = store.index_some(WRITE) else {
                break true;
            };
            worked = true;
            if left > 0 && told.elapsed() > Duration::from_millis(500) {
                told = Instant::now();
                on_event(Event::Indexed { left });
            }
            if let Err(TryRecvError::Disconnected) = nudges.try_recv() {
                return;
            }
            std::thread::sleep(REST);
        };
        if worked && !failed {
            on_event(Event::Indexed { left: 0 });
        }
        if !failed && matches!(store.meta(TIDY), Ok(Some(_))) {
            // If this fails it is tried again after the next change.
            let _ = store.tidy(|| std::thread::sleep(REST));
        }
        let wait = if failed { 5 } else { 3600 };
        match nudges.recv_timeout(Duration::from_secs(wait)) {
            Err(RecvTimeoutError::Disconnected) => return,
            _ => while nudges.try_recv().is_ok() {},
        }
    }
}

/// The words in HTML, without what is only there for the browser.
fn text_of(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 4);
    let mut rest = html;
    loop {
        let at = rest.find(['<', '&']).unwrap_or(rest.len());
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if out.len() > MOST_TEXT || rest.is_empty() {
            break;
        }
        if let Some(entity) = rest.strip_prefix('&') {
            let end = entity.bytes().take(12).position(|byte| byte == b';');
            match end.and_then(|end| Some((entity_text(&entity[..end])?, end))) {
                Some((text, end)) => {
                    out.push(text);
                    rest = &entity[end + 1..];
                }
                None => {
                    out.push('&');
                    rest = entity;
                }
            }
            continue;
        }
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let tag = &rest[1..];
        let closing = tag.starts_with('/');
        let name = tag.trim_start_matches('/');
        let length = name.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let name = name[..length].to_ascii_lowercase();
        if name.is_empty() && !tag.starts_with(['!', '?', '/']) {
            // A sign and not a tag, as in "a < b".
            out.push(' ');
            rest = tag;
            continue;
        }
        rest = after_tag(tag);
        if !closing && matches!(name.as_str(), "style" | "script" | "title") {
            rest = after_element(rest, &name);
        }
        // These can end in the middle of a word.
        let inline = matches!(
            name.as_str(),
            "a" | "b"
                | "i"
                | "u"
                | "s"
                | "em"
                | "strong"
                | "span"
                | "font"
                | "big"
                | "small"
                | "wbr"
        );
        if !inline {
            out.push(' ');
        }
    }
    // Invisible signs that senders put between and inside words.
    out.retain(|c| {
        !matches!(
            c,
            '\u{ad}' | '\u{34f}' | '\u{200b}'..='\u{200f}' | '\u{feff}'
        )
    });
    out
}

/// What follows a tag, whose quoted values may hold a `>`.
pub(crate) fn after_tag(tag: &str) -> &str {
    let mut quote = None;
    let mut value = false;
    for (at, byte) in tag.bytes().enumerate() {
        match (quote, byte) {
            (None, b'>') => return &tag[at + 1..],
            // Elsewhere a quote is a typing mistake, and must not swallow the message.
            (None, b'"' | b'\'') if value => quote = Some(byte),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
        value = byte == b'=' || (value && byte.is_ascii_whitespace());
    }
    // Never closed, or a quote was not. Then the next bracket has to do.
    tag.find('>').map_or("", |at| &tag[at + 1..])
}

pub(crate) fn after_element<'a>(content: &'a str, name: &str) -> &'a str {
    let mut from = 0;
    while let Some(at) = content[from..].find("</") {
        let tag = from + at + 2;
        let found = content.as_bytes().get(tag..tag + name.len());
        if found.is_some_and(|found| found.eq_ignore_ascii_case(name.as_bytes())) {
            return after_tag(&content[tag..]);
        }
        from = tag;
    }
    ""
}

fn entity_text(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return code.ok().and_then(char::from_u32);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" | "rsquo" | "lsquo" => '\'',
        "szlig" => 'ß',
        "aelig" => 'æ',
        "AElig" => 'Æ',
        "oslash" => 'ø',
        "Oslash" => 'Ø',
        "shy" | "zwnj" | "zwj" => '\u{ad}',
        _ => {
            const ACCENTS: &[&str] = &[
                "acute", "grave", "circ", "uml", "tilde", "cedil", "ring", "caron",
            ];
            let mut letters = name.chars();
            let letter = letters.next()?;
            match ACCENTS.contains(&letters.as_str()) {
                // The index ignores accents anyway.
                true => letter,
                // All the others are signs: spaces, dashes, bullets.
                false if name.bytes().all(|byte| byte.is_ascii_alphanumeric()) => ' ',
                false => return None,
            }
        }
    })
}

// Gmail

/// What to do for someone who is searching.
pub(crate) enum Ask {
    Search {
        turn: u64,
        query: String,
    },
    /// Get the rest of this conversation.
    Thread(String),
}

/// Asks Gmail, and gets what is new here so that it can be listed.
fn ask_gmail(gmail: &Gmail, store: &mut Store, query: &str) -> Result<Matches> {
    let account = store.account()?;
    let (listed, mut more) = gmail.search(query, LISTED)?;
    let mut threads: Vec<String> = vec![];
    let mut missing = vec![];
    for (id, thread_id) in listed {
        if threads.contains(&thread_id) {
            continue;
        }
        if !store.has_message(&id)? {
            if missing.len() == MOST_NEW {
                more = true;
                break;
            }
            missing.push(id);
        }
        threads.push(thread_id);
    }
    save_found(
        gmail,
        store,
        account.as_deref(),
        &gmail.summaries(&missing)?,
        &|| true,
    )?;
    Ok(Matches { threads, more })
}

fn get_thread(gmail: &Gmail, store: &mut Store, id: &str) -> Result<()> {
    let account = store.account()?;
    loop {
        let changes = gmail.changes_sent();
        let messages = gmail.threads(&[id.into()])?;
        // Otherwise this may be from before the change, and nothing protects it here any more.
        let is_fresh = || gmail.changes_sent() == changes;
        if save_found(gmail, store, account.as_deref(), &messages, &is_fresh)? {
            break;
        }
    }
    if store.has_thread(id)? {
        store.set_whole(&[id.into()])?;
    }
    Ok(())
}

/// Saves nothing if the mail of this account was deleted meanwhile, by signing out.
fn save_found(
    gmail: &Gmail,
    store: &mut Store,
    account: Option<&str>,
    messages: &[Message],
    is_fresh: &dyn Fn() -> bool,
) -> Result<bool> {
    let labels: Vec<_> = messages.iter().flat_map(|it| it.labels.clone()).collect();
    sync::learn_labels(gmail, store, &labels)?;
    store.save_found(messages, account, is_fresh)
}

/// Answers whoever searches, until they are gone. `pause` is how long to leave Gmail alone when
/// it says that it had too many questions.
pub(crate) fn answer(
    gmail: &Gmail,
    database: &Path,
    pause: Duration,
    on_event: &dyn Fn(Event),
    asks: &Receiver<Ask>,
) {
    let Ok(mut store) = Store::open(database) else {
        return;
    };
    let mut next = None;
    loop {
        let first = match next.take() {
            Some(ask) => ask,
            None => match asks.recv() {
                Ok(ask) => ask,
                Err(_) => return,
            },
        };
        // Only the last of each still matters.
        let (mut search, mut thread) = (None, None);
        for ask in std::iter::once(first).chain(asks.try_iter()) {
            match ask {
                Ask::Search { turn, query } => search = Some((turn, query)),
                Ask::Thread(id) => thread = Some(id),
            }
        }
        if let Some(id) = thread
            && get_thread(gmail, &mut store, &id).is_ok()
        {
            on_event(Event::MailChanged);
        }
        let Some((turn, query)) = search else {
            continue;
        };
        let mut tries = 0;
        let result = loop {
            let result = ask_gmail(gmail, &mut store, &query);
            tries += 1;
            match &result {
                Err(error) if error.is_rate_limit() && tries < 4 => {
                    match asks.recv_timeout(pause * tries) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                        Ok(ask) => {
                            // Nobody waits for this answer after another search. Whoever only
                            // opens a conversation still does, but that goes first.
                            let outdated = matches!(ask, Ask::Search { .. });
                            next = Some(ask);
                            break (!outdated).then_some(result);
                        }
                    }
                }
                _ => break Some(result),
            }
        };
        if let Some(result) = result {
            on_event(Event::Found {
                turn,
                result: result.map_err(|error| match error {
                    Error::SignedOut => "Signed out".into(),
                    error if error.is_rate_limit() => "Gmail is busy".into(),
                    error => error.to_string(),
                }),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    fn noon(date: &str) -> i64 {
        let at: jiff::Timestamp = format!("{date}T12:00:00Z").parse().unwrap();
        at.as_millisecond()
    }

    fn query(text: &str) -> Query {
        Query::at(text, "2026-12-22T12:00:00Z".parse().unwrap(), TimeZone::UTC)
    }

    fn mail(id: &str, date: &str, from: (&str, &str), subject: &str, html: &str) -> Sample {
        Sample {
            id: id.into(),
            thread_id: id.into(),
            date: noon(date),
            sender: from.0.into(),
            address: from.1.into(),
            to: vec![Person {
                name: "Me".into(),
                address: "me@x.example".into(),
            }],
            subject: subject.into(),
            html: Some(html.into()),
            text: None,
            labels: vec!["INBOX".into()],
            muted: false,
        }
    }

    const PRIYA: (&str, &str) = ("Priya Shah", "priya@northlight.example");
    const TOMAS: (&str, &str) = ("Tomás Rivera", "tomas@rivera.example");

    fn samples() -> Vec<Sample> {
        let mut room = mail(
            "room",
            "2026-12-20",
            PRIYA,
            "Room booked",
            "<p>The <b>ro</b>om is ours &amp; Tom&aacute;s knows</p>",
        );
        room.labels.push("UNREAD".into());
        let mut dinner = mail(
            "dinner",
            "2026-11-01",
            TOMAS,
            "Dinner on the 27th?",
            "<style>.priya{}</style><td>one</td><td>two</td> <i>Crème</i> brûlée",
        );
        dinner.labels.extend(["Follow up".into(), "STARRED".into()]);
        dinner.to[0].address = "bo@y.example".into();
        let mut answer = mail(
            "answer",
            "2026-11-02",
            ("Me", "me@x.example"),
            "Re: Dinner",
            "Yes",
        );
        answer.thread_id = "dinner".into();
        answer.labels = vec!["SENT".into()];
        let mut old = mail(
            "old",
            "2024-01-05",
            PRIYA,
            "Plans",
            "The invoice, and a room",
        );
        old.labels.clear();
        let mut trash = mail("trash", "2026-12-21", PRIYA, "Room for rent", "");
        trash.labels = vec!["TRASH".into()];
        vec![room, dinner, answer, old, trash]
    }

    fn store() -> Store {
        let mut store = Store::of_samples(samples()).unwrap();
        store.set_meta("account", "me@x.example").unwrap();
        store
            .save_contents(&[Content {
                id: "old".into(),
                text: Some("The invoice, and a room".into()),
                files: vec![crate::File {
                    name: "plan.pdf".into(),
                    bytes: 1,
                    ..Default::default()
                }],
                ..Default::default()
            }])
            .unwrap();
        while store.index_some(Duration::MAX).unwrap() > 0 {}
        store
    }

    fn find(store: &Store, text: &str) -> Vec<String> {
        store.search(&query(text), 50).unwrap().threads
    }

    #[test]
    fn finds_words_wherever_they_are() {
        let store = store();
        let find = |text| find(&store, text);
        // Starts of words, without accents, in any order, and in one result for a conversation.
        assert_eq!(find("tomas"), ["dinner", "room"]);
        assert_eq!(find("TOMÁS riv"), ["dinner"]);
        assert_eq!(find("creme brulee"), ["dinner"]);
        assert_eq!(find("priya@north"), ["room", "old"]);
        assert_eq!(find("bo@y.example"), ["dinner"]);
        assert_eq!(find("dinner"), ["dinner"]);
        // Not the parts that nobody sees, and cells are separate words.
        assert!(find("dinner style").is_empty() && find("onetwo").is_empty());
        assert_eq!(find("\"one two\""), ["dinner"]);
        assert!(find("\"two one\"").is_empty() && find("\"one tw\"").is_empty());
        assert_eq!(find("\"one tw"), ["dinner"]);
        assert_eq!(find("-dinner"), ["room", "old"]);
        assert_eq!(find("invoice OR dinner"), ["dinner", "old"]);
        assert_eq!(find("{invoice dinner} -from:tomas"), ["dinner", "old"]);
        assert_eq!(find("priya invoice OR ours"), ["room", "old"]);
    }

    #[test]
    fn operators_mean_what_they_mean_in_gmail() {
        let store = store();
        let find = |text| find(&store, text);
        assert_eq!(find("from:priya"), ["room", "old"]);
        assert_eq!(find("FROM:(tomas rivera)"), ["dinner"]);
        assert_eq!(find("from:\"Priya Shah\" subject:room"), ["room"]);
        assert_eq!(find("from:me"), ["dinner"]);
        assert_eq!(find("to:me"), ["room", "dinner", "old"]);
        assert_eq!(find("to:bo@y.example"), ["dinner"]);
        assert_eq!(find("has:attachment"), ["old"]);
        assert_eq!(find("is:unread"), ["room"]);
        assert_eq!(find("is:read"), ["dinner", "old"]);
        assert_eq!(find("is:starred"), ["dinner"]);
        assert_eq!(find("label:follow-up"), ["dinner"]);
        assert_eq!(find("label:\"Follow up\""), ["dinner"]);
        assert_eq!(find("label:inbox -is:starred"), ["room"]);
        assert!(find("label:follow").is_empty());
        assert_eq!(find("before:2024/01/06"), ["old"]);
        assert!(find("before:2024/01/05").is_empty());
        assert_eq!(find("after:2024-01-05 before:01/06/2024"), ["old"]);
        assert_eq!(find("after:2026/12"), ["room"]);
        assert_eq!(find("newer_than:3d"), ["room"]);
        assert_eq!(find("older_than:1y"), ["old"]);
        assert_eq!(find("newer_than:2m older_than:2d"), ["dinner"]);
        // Nothing typed after the operator yet.
        assert_eq!(find("from: invoice"), ["old"]);
    }

    #[test]
    fn a_word_in_the_subject_beats_a_newer_mention() {
        let mut samples = samples();
        samples.push(mail("mention", "2026-12-21", TOMAS, "News", "a room"));
        let store = Store::of_samples(samples).unwrap();
        // But not one from years ago.
        assert_eq!(find(&store, "room"), ["room", "mention", "old"]);
        let found = store.search(&query("room"), 2).unwrap();
        assert!(found.more && found.threads.len() == 2);
    }

    #[test]
    fn any_text_is_fine() {
        let store = store();
        let pieces = "\" ' ( ) { } - + * ^ : | OR AND NOT NEAR from: to: is: label: before: after: \
             older_than: has: filename: a é 日本 🎉 \0 \u{301} % ;-- / 2024 99999999999999999999 body: \
             {sender} http://x.example/?a=(b) \\ 1d ß";
        let pieces: Vec<_> = pieces.split(' ').chain([" "]).collect();
        for piece in &pieces {
            store.search(&query(piece), 5).unwrap();
        }
        // The same few thousand every time.
        let mut seed = 7_u64;
        for _ in 0..4000 {
            let mut text = String::new();
            for _ in 0..8 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                text += pieces[(seed >> 33) as usize % pieces.len()];
            }
            let query = query(&text);
            if let Err(error) = store.search(&query, 5) {
                panic!("{text:?}: {error}");
            }
        }
        for long in [
            "(",
            "-",
            "from:(",
            "\"",
            "a ",
            "-a ",
            "a OR ",
            "{a",
            "before:(after:",
        ] {
            store.search(&query(&long.repeat(20_000)), 5).unwrap();
        }
        assert!(query(" \"\" - () *").is_empty());
        assert!(query("from: ").is_empty());
    }

    #[test]
    fn gmail_gets_the_same_question() {
        let gmail = |text| query(text).for_gmail().map(str::to_owned);
        let asked = "from:priya \"a b\" (x OR y) larger:5M";
        assert_eq!(gmail(asked).unwrap(), asked);
        assert_eq!(query(asked).only_gmail, ["larger:5M"]);
        // Days begin here, and not in California.
        assert_eq!(
            gmail("a after:2024/01/05 b").unwrap(),
            "a after:1704412800 b"
        );
        let karachi = TimeZone::get("Asia/Karachi").unwrap();
        let there = Query::at("before:2024/01/05", jiff::Timestamp::now(), karachi);
        assert_eq!(there.for_gmail(), Some("before:1704394800"));
        assert_eq!(gmail("from: dinner").unwrap(), "dinner");
        assert_eq!(gmail("a"), None);
        assert_eq!(gmail("..."), None);
        assert_eq!(gmail("日本").unwrap(), "日本");
        let unclear = query("dinner after:20");
        assert_eq!(unclear.unclear, ["after:20"]);
        assert_eq!(unclear.for_gmail(), Some("dinner"));
    }

    #[test]
    fn finds_what_is_muted_and_does_not_ask_gmail_for_it() {
        let mut store = store();
        assert!(find(&store, "is:muted").is_empty());
        store.change("old", &crate::Act::Mute(true)).unwrap();
        assert_eq!(find(&store, "is:muted"), ["old"]);
        assert_eq!(find(&store, "is:muted invoice"), ["old"]);
        assert!(find(&store, "-is:muted").iter().all(|id| id != "old"));
        // Gmail's own mute is another one.
        assert_eq!(query("is:muted invoice").for_gmail(), None);
    }

    #[test]
    fn what_only_gmail_knows_has_no_results_here() {
        let store = store();
        assert!(find(&store, "room larger:5M").is_empty());
        assert!(find(&store, "room is:snoozed").is_empty());
    }

    #[test]
    fn follows_every_change() {
        let mut store = store();
        let index = |store: &mut Store| while store.index_some(Duration::MAX).unwrap() > 0 {};
        store
            .db
            .execute(
                "UPDATE messages SET subject = 'Lunch' WHERE id = 'dinner'",
                [],
            )
            .unwrap();
        store
            .save_contents(&[Content {
                id: "room".into(),
                text: Some("Cancelled".into()),
                ..Default::default()
            }])
            .unwrap();
        assert_eq!(store.to_index().unwrap(), 2);
        index(&mut store);
        assert_eq!(find(&store, "lunch"), ["dinner"]);
        assert_eq!(find(&store, "subject:dinner"), ["dinner"], "the answer");
        assert_eq!(find(&store, "cancelled"), ["room"]);
        assert!(find(&store, "ours").is_empty());

        store.delete("room").unwrap();
        assert!(find(&store, "cancelled").is_empty());
        assert!(has_word(&store, "cancelled"));
        store.tidy(|| {}).unwrap();
        assert!(!has_word(&store, "cancelled"), "the word is still there");
        assert_eq!(find(&store, "lunch"), ["dinner"]);

        store.clear().unwrap();
        assert!(find(&store, "lunch").is_empty());
        assert!(!has_word(&store, "lunch"));
        // Mail that comes after that is found again.
        store.set_meta("account", "other@x.example").unwrap();
        store
            .db
            .execute_batch(
                "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
                 VALUES ('n', 'n', 1, 'Bo', 'bo@x.example', 'Lunch', '');",
            )
            .unwrap();
        index(&mut store);
        assert_eq!(find(&store, "lunch"), ["n"]);
    }

    /// Looks into the index itself, past the notes of what was deleted.
    fn has_word(store: &Store, word: &str) -> bool {
        store
            .db
            .query_row(
                "SELECT count(*) FROM search_index_data WHERE instr(block, ?1)",
                [word.as_bytes()[1..].to_vec()],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
            > 0
    }

    #[test]
    fn mail_from_before_there_was_search_is_found() {
        let store = Store::in_memory().unwrap();
        // Back to how a copy looked without it.
        store
            .db
            .execute_batch(
                "DROP TRIGGER search_new; DROP TRIGGER search_changed; DROP TRIGGER search_body;
                 DROP TRIGGER search_body_changed; DROP TRIGGER search_gone;
                 DROP TABLE search_docs; DROP TABLE search_index; DROP TABLE search_queue;
                 DROP TABLE found;
                 INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
                 VALUES ('a', 't', 1, 'Bo', 'bo@x.example', 'Hi', 'Hello');
                 INSERT INTO bodies VALUES ('a', NULL, 'Hello there', '[]');",
            )
            .unwrap();
        store.db.execute_batch(ADD_SEARCH).unwrap();
        let mut store = store;
        assert_eq!(store.to_index().unwrap(), 1);
        assert_eq!(store.index_some(Duration::MAX).unwrap(), 0);
        assert_eq!(find(&store, "there"), ["t"]);
    }

    #[test]
    fn changing_a_result_is_known_to_the_inbox_and_to_search() {
        use crate::Act;

        let mut store = store();
        assert!(store.in_inbox("room").unwrap());
        assert!(!store.in_inbox("old").unwrap());
        assert_eq!(store.thread_of("nowhere").unwrap(), None);

        let undo = store.change("room", &Act::Archive).unwrap();
        assert!(!store.in_inbox("room").unwrap());
        assert_eq!(store.conversation("room").unwrap().len(), 1);
        assert!(find(&store, "room").contains(&"room".to_owned()));
        store.undo(&undo).unwrap();
        assert!(store.in_inbox("room").unwrap());

        let undo = store.change("old", &Act::Trash).unwrap();
        assert!(store.conversation("old").unwrap().is_empty());
        assert!(!find(&store, "invoice").contains(&"old".to_owned()));
        store.undo(&undo).unwrap();
        assert!(find(&store, "invoice").contains(&"old".to_owned()));
        // Taking it back does not put it where it was not.
        assert!(!store.in_inbox("old").unwrap());
    }

    #[test]
    fn a_search_does_not_change_the_inbox() {
        let mut store = store();
        let shown = |store: &Store| -> Vec<String> {
            let found = store.conversations().unwrap().into_iter();
            found.map(|parts| parts[0].thread_id.clone()).collect()
        };
        let found = |id: &str, labels: &[&str]| Message {
            id: id.into(),
            thread_id: id.into(),
            date: 5,
            sender: "Bo".into(),
            address: "bo@x.example".into(),
            subject: "Zebra".into(),
            snippet: String::new(),
            labels: labels.iter().map(ToString::to_string).collect(),
            ..Message::default()
        };
        let before = shown(&store);
        let me = Some("me@x.example");
        let mail = [found("archived", &[]), found("ancient", &["INBOX"])];
        store.save_found(&mail, me, &|| true).unwrap();
        // Known mail keeps its place.
        store
            .save_found(&[found("room", &["INBOX"])], me, &|| true)
            .unwrap();
        while store.index_some(Duration::MAX).unwrap() > 0 {}
        assert_eq!(find(&store, "zebra").len(), 2);
        assert_eq!(shown(&store), before);
        assert_eq!(store.inbox().unwrap().len(), before.len());
        assert!(
            !store
                .partial_threads(9)
                .unwrap()
                .contains(&"ancient".into())
        );
        assert_eq!(store.conversation("ancient").unwrap().len(), 1);

        // Until Gmail says that it is new in the inbox.
        assert!(store.is_listed("archived").unwrap() && !store.is_listed("ancient").unwrap());
        store.add_labels("archived", &["INBOX".into()]).unwrap();
        store.save(&mail[1..]).unwrap();
        assert_eq!(shown(&store).len(), before.len() + 2);

        // Signed out, or someone else signed in, while Gmail was answering.
        store
            .save_found(&[found("late", &[])], Some("other"), &|| true)
            .unwrap();
        assert!(store.conversation("late").unwrap().is_empty());
        store.clear().unwrap();
        store
            .save_found(&[found("late", &[])], me, &|| true)
            .unwrap();
        store
            .save_found(&[found("late", &[])], None, &|| true)
            .unwrap();
        assert!(store.conversation("late").unwrap().is_empty());
    }

    #[test]
    fn text_from_html() {
        let text = |html: &str| {
            text_of(html)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            text("<head><title>No</title><STYLE>x</Style></head><p>a<b>b</b>c<br>d"),
            "abc d"
        );
        assert_eq!(
            text("<img alt=\"a > b\">1 < 2 &amp; 3 &lt; 4&nbsp;&#233;&#x65;&eacute;"),
            "1 2 & 3 < 4 éee"
        );
        assert_eq!(text("a<!-- <b>no</b> -->b &unknown; &x & y"), "ab &x & y");
        assert_eq!(text("<p title=\"oops>still here</p>"), "still here");
        assert_eq!(
            text("in\u{ad}vis\u{200b}ible <script>never closed"),
            "invisible"
        );
        for odd in [
            "<",
            "&",
            "<!--",
            "</",
            "<a",
            "<a href='",
            "&#xffffffff;",
            "<style",
            "é<é>é",
        ] {
            text(odd);
        }
    }

    #[test]
    fn opens_the_same_copy_twice() {
        let folder = std::env::temp_dir().join(format!("mail-search-{}", std::process::id()));
        let path = folder.join("mail.db");
        drop(Store::open(&path).unwrap());
        let version: i64 = Connection::open(&path)
            .unwrap()
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 12);
        drop(Store::open(&path).unwrap());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn takes_anything_apart() {
        crate::hostile::each(|text| {
            text_of(text);
            after_element(text, "style");
            Query::new(text);
        });
    }
}
