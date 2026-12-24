//! Lists outside the newest inbox mail, against a fake Gmail.

#![expect(clippy::unwrap_used, reason = "failing loudly is right here")]

#[expect(dead_code, reason = "shared, and none needs all of it")]
mod fake;

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use fake::{Fake, REFRESH, message};
use mail_core::{Act, Config, Engine, Event, Listing, Place, Status, Store, Summary};
use serde_json::{Value, json};

struct Running {
    engine: Engine,
    events: Receiver<Event>,
    store: Store,
}

fn database(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mail-places-{}-{name}", std::process::id()));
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

const ALL: usize = 100_000;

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

    fn sync(&self) {
        while self.events.try_recv().is_ok() {}
        self.engine.sync();
        self.up_to_date();
    }

    fn load(&self, place: &Place, top: bool) -> Result<bool, String> {
        assert!(self.engine.list(place, top));
        self.wait_for(|event| match event {
            Event::Listed { place: of, result } if of == *place => Some(result),
            _ => None,
        })
    }

    /// Goes on to the end of a list. Tells how many parts it took.
    fn load_all(&self, place: &Place) -> usize {
        let mut parts = 1;
        while self.load(place, false).unwrap() {
            parts += 1;
            assert!(parts < 200, "never ends");
        }
        parts
    }

    fn listing(&self, place: &Place) -> Listing {
        self.store.listing(place, ALL, false).unwrap()
    }

    /// The conversations in a list.
    fn ids(&self, place: &Place) -> Vec<String> {
        let rows = self.listing(place).rows.into_iter();
        rows.map(|(_, parts)| parts[0].thread_id.clone()).collect()
    }

    fn inbox(&self) -> Vec<String> {
        let inbox = self.store.inbox().unwrap();
        inbox.into_iter().map(|message| message.id).collect()
    }

    fn eventually(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn mail(ix: usize, labels: &[&str]) -> Value {
    let from = "Priya Shah <priya@x.example>";
    let date = 1_700_000_000_000 + ix as i64 * 1000;
    message(&format!("m{ix}"), date, from, "Hi", labels, None, "Hello")
}

fn names(range: impl DoubleEndedIterator<Item = usize>) -> Vec<String> {
    range.rev().map(|ix| format!("m{ix}")).collect()
}

fn ready(name: &str, messages: Vec<Value>) -> (Fake, Running) {
    let fake = Fake::start(0);
    fake.state().messages = messages;
    // Syncs only when asked to.
    fake.state().no_push = true;
    let run = run(&fake, &database(name));
    run.up_to_date();
    (fake, run)
}

#[test]
fn a_place_shows_what_is_here_and_gets_the_rest_part_by_part() {
    // Every tenth was answered in the inbox, so it is here from the start.
    let mut messages: Vec<_> = (0..70).map(|ix| mail(ix, &["SENT"])).collect();
    for ix in 0..7 {
        let mut question = mail(100 + ix, &["INBOX"]);
        question["threadId"] = format!("m{}", ix * 10).into();
        messages.push(question);
    }
    let (fake, run) = ready("sent", messages);
    let sent = Place::Sent;
    // With their text too, or that is counted below.
    run.eventually("conversations are complete", |run| {
        let rows = run.listing(&sent).rows;
        let has_text = |(_, parts): &(i64, Vec<Summary>)| parts.iter().all(|part| part.has_body);
        rows.len() == 7 && rows.iter().all(has_text)
    });
    let first = run.listing(&sent);
    assert!(first.unknown && first.loose && !first.whole);

    fake.state().calls.clear();
    assert!(run.load(&sent, true).unwrap());
    // Now it is complete as far as it goes, so the ones further down wait.
    let first = run.listing(&sent);
    assert!(!first.unknown && !first.loose && !first.whole);
    assert_eq!(run.ids(&sent), names(43..70));
    let loose = run.store.listing(&sent, ALL, true).unwrap();
    assert!(loose.loose && loose.rows.len() == 27 + 5);
    {
        // 25 messages, and not their text.
        let state = fake.state();
        let asked = state
            .calls
            .iter()
            .filter(|(path, _)| path.contains("/messages/"));
        assert_eq!(asked.map(|(_, times)| times).sum::<usize>(), 25);
    }
    assert!(run.load(&sent, false).unwrap());
    assert_eq!(run.ids(&sent), names(15..70));
    assert!(!run.load(&sent, false).unwrap());
    assert_eq!(run.ids(&sent), names(0..70));
    assert!(run.listing(&sent).whole);
    let few = run.store.listing(&sent, 10, false).unwrap();
    assert!(few.cut && few.rows.len() == 10);

    // That is known without asking.
    fake.state().offline = true;
    assert!(!run.load(&sent, false).unwrap());
    assert!(run.load(&Place::Starred, true).is_err());
    assert!(run.listing(&Place::Starred).unknown);
    fake.state().offline = false;
    assert!(!run.load(&Place::Starred, true).unwrap());
    assert!(run.listing(&Place::Starred).whole);
}

#[test]
fn every_place_has_its_own_mail() {
    let (_fake, run) = ready(
        "places",
        vec![
            mail(1, &["STARRED"]),
            mail(2, &["SENT"]),
            mail(3, &["DRAFT"]),
            mail(4, &["SPAM", "UNREAD"]),
            mail(5, &["TRASH", "STARRED", "Label_1"]),
            mail(6, &["Label_1"]),
            mail(7, &[]),
            mail(8, &["INBOX"]),
        ],
    );
    let label = Place::Label("Receipts".into());
    for (place, wanted) in [
        (Place::Starred, vec!["m1"]),
        (Place::Sent, vec!["m2"]),
        (Place::Drafts, vec!["m3"]),
        (Place::Spam, vec!["m4"]),
        (Place::Trash, vec!["m5"]),
        (Place::All, vec!["m8", "m7", "m6", "m2", "m1"]),
        (label, vec!["m6"]),
    ] {
        assert!(!run.load(&place, true).unwrap(), "{place:?}");
        assert_eq!(run.ids(&place), wanted, "{place:?}");
        assert!(run.listing(&place).whole);
        for id in wanted {
            assert!(run.store.listed_by(&place, id).unwrap().is_some());
        }
        assert_eq!(run.store.listed_by(&place, "m9").unwrap(), None);
    }
    assert_eq!(run.inbox(), ["m8"]);
    // Nobody has this label, not even Gmail.
    assert!(!run.load(&Place::Label("Nothing".into()), true).unwrap());
}

#[test]
fn older_inbox_mail_follows_in_the_tab_where_gmail_has_it() {
    let mut messages = vec![];
    for ix in 0..700 {
        // The labels alone would put half of them in the wrong tab.
        let mut it = mail(ix, &["INBOX", "CATEGORY_UPDATES"]);
        it["primary"] = (ix % 2 == 0).into();
        messages.push(it);
    }
    for ix in 700..930 {
        messages.push(mail(ix, &["INBOX", "CATEGORY_SOCIAL"]));
    }
    // Found by a search, far below what the list has.
    messages[4]["snippet"] = "zebra".into();
    let (fake, run) = ready("older", messages);
    let count = |primary: bool, label: &str| {
        let inbox = run.store.inbox().unwrap().into_iter();
        let ids = inbox
            .filter(|it| it.primary == primary && it.label_ids.iter().any(|id| id == label))
            .map(|it| it.id);
        ids.collect::<Vec<_>>()
    };
    let updates = "CATEGORY_UPDATES";
    assert_eq!(count(true, updates).len(), 200);
    assert!(run.engine.search(1, "zebra"));
    run.wait_for(|event| matches!(event, Event::Found { .. }).then_some(()));
    assert_eq!(run.store.conversation("m4").unwrap().len(), 1);
    assert!(!run.inbox().contains(&"m4".into()));
    run.eventually("the text is here", |run| {
        let inbox = run.store.inbox().unwrap();
        inbox.iter().all(|message| message.has_body)
    });

    // The first part starts right below what is here, and leaves no gap.
    assert!(run.load(&Place::Tab(0), false).unwrap());
    let even = |from: usize| -> Vec<String> { names((from..700).step_by(2)) };
    assert_eq!(count(true, updates), even(250));
    assert_eq!(count(false, updates).len(), 200);
    fake.state().calls.clear();
    // Gmail's search is asked now and then what is in the primary tab. That must not undo it.
    fake.state().add(mail(2000, &["INBOX"]));
    run.sync();
    assert_eq!(count(true, updates), even(250));

    run.load_all(&Place::Tab(0));
    assert_eq!(count(true, updates), even(0));
    run.load_all(&Place::Tab(1));
    assert_eq!(count(false, updates).len(), 350);
    run.load_all(&Place::Tab(3));
    assert_eq!(count(false, "CATEGORY_SOCIAL").len(), 230);
    // Its text comes by itself, and the rest of the conversation when someone stops at it.
    run.eventually("the older text is here", |run| {
        run.store.body("m0").unwrap().is_some()
    });
    assert!(run.store.is_left_alone("m0").unwrap());
    assert!(!run.store.is_left_alone("m2000").unwrap() || run.store.is_whole("m2000").unwrap());
    run.engine.complete_thread("m0");
    run.eventually("the conversation is complete", |run| {
        run.store.is_whole("m0").unwrap()
    });
    assert!(run.inbox().contains(&"m0".into()));
}

#[test]
fn mail_of_the_same_second_is_not_skipped() {
    let messages = (0..90).map(|ix| {
        let mut it = mail(ix, &["SENT"]);
        it["internalDate"] = (1_700_000_000_000 + ix as i64 / 60).to_string().into();
        it
    });
    let (_fake, run) = ready("second", messages.collect());
    run.load_all(&Place::Sent);
    assert_eq!(run.ids(&Place::Sent).len(), 90);
}

#[test]
fn a_sync_keeps_followed_places_right() {
    let mut messages: Vec<_> = (0..40).map(|ix| mail(ix, &["SENT"])).collect();
    messages.extend((40..80).map(|ix| mail(ix, &[])));
    messages.push(mail(80, &["TRASH"]));
    let (fake, run) = ready("follow", messages);
    let label = Place::Label("Receipts".into());
    run.load(&Place::Sent, true).unwrap();
    run.load(&Place::Starred, true).unwrap();
    run.load(&label, true).unwrap();
    assert_eq!(run.ids(&Place::Sent), names(15..40));
    {
        let mut state = fake.state();
        // Sent from a phone, starred and labeled there, and taken out of the trash.
        state.add(mail(90, &["SENT"]));
        state.relabel("m50", &["STARRED"]);
        state.relabel("m51", &["Label_1"]);
        state.relabel("m20", &["SENT", "STARRED"]);
        state.relabel("m80", &["SENT"]);
        // Below the part of the list that is here. It would leave a hole.
        state.relabel("m45", &["SENT"]);
        state.relabel("m3", &["SENT", "Label_1"]);
    }
    run.sync();
    let mut sent = names(15..40);
    sent.splice(0..0, ["m90", "m80", "m45"].map(String::from));
    assert_eq!(run.ids(&Place::Sent), sent);
    assert_eq!(run.ids(&Place::Starred), ["m50", "m20"]);
    assert_eq!(run.ids(&label), ["m51", "m3"]);
    assert!(run.inbox().is_empty());
    // m3 came with its label, and waits until the list gets there.
    let loose = run.store.listing(&Place::Sent, ALL, true).unwrap();
    assert!(loose.loose && loose.rows.len() == sent.len() + 1);
    run.load_all(&Place::Sent);
    assert_eq!(run.ids(&Place::Sent).len(), 43);

    // Too much to follow one by one. The list says so, and starts over when it is looked at.
    for ix in 40..80 {
        fake.state().relabel(&format!("m{ix}"), &[]);
    }
    for ix in 200..320 {
        let old = mail(ix, &[]);
        fake.state().messages.push(old);
        fake.state().relabel(&format!("m{ix}"), &["STARRED"]);
    }
    run.sync();
    assert!(run.listing(&Place::Starred).unknown);
    run.load_all(&Place::Starred);
    assert_eq!(run.ids(&Place::Starred).len(), 121);
}

#[test]
fn looking_again_finds_what_is_missing_at_the_top() {
    let (fake, run) = ready("top", (0..60).map(|ix| mail(ix, &["SENT"])).collect());
    run.load_all(&Place::Sent);
    // As if Gmail had never told.
    let new: Vec<_> = (60..100).map(|ix| mail(ix, &["SENT"])).collect();
    fake.state().messages.extend(new);
    assert!(run.load(&Place::Sent, true).unwrap());
    // More is missing than one part has, so the rest waits, without a hole.
    let listing = run.listing(&Place::Sent);
    assert!(!listing.whole && !listing.loose);
    assert_eq!(run.ids(&Place::Sent), names(75..100));
    run.load_all(&Place::Sent);
    assert_eq!(run.ids(&Place::Sent), names(0..100));
}

#[test]
fn starting_over_forgets_how_far_lists_went() {
    let (fake, run) = ready("over", (0..60).map(|ix| mail(ix, &["SENT"])).collect());
    run.load_all(&Place::Sent);
    fake.state().history = vec![json!({}); 50];
    fake.state().oldest_history = 50;
    run.sync();
    assert!(run.listing(&Place::Sent).unknown);
    assert!(run.load(&Place::Sent, true).unwrap());
    assert_eq!(run.ids(&Place::Sent), names(35..60));
    run.engine.sign_out();
    run.wait_for(|event| matches!(event, Event::Status(Status::SignedOut { .. })).then_some(()));
    assert!(run.listing(&Place::Sent).unknown && run.ids(&Place::Sent).is_empty());
    assert!(!run.engine.list(&Place::Sent, true));
}

#[test]
fn putting_back_from_the_trash_and_the_spam() {
    let mut answer = mail(2, &["SENT", "TRASH"]);
    answer["threadId"] = "m1".into();
    let (fake, mut run) = ready(
        "back",
        vec![
            mail(1, &["TRASH"]),
            answer,
            mail(3, &["SPAM", "UNREAD"]),
            mail(4, &["SENT", "TRASH"]),
        ],
    );
    run.load(&Place::Trash, true).unwrap();
    run.load(&Place::Spam, true).unwrap();
    assert_eq!(run.ids(&Place::Trash), ["m4", "m1"]);
    let sent = |run: &Running| run.eventually("sent", |run| !run.store.has_unsent().unwrap());
    let labels = |id: &str| {
        let mut labels = fake.state().labels_of(id);
        labels.sort();
        labels
    };

    let mut undos = vec![];
    for thread in ["m1", "m3", "m4"] {
        undos.push(run.store.change(thread, &Act::PutBack).unwrap());
        run.engine.send_changes();
        sent(&run);
    }
    assert!(run.ids(&Place::Trash).is_empty() && run.ids(&Place::Spam).is_empty());
    assert_eq!(run.inbox(), ["m3", "m1"]);
    // Only what was received is in the inbox.
    assert_eq!(labels("m1"), ["INBOX"]);
    assert_eq!(labels("m2"), ["SENT"]);
    assert_eq!(labels("m3"), ["INBOX", "UNREAD"]);
    assert_eq!(labels("m4"), ["SENT"]);
    for undo in undos.iter().rev() {
        run.store.undo(undo).unwrap();
    }
    run.engine.send_changes();
    sent(&run);
    assert_eq!(labels("m1"), ["TRASH"]);
    assert_eq!(labels("m2"), ["SENT", "TRASH"]);
    assert_eq!(labels("m3"), ["SPAM", "UNREAD"]);
    assert_eq!(labels("m4"), ["SENT", "TRASH"]);
    assert!(run.inbox().is_empty());

    // From the spam to the trash and back, and the other way around.
    let undo = run.store.change("m3", &Act::Trash).unwrap();
    assert!(run.ids(&Place::Spam).is_empty());
    assert_eq!(run.ids(&Place::Trash), ["m4", "m3", "m1"]);
    run.store.undo(&undo).unwrap();
    assert_eq!(run.ids(&Place::Spam), ["m3"]);
    run.store.change("m4", &Act::Spam).unwrap();
    assert_eq!(run.ids(&Place::Trash), ["m1"]);
    // A star goes on what is there.
    run.store.change("m3", &Act::Star(true)).unwrap();
    let spam = run.listing(&Place::Spam).rows;
    let m3 = spam.iter().find(|(_, parts)| parts[0].id == "m3").unwrap();
    assert!(m3.1[0].label_ids.contains(&"STARRED".into()));
    // Outside of both there is nothing to put back.
    fake.state().changes.clear();
    fake.state().add(mail(9, &["INBOX"]));
    run.sync();
    sent(&run);
    fake.state().changes.clear();
    run.store.change("m9", &Act::PutBack).unwrap();
    assert!(!run.store.has_unsent().unwrap());
}

#[test]
fn many_are_put_back_together_and_undone_together() {
    let ids: Vec<_> = (0..7).map(|ix| format!("m{ix}")).collect();
    let trash = (0..7).map(|ix| mail(ix, &["TRASH"])).collect();
    let (fake, mut run) = ready("many-back", trash);
    run.load(&Place::Trash, true).unwrap();
    let sent = |run: &Running| run.eventually("sent", |run| !run.store.has_unsent().unwrap());
    let all_have = |label: &str| {
        let state = fake.state();
        ids.iter().all(|id| state.labels_of(id) == [label])
    };
    let undo = run.store.change_all(&ids, &Act::PutBack).unwrap();
    run.engine.send_changes();
    sent(&run);
    assert!(run.ids(&Place::Trash).is_empty() && run.inbox().len() == 7);
    assert!(all_have("INBOX"));
    run.store.undo(&undo).unwrap();
    run.engine.send_changes();
    sent(&run);
    assert!(run.ids(&Place::Trash).len() == 7 && run.inbox().is_empty());
    assert!(all_have("TRASH"));
}

#[test]
fn a_list_waits_out_a_rate_limit_and_says_what_went_wrong() {
    let (fake, run) = ready("limited", (0..30).map(|ix| mail(ix, &["SENT"])).collect());
    fake.state().rate_limited = 3;
    assert!(run.load(&Place::Sent, true).unwrap());
    fake.state().offline = true;
    assert_eq!(
        run.load(&Place::Sent, false).unwrap_err(),
        "Can't reach Gmail"
    );
    // What is here stays, and does not pass for all of it.
    let listing = run.listing(&Place::Sent);
    assert!(listing.rows.len() == 25 && !listing.whole);
    let loose = run.store.listing(&Place::Sent, ALL, true).unwrap();
    assert!(!loose.loose);
}
