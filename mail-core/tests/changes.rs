//! What the user does to mail, against a fake Gmail.

#![expect(clippy::unwrap_used, reason = "failing loudly is right here")]

#[expect(dead_code, reason = "shared, and none needs all of it")]
mod fake;

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use fake::{Fake, Line, REFRESH, message};
use mail_core::{Act, Config, Engine, Event, Status, Store, Undo};

struct Running {
    engine: Engine,
    events: Receiver<Event>,
    store: Store,
}

fn database(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mail-changes-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder.join("mail.db")
}

fn run(fake: &Fake, database: &Path) -> Running {
    let (send, events) = channel();
    let store = Store::open(database).unwrap();
    let config = Config::fake(&fake.origin, database.to_owned(), Some(REFRESH));
    Running {
        engine: Engine::start(config, move |event| {
            let _ = send.send(event);
        }),
        events,
        store,
    }
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Running {
    fn wait_for<T>(&self, find: impl Fn(Event) -> Option<T>) -> T {
        loop {
            let event = self.events.recv_timeout(Duration::from_secs(20)).unwrap();
            if let Some(found) = find(event) {
                return found;
            }
        }
    }

    fn up_to_date(&self) {
        self.wait_for(|event| matches!(event, Event::Status(Status::UpToDate)).then_some(()));
    }

    /// Syncs until nothing from before is left in the queue of events.
    fn sync(&self) {
        while self.events.try_recv().is_ok() {}
        self.engine.sync();
        self.up_to_date();
    }

    fn act(&mut self, thread: &str, act: Act) -> Undo {
        let undo = self.store.change(thread, &act).unwrap();
        self.engine.send_changes();
        undo
    }

    fn undo(&mut self, undo: &Undo) {
        self.store.undo(undo).unwrap();
        self.engine.send_changes();
    }

    fn sent(&self) {
        eventually("everything is sent", || !self.store.has_unsent().unwrap());
    }

    fn shows(&self, thread: &str) -> bool {
        self.store.in_inbox(thread).unwrap()
    }

    fn labels(&self, id: &str) -> Vec<String> {
        let found = self.store.conversations().unwrap().into_iter().flatten();
        let mut found = found.filter(|part| part.id == id);
        let mut labels = found.next().map_or_default(|part| part.label_ids);
        labels.sort();
        labels
    }
}

fn part(ix: usize, thread: &str, labels: &[&str]) -> serde_json::Value {
    let from = "Priya Shah <priya@x.example>";
    let date = ix as i64 * 1000;
    let mut message = message(&format!("m{ix}"), date, from, "Hi", labels, None, "Hello");
    message["threadId"] = thread.into();
    message
}

/// A conversation with an archived and a sent message, and another one.
fn mailbox() -> Fake {
    let fake = Fake::start(0);
    fake.state().messages = vec![
        part(1, "a", &[]),
        part(2, "a", &["INBOX"]),
        part(3, "a", &["SENT"]),
        part(4, "b", &["INBOX", "UNREAD"]),
        part(5, "a", &["INBOX", "UNREAD"]),
    ];
    fake
}

/// Signed in, with the conversations complete.
fn ready(name: &str) -> (Fake, Running, PathBuf) {
    let (fake, path) = (mailbox(), database(name));
    let run = run(&fake, &path);
    run.up_to_date();
    eventually("the conversation is complete", || {
        run.store.conversation("a").unwrap().len() == 4
    });
    (fake, run, path)
}

fn all_labels(fake: &Fake) -> Vec<Vec<String>> {
    let state = fake.state();
    let ids = 1..=state.messages.len();
    let labels = ids.map(|ix| {
        let mut labels = state.labels_of(&format!("m{ix}"));
        labels.sort();
        labels
    });
    labels.collect()
}

#[test]
fn archives_a_whole_conversation_and_takes_it_back() {
    let (fake, mut run, _) = ready("archive");
    let before = all_labels(&fake);
    let undo = run.act("a", Act::Archive);
    assert!(!run.shows("a") && run.shows("b"));
    run.sent();
    // One request for all of them.
    let changes = fake.state().changes.clone();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].starts_with("/messages/batchModify "));
    let inbox = |fake: &Fake| {
        let labels = all_labels(fake).into_iter();
        labels
            .map(|labels| labels.contains(&"INBOX".into()))
            .collect::<Vec<_>>()
    };
    assert_eq!(inbox(&fake), [false, false, false, true, false]);
    run.sync();
    assert!(!run.shows("a"));

    // After Gmail knows: only what was in the inbox goes back there.
    run.undo(&undo);
    assert!(run.shows("a"));
    run.sent();
    assert_eq!(all_labels(&fake), before);
    run.sync();
    assert!(run.shows("a"));
    assert_eq!(run.labels("m3"), ["SENT"]);
}

#[test]
fn undoes_what_gmail_never_heard_of() {
    let (fake, mut run, _) = ready("undo-first");
    let before = all_labels(&fake);
    fake.state().offline = true;
    for act in [
        Act::Archive,
        Act::Trash,
        Act::Spam,
        Act::Star(true),
        Act::Unread(false),
        Act::Label {
            name: "Receipts".into(),
            on: true,
        },
    ] {
        let undo = run.act("a", act);
        run.undo(&undo);
        assert!(run.shows("a"));
    }
    fake.state().offline = false;
    run.sent();
    assert_eq!(all_labels(&fake), before);
    run.sync();
    assert!(run.shows("a"));
    assert_eq!(run.labels("m5"), ["INBOX", "UNREAD"]);
}

#[test]
fn a_change_made_offline_survives_a_restart_and_goes_out_by_itself() {
    let (fake, mut run_1, path) = ready("restart");
    fake.state().offline = true;
    run_1.act("a", Act::Archive);
    run_1.act("b", Act::Star(true));
    run_1.wait_for(|event| matches!(event, Event::Status(Status::Failed(_))).then_some(()));
    drop(run_1);

    let run = run(&fake, &path);
    assert!(!run.shows("a"));
    assert_eq!(run.labels("m4"), ["INBOX", "STARRED", "UNREAD"]);
    run.wait_for(|event| matches!(event, Event::Status(Status::Failed(_))).then_some(()));
    assert!(run.store.has_unsent().unwrap());
    {
        // Gmail also forgot the history, so everything is downloaded again, as it was.
        let mut state = fake.state();
        state.offline = false;
        state.history.push(serde_json::json!({}));
        state.oldest_history = state.history.len();
    }
    // Nobody asks for this.
    run.sent();
    run.up_to_date();
    assert!(!run.shows("a"));
    assert_eq!(run.labels("m4"), ["INBOX", "STARRED", "UNREAD"]);
    let labels = all_labels(&fake);
    assert_eq!(labels[1], [] as [&str; 0]);
    assert_eq!(labels[3], ["INBOX", "STARRED", "UNREAD"]);
}

#[test]
fn taking_back_an_archive_offline_survives_starting_over() {
    let (fake, mut run, _) = ready("spare");
    let undo = run.act("a", Act::Archive);
    run.sent();
    run.sync();
    fake.state().offline = true;
    run.undo(&undo);
    run.wait_for(|event| matches!(event, Event::Status(Status::Failed(_))).then_some(()));
    {
        // A new start only downloads what Gmail has in the inbox, and drops the rest.
        let mut state = fake.state();
        state.history.push(serde_json::json!({}));
        state.oldest_history = state.history.len();
        state.offline = false;
    }
    run.sent();
    assert!(fake.state().labels_of("m2").contains(&"INBOX".into()));
    run.sync();
    assert!(run.shows("a"));
}

#[test]
fn does_not_archive_an_answer_that_nobody_has_seen() {
    let (fake, mut run, _) = ready("answer");
    fake.state().offline = true;
    run.act("a", Act::Archive);
    run.wait_for(|event| matches!(event, Event::Status(Status::Failed(_))).then_some(()));
    {
        let mut state = fake.state();
        state.add(part(6, "a", &["INBOX", "UNREAD"]));
        state.offline = false;
    }
    run.sent();
    let labels = all_labels(&fake);
    assert_eq!(labels[4], ["UNREAD"]);
    assert_eq!(labels[5], ["INBOX", "UNREAD"]);
    run.sync();
    assert!(run.shows("a"));
}

#[test]
fn trash_and_spam_can_be_taken_back() {
    let (fake, mut run, _) = ready("trash");
    let before = all_labels(&fake);
    for (act, label) in [(Act::Trash, "TRASH"), (Act::Spam, "SPAM")] {
        let undo = run.act("a", act);
        assert!(!run.shows("a"));
        run.sent();
        for (ix, labels) in all_labels(&fake).iter().enumerate() {
            let in_a = ix != 3;
            assert_eq!(labels.contains(&label.into()), in_a);
            assert!(!in_a || !labels.contains(&"INBOX".into()));
        }
        run.sync();
        assert!(!run.shows("a"));
        run.undo(&undo);
        assert!(run.shows("a"));
        run.sent();
        assert_eq!(all_labels(&fake), before);
        run.sync();
        assert_eq!(run.store.conversation("a").unwrap().len(), 4);
    }
}

#[test]
fn nothing_stays_in_the_trash_that_was_not_here_yet() {
    let (fake, path) = (mailbox(), database("partial"));
    // Only the messages in the inbox arrive.
    fake.state().threads_limited = 100_000;
    let mut run = run(&fake, &path);
    run.up_to_date();
    let before = all_labels(&fake);
    let undo = run.act("a", Act::Trash);
    fake.state().threads_limited = 0;
    run.sent();
    assert_eq!(fake.state().labels_of("m1"), ["TRASH"]);
    run.undo(&undo);
    run.sent();
    assert_eq!(all_labels(&fake), before);
}

#[test]
fn older_messages_that_arrive_late_join_the_change() {
    let (fake, path) = (mailbox(), database("late"));
    fake.state().messages[0]["labelIds"] = serde_json::json!(["INBOX"]);
    let mut run = run(&fake, &path);
    run.up_to_date();
    eventually("complete", || {
        run.store.conversation("a").unwrap().len() == 4
    });
    // As if the oldest one had not been here when the user archived.
    fake.state().offline = true;
    run.store.change("a", &Act::Archive).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    db.execute("DELETE FROM messages WHERE id = 'm1'", [])
        .unwrap();
    db.execute("DELETE FROM whole_threads", []).unwrap();
    {
        let mut state = fake.state();
        state.history.push(serde_json::json!({}));
        state.oldest_history = state.history.len();
        state.offline = false;
    }
    run.sync();
    run.sent();
    assert!(!run.shows("a"));
    assert!(
        fake.state()
            .labels_of("m1")
            .iter()
            .all(|label| label != "INBOX")
    );
}

#[test]
fn stars_and_marks_unread_only_the_newest_message() {
    let (fake, mut run, _) = ready("star");
    run.act("a", Act::Unread(false));
    run.act("a", Act::Star(true));
    run.sent();
    assert_eq!(all_labels(&fake)[4], ["INBOX", "STARRED"]);
    assert_eq!(all_labels(&fake)[1], ["INBOX"]);
    // The newest is the user's own now, which cannot be unread.
    fake.state().add(part(6, "a", &["SENT"]));
    run.sync();
    run.act("a", Act::Unread(true));
    run.act("a", Act::Star(true));
    run.sent();
    assert_eq!(all_labels(&fake)[4], ["INBOX", "STARRED", "UNREAD"]);
    assert_eq!(all_labels(&fake)[5], ["SENT", "STARRED"]);
    run.act("a", Act::Star(false));
    run.sent();
    let labels = all_labels(&fake).concat();
    assert!(!labels.contains(&"STARRED".into()));
}

fn label(name: &str, on: bool) -> Act {
    Act::Label {
        name: name.into(),
        on,
    }
}

#[test]
fn makes_labels_also_offline() {
    let (fake, mut run, _) = ready("labels");
    eventually("the names are here", || {
        run.store.label_names().unwrap() == ["Receipts"]
    });
    fake.state().offline = true;
    run.act("a", label("Größe", true));
    // The same one, whatever the case.
    let undo = run.act("b", label("größe", true));
    run.act("a", label("Travel", true));
    run.act("a", label("Receipts", true));
    run.act("a", label("Receipts", false));
    assert_eq!(
        run.store.label_names().unwrap(),
        ["Größe", "Receipts", "Travel"]
    );
    {
        // Made elsewhere meanwhile.
        let mut state = fake.state();
        state.labels.push(("Label_7".into(), "Travel".into()));
        state.offline = false;
    }
    run.sent();
    run.sync();
    assert_eq!(fake.state().labels.len(), 3);
    let labels = &run.store.conversation("a").unwrap()[0].labels;
    let mut labels = labels.clone();
    labels.sort();
    assert_eq!(labels, ["Größe", "Travel"]);
    // It has another id by now.
    run.undo(&undo);
    run.sent();
    assert_eq!(all_labels(&fake)[3], ["INBOX", "UNREAD"]);
    assert!(run.store.conversation("b").unwrap()[0].labels.is_empty());
}

#[test]
fn says_so_when_gmail_refuses() {
    let (fake, mut run, _) = ready("refused");
    run.act("a", label("Inbox", true));
    let refused = |event| match event {
        Event::Refused(why) => Some(why),
        _ => None,
    };
    assert!(run.wait_for(refused).contains("Inbox"));
    assert!(run.store.conversation("a").unwrap()[0].labels.is_empty());
    assert_eq!(run.store.label_names().unwrap(), ["Receipts"]);

    // A label that was deleted elsewhere, and something else that still has to work.
    fake.state().offline = true;
    run.act("a", label("Receipts", true));
    run.act("a", Act::Star(true));
    fake.state().labels.clear();
    fake.state().offline = false;
    run.wait_for(refused);
    run.sent();
    assert!(run.store.conversation("a").unwrap()[0].labels.is_empty());
    assert!(fake.state().labels_of("m5").contains(&"STARRED".into()));
}

#[test]
fn sending_twice_does_no_harm() {
    let (fake, mut run, _) = ready("twice");
    // Gmail does it, but the answer gets lost, more often than one request is tried.
    fake.state().silent = 5;
    run.act("a", label("Travel", true));
    run.act("a", Act::Archive);
    run.sent();
    let state = fake.state();
    assert_eq!(state.labels.len(), 2);
    assert_eq!(state.labels_of("m2"), ["Label_2"]);
    let changes = state.changes.iter();
    assert!(changes.filter(|it| it.starts_with("/labels")).count() > 1);
}

#[test]
fn survives_rate_limits() {
    let (fake, mut run, _) = ready("limits");
    // More than one round of tries.
    fake.state().rate_limited = 15;
    run.act("a", Act::Archive);
    run.sent();
    assert_eq!(fake.state().labels_of("m2"), [] as [&str; 0]);
}

#[test]
fn what_happened_elsewhere_after_that_still_counts() {
    let (fake, mut run, _) = ready("elsewhere");
    run.act("a", Act::Archive);
    run.sent();
    fake.state().relabel("m5", &["INBOX"]);
    run.sync();
    assert!(run.shows("a"));
    assert_eq!(run.labels("m5"), ["INBOX"]);
}

#[test]
fn a_change_does_not_wait_for_a_long_first_sync() {
    let fake = Fake::start(0);
    fake.state().messages = (1..=190)
        .map(|ix| part(ix, &format!("t{ix}"), &["INBOX"]))
        .collect();
    fake.state().line = Some(Line {
        round_trip: Duration::from_millis(100),
        bytes_per_second: 50_000,
    });
    let mut run = run(&fake, &database("first-sync"));
    run.wait_for(|event| match event {
        Event::Status(Status::Syncing { done, .. }) if done > 0 => Some(()),
        _ => None,
    });
    run.act("t190", Act::Archive);
    run.wait_for(|event| match event {
        Event::Status(Status::UpToDate) => panic!("only after the sync"),
        _ => (!fake.state().changes.is_empty()).then_some(()),
    });
    run.up_to_date();
    assert!(!run.shows("t190") && run.shows("t189"));
}

/// Many conversations of two messages, all of them here.
fn many(name: &str, count: usize) -> (Fake, Running, PathBuf, Vec<String>) {
    let (fake, path) = (Fake::start(0), database(name));
    fake.state().messages = (0..count * 2)
        .map(|ix| {
            let labels: &[&str] = if ix % 2 == 0 {
                &[]
            } else {
                &["INBOX", "UNREAD"]
            };
            part(ix + 1, &format!("t{}", ix / 2), labels)
        })
        .collect();
    let run = run(&fake, &path);
    run.up_to_date();
    let threads: Vec<_> = (0..count).map(|ix| format!("t{ix}")).collect();
    eventually("the conversations are complete", || {
        threads.iter().all(|id| run.store.is_whole(id).unwrap())
    });
    (fake, run, path, threads)
}

#[test]
fn changes_many_at_once_with_one_undo() {
    let (fake, mut run, _, threads) = many("many", 40);
    let before = all_labels(&fake);
    let acts = [
        Act::Archive,
        Act::Trash,
        Act::Spam,
        Act::Star(true),
        Act::Unread(false),
        label("Travel", true),
        Act::Mute(true),
    ];
    // Before Gmail knows, and after.
    for offline in [true, false] {
        for act in &acts {
            fake.state().offline = offline;
            fake.state().changes.clear();
            let undo = run.store.change_all(&threads[1..], act).unwrap();
            let gone = !matches!(act, Act::Star(_) | Act::Unread(_) | Act::Label { .. });
            assert!(run.shows("t0"));
            assert!(
                threads[1..].iter().all(|id| run.shows(id) != gone),
                "{act:?}"
            );
            if !offline {
                run.engine.send_changes();
                run.sent();
                assert_ne!(all_labels(&fake), before);
                let changes = fake.state().changes.clone();
                let changes = changes.iter().filter(|it| !it.starts_with("/labels"));
                assert_eq!(changes.count(), 1, "one request for {act:?}");
                run.sync();
            }
            run.undo(&undo);
            assert!(threads.iter().all(|id| run.shows(id)), "{act:?}");
            fake.state().offline = false;
            run.engine.send_changes();
            run.sent();
            assert_eq!(all_labels(&fake), before, "{act:?}");
            assert!(run.store.muted().unwrap().is_empty());
            run.sync();
        }
    }
}

#[test]
fn what_is_missing_of_a_conversation_is_fetched_before_it_changes() {
    let (fake, mut run, path, threads) = many("few", 8);
    run.store.change_all(&threads[..3], &Act::Archive).unwrap();
    run.engine.send_changes();
    run.sent();
    let changes = std::mem::take(&mut fake.state().changes);
    assert_eq!(changes.len(), 1);
    // As if one of its messages had never been here.
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    db.execute_batch(
        "DELETE FROM whole_threads WHERE thread_id = 't1'; DELETE FROM messages WHERE id = 'm3';",
    )
    .unwrap();
    run.store.change_all(&threads, &Act::Trash).unwrap();
    run.engine.send_changes();
    run.sent();
    let changes = fake.state().changes.clone();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(
        all_labels(&fake)
            .iter()
            .all(|labels| labels.contains(&"TRASH".into()))
    );
}

#[test]
fn a_big_change_is_fast_and_needs_few_requests() {
    // Not through the fake, which would take longer than what this looks at.
    let mut store = Store::open(&database("big")).unwrap();
    let path = std::env::temp_dir()
        .join(format!("mail-changes-{}-big", std::process::id()))
        .join("mail.db");
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n (i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 9999)
         INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
         SELECT 'm' || i, 't' || (i / 2), i, '', '', '', '' FROM n;
         INSERT INTO message_labels SELECT id, 'INBOX' FROM messages;",
    )
    .unwrap();
    let threads: Vec<_> = (0..5000).map(|ix| format!("t{ix}")).collect();
    let start = Instant::now();
    let undo = store.change_all(&threads, &Act::Archive).unwrap();
    assert!(store.conversations().unwrap().is_empty());
    store.undo(&undo).unwrap();
    assert_eq!(store.conversations().unwrap().len(), 5000);
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn an_answer_nobody_has_seen_stays_when_many_are_archived() {
    let (fake, run, _, threads) = many("unseen", 20);
    let mut run = run;
    fake.state().offline = true;
    run.store.change_all(&threads, &Act::Archive).unwrap();
    {
        let mut state = fake.state();
        state.add(part(41, "t3", &["INBOX", "UNREAD"]));
        state.offline = false;
    }
    run.sync();
    run.sent();
    assert!(run.shows("t3") && !run.shows("t4"));
    assert_eq!(all_labels(&fake)[40], ["INBOX", "UNREAD"]);
    assert_eq!(all_labels(&fake)[7], ["UNREAD"]);
}

#[test]
fn a_muted_conversation_stays_out_of_the_inbox() {
    let (fake, mut run, path) = ready("mute");
    let undo = run.act("a", Act::Mute(true));
    run.sent();
    assert!(!run.shows("a"));
    // With an answer that Gmail puts in the inbox, and one elsewhere.
    fake.state().add(part(6, "a", &["INBOX", "UNREAD"]));
    fake.state().add(part(7, "c", &["INBOX", "UNREAD"]));
    while run.events.try_recv().is_ok() {}
    run.engine.sync();
    let new = run.wait_for(|event| match event {
        Event::NewMail(new) => Some(new),
        _ => None,
    });
    assert_eq!(new.iter().map(|it| &*it.id).collect::<Vec<_>>(), ["m7"]);
    run.sent();
    assert!(!run.shows("a"));
    assert_eq!(all_labels(&fake)[5], ["UNREAD"]);

    // After a restart that has to download everything again.
    drop(run);
    {
        let mut state = fake.state();
        state.messages.push(part(8, "a", &["INBOX", "UNREAD"]));
        state.history.push(serde_json::json!({}));
        state.oldest_history = state.history.len();
    }
    let mut run = crate::run(&fake, &path);
    run.up_to_date();
    run.sent();
    assert!(!run.shows("a") && run.shows("c"));
    assert_eq!(all_labels(&fake)[7], ["UNREAD"]);
    // Still here to be found.
    let found = run.store.search(&mail_core::Query::new("is:muted"), 9);
    assert_eq!(found.unwrap().threads, ["a"]);

    run.act("a", Act::Mute(false));
    fake.state().add(part(9, "a", &["INBOX", "UNREAD"]));
    run.sync();
    assert!(run.shows("a"));
    // The first change of all, which also muted it.
    run.act("a", Act::Mute(true));
    run.undo(&undo);
    assert!(run.shows("a") && run.store.muted().unwrap().is_empty());
}

#[test]
fn what_is_moved_to_the_inbox_elsewhere_counts_also_if_muted() {
    let (fake, mut run, _) = ready("mute-elsewhere");
    run.act("a", Act::Mute(true));
    run.sent();
    fake.state().relabel("m5", &["INBOX"]);
    run.sync();
    assert!(run.shows("a"));
}

#[test]
fn signing_out_forgets_what_is_muted() {
    let (_fake, mut run, _) = ready("mute-out");
    run.act("a", Act::Mute(true));
    run.engine.sign_out();
    run.wait_for(|event| matches!(event, Event::Status(Status::SignedOut { .. })).then_some(()));
    assert!(run.store.muted().unwrap().is_empty());
}

#[test]
fn asks_only_for_the_headers_that_say_how_to_unsubscribe() {
    let (fake, run, _) = ready("unsubscribe");
    let https = "https://list.example/stop?u=1";
    let both = format!("<mailto:stop@list.example>, <{https}>");
    fake::from_list(&mut fake.state().messages[3], &both, true);
    fake::from_list(&mut fake.state().messages[4], &both, false);
    let unsubscriber = run.engine.unsubscriber(false);
    let ways = |id: &str| {
        let (send, answer) = channel();
        unsubscriber.ways(id.into(), move |ways| send.send(ways).unwrap());
        answer.recv_timeout(Duration::from_secs(10)).unwrap()
    };
    // The first sync may still be asking for the rest.
    let count = || fake.state().calls.values().sum::<usize>();
    eventually("the first sync is quiet", || {
        let before = count();
        std::thread::sleep(Duration::from_millis(200));
        before == count()
    });
    let calls = count();
    let found = ways("m4").unwrap();
    assert_eq!(found.one_click.as_deref(), Some(https));
    assert_eq!(found.mail.as_deref(), Some("mailto:stop@list.example"));
    assert_eq!(count(), calls + 1);
    let found = ways("m5").unwrap();
    assert_eq!(
        (found.one_click, found.page.as_deref()),
        (None, Some(https))
    );
    assert_eq!(ways("m2").unwrap(), Default::default());
    fake.state().relabel("m4", &["SPAM"]);
    assert!(ways("m4").is_err());
}

#[test]
fn an_answer_that_is_not_here_yet_is_not_changed_along() {
    for act in [Act::Archive, Act::Trash, Act::Spam] {
        let (fake, mut run, _) = ready(&format!("not-yet-{act:?}"));
        eventually("it is complete", || run.store.is_whole("a").unwrap());
        // Gmail has not told anyone yet.
        fake.state().add(part(6, "a", &["INBOX", "UNREAD"]));
        run.act("a", act.clone());
        run.sent();
        assert_eq!(fake.state().labels_of("m6"), ["INBOX", "UNREAD"], "{act:?}");
        assert_ne!(all_labels(&fake)[1], ["INBOX"], "{act:?}");
        while run.events.try_recv().is_ok() {}
        run.engine.sync();
        let new = run.wait_for(|event| match event {
            Event::NewMail(new) => Some(new),
            _ => None,
        });
        assert_eq!(new[0].id, "m6");
        eventually("it is in the inbox", || run.shows("a"));
    }
}

#[test]
fn an_answer_that_comes_with_the_rest_of_a_conversation_is_news() {
    let (fake, path) = (mailbox(), database("rest"));
    fake.state().threads_limited = 100_000;
    let mut run = run(&fake, &path);
    run.up_to_date();
    // Not complete here, so Lens asks for all of it before it archives, and gets this too.
    fake.state().add(part(6, "a", &["INBOX", "UNREAD"]));
    fake.state().threads_limited = 0;
    run.act("a", Act::Archive);
    run.sent();
    assert_eq!(fake.state().labels_of("m6"), ["INBOX", "UNREAD"]);
    assert_eq!(fake.state().labels_of("m2"), [] as [&str; 0]);
    run.engine.sync();
    let new = run.wait_for(|event| match event {
        Event::NewMail(new) => Some(new),
        _ => None,
    });
    assert_eq!(new[0].id, "m6");
    eventually("it is in the inbox", || run.shows("a"));
}

#[test]
fn undoing_what_changed_nothing_keeps_what_still_waits() {
    let (fake, mut run, _) = ready("undo-nothing");
    fake.state().offline = true;
    run.store.change("a", &Act::Star(true)).unwrap();
    run.store.change("a", &Act::Archive).unwrap();
    // The same again, for example together with other mail.
    for act in [Act::Star(true), Act::Archive] {
        let undo = run.store.change("a", &act).unwrap();
        run.store.undo(&undo).unwrap();
    }
    fake.state().offline = false;
    run.sync();
    run.sent();
    assert!(!run.shows("a"));
    assert!(fake.state().labels_of("m5").contains(&"STARRED".into()));
    assert!(!fake.state().labels_of("m2").contains(&"INBOX".into()));

    // A sync leaves alone what waits, and nobody tells it again.
    let nothing = run.store.change("b", &Act::Unread(true)).unwrap();
    fake.state().relabel("m4", &["INBOX"]);
    run.sync();
    run.store.undo(&nothing).unwrap();
    run.sync();
    run.sent();
    assert_eq!(run.labels("m4"), {
        let mut there = fake.state().labels_of("m4");
        there.sort();
        there
    });

    // What was new with the act still goes.
    let undo = run.act("b", Act::Star(true));
    run.undo(&undo);
    run.sent();
    assert!(!fake.state().labels_of("m4").contains(&"STARRED".into()));
}

#[test]
fn an_old_answer_does_not_bring_back_what_was_archived_on_a_phone() {
    // Also if Gmail forgets meanwhile what happened, and everything is listed again.
    for forgets in [false, true] {
        let (fake, run, _) = ready(if forgets { "old-listed" } else { "old" });
        fake.state().slow_threads = Some(Duration::from_millis(1200));
        run.engine.complete_thread("b");
        eventually("the question is on its way", || {
            fake.state().calls.contains_key("slow")
        });
        fake.state().slow_threads = None;
        {
            let mut state = fake.state();
            state.relabel("m4", &[]);
            if forgets {
                state.oldest_history = state.history.len();
            }
        }
        run.sync();
        assert!(!run.shows("b"));
        std::thread::sleep(Duration::from_millis(1500));
        run.sync();
        assert!(!run.shows("b"), "forgets: {forgets}");
        assert!(run.shows("a"));
    }
}

#[test]
fn a_sync_goes_on_after_its_place_was_lost() {
    let (fake, first, path) = ready("no-place");
    drop(first);
    // As an older version of Lens left it, if it ended at the wrong moment.
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("DELETE FROM meta WHERE key = 'history'", [])
        .unwrap();
    fake.state().relabel("m4", &[]);
    let run = run(&fake, &path);
    run.up_to_date();
    eventually("the change is here", || !run.shows("b"));
}
