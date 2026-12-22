//! What the user does to mail, against a fake Gmail.

#[allow(dead_code)]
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
        !self.store.conversation(thread).unwrap().is_empty()
    }

    fn labels(&self, id: &str) -> Vec<String> {
        let found = self.store.conversations().unwrap().into_iter().flatten();
        let mut found = found.filter(|part| part.id == id);
        let mut labels = found.next().map(|part| part.label_ids).unwrap_or_default();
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
    assert!(changes[0].starts_with("/threads/a/modify "));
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
    let changes = &fake.state().changes;
    assert_eq!(changes[0], "/threads/a/trash");
    assert_eq!(changes[1], "/threads/a/untrash");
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
