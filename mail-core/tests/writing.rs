//! Drafts and sending, against a fake Gmail. What counts most: no mail goes out twice.

#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "failing loudly is right here"
)]

#[expect(dead_code, reason = "shared, and none needs all of it")]
mod fake;

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_URL_SAFE};
use fake::{Fake, Line, Mishap, REFRESH, attach, header, message};
use mail_core::{
    Config, Draft, Engine, Event, Leaving, Place, Status, Store, forward, new_mail, reply,
};
use serde_json::{Value, json};

const ME: &str = "me@personal.example";

struct Running {
    engine: Engine,
    events: Receiver<Event>,
    store: Store,
}

fn database(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mail-writing-{}-{name}", std::process::id()));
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

#[track_caller]
fn eventually(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Long enough for anything that would still be sent.
fn a_while() {
    std::thread::sleep(Duration::from_millis(1500));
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

    fn sync(&self) {
        while self.events.try_recv().is_ok() {}
        self.engine.sync();
        self.up_to_date();
    }

    fn save(&mut self, draft: &mut Draft) -> i64 {
        self.store.save_draft(draft).unwrap();
        self.engine.send_mail();
        draft.id.unwrap()
    }

    fn send(&mut self, draft: &mut Draft, wait: u64) -> i64 {
        let id = self.save(draft);
        let wait = Duration::from_millis(wait);
        self.store.send_draft(id, wait).unwrap();
        self.engine.send_mail();
        id
    }

    fn sent(&self) -> i64 {
        self.wait_for(|event| match event {
            Event::Sent { draft } => Some(draft),
            Event::NotSent { why, .. } => panic!("{why}"),
            _ => None,
        })
    }

    fn saved(&self) {
        eventually("the draft is at Gmail", || {
            !self.store.has_unsaved_drafts().unwrap()
        });
    }
}

fn mailbox() -> Fake {
    let fake = Fake::start(0);
    let mut plan = message(
        "m1",
        1_700_000_000_000,
        "Bo <bo@x.example>",
        "Plan",
        &["INBOX"],
        None,
        "One\nTwo",
    );
    plan["threadId"] = "plan".into();
    let headers = plan["payload"]["headers"].as_array_mut().unwrap();
    headers.push(json!({ "name": "Message-Id", "value": "<m1@x.example>" }));
    headers.push(json!({ "name": "References", "value": "<m0@x.example>" }));
    attach(
        &mut plan,
        "Größe.pdf",
        "application/pdf",
        None,
        b"%PDF \x00\xff bytes",
    );
    fake.state().messages = vec![plan];
    fake.state().senders = vec![
        json!({ "sendAsEmail": ME, "displayName": "Me Myself", "isPrimary": true,
            "isDefault": true, "signature": "<div>Me<br><b>Boss</b></div>" }),
        json!({ "sendAsEmail": "me@work.example", "displayName": "Work",
            "verificationStatus": "accepted" }),
        json!({ "sendAsEmail": "no@work.example", "verificationStatus": "pending" }),
    ];
    fake
}

fn ready(name: &str) -> (Fake, Running, PathBuf) {
    let (fake, path) = (mailbox(), database(name));
    let run = run(&fake, &path);
    run.up_to_date();
    eventually("the message and the settings are here", || {
        run.store.body("m1").unwrap().is_some() && !run.store.senders().unwrap().is_empty()
    });
    (fake, run, path)
}

fn letter(text: &str) -> Draft {
    let mut draft = new_mail(&[]);
    draft.to = "Cy <cy@x.example>".into();
    draft.subject = "Hello".into();
    draft.body = text.into();
    draft
}

fn outgoing(fake: &Fake) -> Vec<String> {
    let state = fake.state();
    let all = state.outgoing.iter();
    all.map(|raw| String::from_utf8(raw.clone()).unwrap())
        .collect()
}

fn text(message: &Value) -> String {
    let data = message["payload"]["parts"][0]["body"]["data"]
        .as_str()
        .unwrap();
    String::from_utf8(BASE64_URL_SAFE.decode(data).unwrap()).unwrap()
}

/// What the drafts at Gmail say.
fn drafts(fake: &Fake) -> Vec<String> {
    let state = fake.state();
    let find = |id: &String| state.messages.iter().find(|it| it["id"] == **id).unwrap();
    let drafts = state.drafts.iter();
    drafts
        .map(|(_, id)| text(find(id)).trim_end().to_owned())
        .collect()
}

#[test]
fn an_answer_joins_its_conversation() {
    let (fake, mut run, _) = ready("answer");
    let senders = run.store.senders().unwrap();
    assert_eq!(senders.len(), 2);
    let original = run.store.original("m1").unwrap().unwrap();
    let mut draft = reply(&original, ME, &senders, false);
    assert!(!draft.unsure_where);
    draft.body.insert_str(0, "Fine by me. ¡Olé! 👍");
    let id = run.send(&mut draft, 0);
    assert_eq!(run.sent(), id);
    let mail = outgoing(&fake);
    assert_eq!(mail.len(), 1);
    assert!(mail[0].contains(
        "In-Reply-To: <m1@x.example>\r\nReferences: <m0@x.example>\r\n <m1@x.example>\r\n"
    ));
    assert!(mail[0].contains("Subject: Re: Plan\r\n"), "{}", mail[0]);
    assert!(
        mail[0]
            .contains("From: Me Myself\r\n <me@personal.example>\r\nTo: Bo\r\n <bo@x.example>\r\n")
    );
    {
        let state = fake.state();
        let sent = state.messages.last().unwrap();
        assert_eq!(sent["threadId"], "plan");
        assert!(
            text(sent).starts_with("Fine by me. ¡Olé! 👍\r\n\r\n-- \r\nMe\r\nBoss\r\n\r\nOn "),
            "{}",
            text(sent)
        );
        assert!(text(sent).ends_with("> One\r\n> Two\r\n\r\n"));
        assert!(state.drafts.is_empty());
    }
    // Shown at once, and nothing is left behind.
    eventually("the conversation has it", || {
        let parts = run.store.conversation("plan").unwrap();
        parts.len() == 2 && parts[1].has_body
    });
    assert!(run.store.drafts().unwrap().is_empty());
    assert!(run.store.outbox().unwrap().is_empty());
}

#[test]
fn a_changed_draft_leaves_nothing_in_the_list_of_drafts() {
    let (_fake, mut run, database) = ready("changed");
    let db = rusqlite::Connection::open(database).unwrap();
    let listed = || -> i64 {
        let sql = "SELECT count(*) FROM message_labels WHERE label_id = 'DRAFT'";
        db.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let mut draft = letter("One");
    run.save(&mut draft);
    run.saved();
    assert!(run.engine.list(&Place::Drafts, true));
    eventually("the list has it", || listed() == 1);
    draft.body = "One two".into();
    run.send(&mut draft, 0);
    run.sent();
    assert_eq!(listed(), 0);
}

#[test]
fn a_forward_takes_the_files_along() {
    let (fake, mut run, _) = ready("forward");
    let original = run.store.original("m1").unwrap().unwrap();
    let mut draft = forward(&original, &[]);
    assert_eq!(draft.files.len(), 2);
    draft.to = "cy@x.example".into();
    run.store.attach(&mut draft, "a/b.txt", b"mine").unwrap();
    run.send(&mut draft, 0);
    run.sent();
    let state = fake.state();
    let parts = state.messages.last().unwrap()["payload"]["parts"].clone();
    let file = |ix: usize| {
        let bytes = BASE64_URL_SAFE.decode(parts[ix]["body"]["file"].as_str().unwrap());
        (
            parts[ix]["filename"].as_str().unwrap().to_owned(),
            bytes.unwrap(),
        )
    };
    assert_eq!(
        file(2),
        ("Größe.pdf".into(), b"%PDF \x00\xff bytes".to_vec())
    );
    assert_eq!(file(3).1, b"mine");
}

#[test]
fn can_be_taken_back_until_it_leaves() {
    let (fake, mut run, _) = ready("undo");
    let mut draft = letter("Oops");
    let id = run.send(&mut draft, 60_000);
    assert!(matches!(
        run.store.outbox().unwrap()[0].state,
        Leaving::Waiting(_)
    ));
    // It cannot change under way.
    let mut other = draft.clone();
    other.body = "Changed".into();
    assert_ne!(run.save(&mut other), id);
    assert!(run.store.take_back(id).unwrap());
    assert_eq!(run.store.draft(id).unwrap().unwrap().body, "Oops");
    a_while();
    assert!(outgoing(&fake).is_empty());
    assert!(!run.store.take_back(id).unwrap());
}

#[test]
fn is_never_sent_twice() {
    let mishaps = [
        (Mishap::Unanswered, 1),
        (Mishap::Lost, 1),
        (Mishap::Confused, 1),
        (Mishap::Late(Duration::from_millis(300)), 1),
        (Mishap::Refused(503, "backendError"), 1),
        (Mishap::Refused(429, "userRateLimitExceeded"), 1),
        (Mishap::Vanished, 0),
    ];
    std::thread::scope(|scope| {
        for (ix, (mishap, times)) in mishaps.into_iter().enumerate() {
            scope.spawn(move || {
                let (fake, mut run, _) = ready(&format!("mishap{ix}"));
                fake.state().mishaps.push_back(mishap);
                let id = run.send(&mut letter("Once"), 0);
                let settled = run.wait_for(|event| match event {
                    Event::Sent { .. } => Some(1),
                    Event::Unclear { .. } => Some(0),
                    Event::NotSent { why, .. } => panic!("{mishap:?}: {why}"),
                    _ => None,
                });
                assert_eq!(settled, times, "{mishap:?}");
                run.sync();
                a_while();
                assert_eq!(outgoing(&fake).len(), times, "{mishap:?}");
                if times == 1 {
                    assert!(run.store.outbox().unwrap().is_empty());
                    return;
                }
                // The user is told, looks, and says that it did not arrive.
                assert_eq!(run.store.outbox().unwrap()[0].state, Leaving::Unclear);
                assert!(!run.store.take_back(id).unwrap());
                run.store.settle_unclear(id, false).unwrap();
                let mut draft = run.store.draft(id).unwrap().unwrap();
                run.send(&mut draft, 0);
                run.sent();
                assert_eq!(outgoing(&fake).len(), 1);
            });
        }
    });
}

/// Leaves everything as it is when the power fails during the request.
fn crash_while_sending(name: &str, got_through: bool) {
    let (fake, mut run_, path) = ready(name);
    let id = run_.send(&mut letter("Once"), 60_000);
    eventually("the draft is at Gmail", || fake.state().drafts.len() == 1);
    a_while();
    drop(run_);
    a_while();
    let db = rusqlite::Connection::open(&path).unwrap();
    let asked = jiff::Timestamp::now().as_millisecond();
    let sql = "UPDATE outbox SET state = 'sending', due = ?1, asked = ?1, tries = 1";
    assert_eq!(db.execute(sql, [asked]).unwrap(), 1);
    if got_through {
        let draft = fake.state().drafts[0].0.clone();
        fake.state().send_draft(&draft);
    }
    Store::open(&path)
        .unwrap()
        .wait_again(Duration::ZERO)
        .unwrap();
    let run = run(&fake, &path);
    assert_eq!(run.sent(), id);
    a_while();
    assert_eq!(outgoing(&fake).len(), 1);
    assert!(run.store.outbox().unwrap().is_empty());
}

#[test]
fn a_crash_before_the_request_does_not_lose_it() {
    crash_while_sending("crash-before", false);
}

#[test]
fn a_crash_after_the_request_does_not_repeat_it() {
    crash_while_sending("crash-after", true);
}

/// For a mail that waits, with the answer to saving it.
fn at_gmail(fake: &Fake) {
    eventually("the draft is at Gmail", || fake.state().drafts.len() == 1);
    a_while();
}

/// The user sends the first draft from a phone.
fn send_from_phone(fake: &Fake) {
    let draft = fake.state().drafts[0].0.clone();
    fake.state().send_draft(&draft);
}

fn write(database: &Path, sql: &str) {
    let db = rusqlite::Connection::open(database).unwrap();
    db.execute_batch(sql).unwrap();
}

/// The time to undo is over.
const DUE: &str = "UPDATE outbox SET due = 1;";

impl Running {
    fn not_sent(&self) -> String {
        self.wait_for(|event| match event {
            Event::NotSent { why, .. } => Some(why),
            Event::Sent { .. } => panic!("it says that it was sent"),
            _ => None,
        })
    }
}

#[test]
fn what_a_phone_has_sent_does_not_go_out_again_when_the_answer_to_saving_it_got_lost() {
    std::thread::scope(|scope| {
        for (ix, (was_saved, renames)) in
            [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .enumerate()
        {
            scope.spawn(move || {
                let (fake, mut run, _) = ready(&format!("phone{ix}"));
                let mut draft = letter("Only once");
                if was_saved {
                    draft.body = "Only".into();
                    run.save(&mut draft);
                    run.saved();
                    draft.body = "Only once".into();
                }
                fake.state().phone_sends = Some(renames);
                let id = run.send(&mut draft, 0);
                let why = run.not_sent();
                assert!(why.contains("already sent"), "{why}");
                a_while();
                assert_eq!(outgoing(&fake).len(), 1);
                assert!(run.store.outbox().unwrap().is_empty());
                let mut draft = run.store.draft(id).unwrap().unwrap();
                assert_eq!(draft.body, "Only once");
                assert_eq!(draft.failure, Some(why));
                // Now it is the user's choice.
                run.send(&mut draft, 0);
                run.sent();
                assert_eq!(outgoing(&fake).len(), 2);
            });
        }
    });
}

#[test]
fn an_open_draft_that_a_phone_has_sent_says_so_when_it_is_sent() {
    let (fake, mut run, _) = ready("phone-idle");
    fake.state().phone_sends = Some(false);
    let mut draft = letter("Only once");
    let id = run.save(&mut draft);
    run.store.set_open_draft(Some(id)).unwrap();
    eventually("the phone has sent it", || outgoing(&fake).len() == 1);
    a_while();
    // It stays, is not saved again, and other drafts still come in.
    assert!(run.store.draft(id).unwrap().is_some());
    assert!(drafts(&fake).is_empty());
    let raw = raw("From elsewhere");
    fake.state().put_draft(None, None, &raw);
    run.sync();
    eventually("the other draft is here", || {
        run.store.drafts().unwrap().len() == 2
    });
    // Like the window, which only saves what is different.
    run.store.send_draft(id, Duration::ZERO).unwrap();
    run.engine.send_mail();
    let why = run.not_sent();
    assert!(why.contains("already sent"), "{why}");
    a_while();
    assert_eq!(outgoing(&fake).len(), 1);
}

#[test]
fn what_a_phone_writes_does_not_get_under_a_draft_that_is_just_opening() {
    let (fake, mut run, _) = ready("phone-edits");
    let mut draft = letter("As it was here");
    let id = run.save(&mut draft);
    run.saved();
    // Like the window, which needs a moment until it is there.
    let shown = run.store.open_draft(id).unwrap().unwrap();
    let place = fake.state().drafts[0].0.clone();
    let theirs = raw("Written on the phone");
    fake.state().put_draft(Some(&place), None, &theirs);
    run.sync();
    a_while();
    // The user sends without typing, so nothing is saved before.
    run.store.send_draft(id, Duration::ZERO).unwrap();
    run.engine.send_mail();
    run.sent();
    let sent = outgoing(&fake);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains(&shown.body), "{sent:?}");
}

#[test]
fn new_words_go_out_although_a_phone_has_sent_the_old_ones() {
    let (fake, mut run, _) = ready("phone-new");
    fake.state().phone_sends = Some(false);
    let mut draft = letter("Old words");
    run.save(&mut draft);
    eventually("the phone has sent it", || outgoing(&fake).len() == 1);
    draft.body = "New words".into();
    run.send(&mut draft, 0);
    run.sent();
    let out = outgoing(&fake);
    assert_eq!(out.len(), 2);
    assert!(out[1].contains("New words"));
}

#[test]
fn a_mail_that_is_gone_at_gmail_comes_back_whole_or_not_at_all() {
    let (fake, mut run, path) = ready("gone");
    let id = run.send(&mut letter("Only once"), 60_000);
    at_gmail(&fake);
    send_from_phone(&fake);
    // As if Lens ended in the middle: what was written until then must not stay.
    write(
        &path,
        "CREATE TRIGGER ends BEFORE DELETE ON outbox BEGIN SELECT RAISE(ABORT, 'ends'); END;",
    );
    write(&path, DUE);
    run.engine.send_mail();
    a_while();
    assert_eq!(run.store.outbox().unwrap().len(), 1);
    write(&path, "DROP TRIGGER ends;");
    run.engine.send_mail();
    let why = run.not_sent();
    assert!(why.contains("sent or deleted"), "{why}");
    a_while();
    assert_eq!(outgoing(&fake).len(), 1);
    assert!(run.store.outbox().unwrap().is_empty());
    assert!(run.store.draft(id).unwrap().is_some());
}

#[test]
fn a_mail_that_was_not_sent_is_a_draft_again_or_still_unclear() {
    let (fake, mut run, path) = ready("settle");
    fake.state().mishaps.push_back(Mishap::Vanished);
    let id = run.send(&mut letter("Never sent"), 0);
    run.wait_for(|event| matches!(event, Event::Unclear { .. }).then_some(()));
    write(
        &path,
        "CREATE TRIGGER ends BEFORE UPDATE OF gmail_draft ON drafts
         BEGIN SELECT RAISE(ABORT, 'ends'); END;",
    );
    run.store.settle_unclear(id, false).unwrap_err();
    assert_eq!(run.store.outbox().unwrap()[0].state, Leaving::Unclear);
    write(&path, "DROP TRIGGER ends;");
    run.store.settle_unclear(id, false).unwrap();
    // Looking at Gmail, where the old draft is gone, leaves it alone.
    run.sync();
    a_while();
    assert_eq!(run.store.draft(id).unwrap().unwrap().body, "Never sent");
    assert!(outgoing(&fake).is_empty());
}

#[test]
fn new_words_are_not_taken_for_a_mail_that_went_out_before() {
    let (fake, mut run, path) = ready("stale");
    let mut draft = letter("First words");
    let id = run.send(&mut draft, 60_000);
    at_gmail(&fake);
    // An earlier try did not get through, and the user has sent it from a phone since.
    let asks = format!("/me/drafts/{}", fake.state().drafts[0].0);
    send_from_phone(&fake);
    fake.state().calls.remove(&asks);
    fake.state().line = Some(Line {
        round_trip: Duration::from_millis(700),
        bytes_per_second: 10_000_000,
    });
    write(&path, "UPDATE outbox SET tries = 1, asked = 1, due = 1;");
    run.engine.send_mail();
    eventually("Lens asks for the draft", || {
        fake.state().calls.contains_key(&asks)
    });
    // While the answer is on its way, the user changes it and sends it again.
    assert!(run.store.take_back(id).unwrap());
    draft = run.store.draft(id).unwrap().unwrap();
    draft.body = "Better words".into();
    assert_eq!(run.send(&mut draft, 1500), id);
    assert_eq!(run.sent(), id);
    let out = outgoing(&fake);
    assert_eq!(out.len(), 2);
    assert!(out[1].contains("Better words"));
}

#[test]
fn waits_while_lens_is_closed_and_while_offline() {
    let (fake, mut run_, path) = ready("closed");
    let id = run_.send(&mut letter("Later"), 300);
    drop(run_);
    a_while();
    assert!(outgoing(&fake).is_empty());
    // Opened again, there is time to change one's mind.
    let mut store = Store::open(&path).unwrap();
    store.wait_again(Duration::from_secs(60)).unwrap();
    let mut run = run(&fake, &path);
    a_while();
    assert!(outgoing(&fake).is_empty());
    assert!(store.take_back(id).unwrap());

    fake.state().offline = true;
    let mut draft = store.draft(id).unwrap().unwrap();
    run.send(&mut draft, 0);
    a_while();
    assert!(matches!(
        run.store.outbox().unwrap()[0].state,
        Leaving::Waiting(_)
    ));
    fake.state().offline = false;
    run.sent();
    a_while();
    assert_eq!(outgoing(&fake).len(), 1);
}

#[test]
fn a_refused_mail_comes_back_with_the_reason() {
    let (fake, mut run, _) = ready("refused");
    let refusal = Mishap::Refused(400, "Invalid To header");
    fake.state().mishaps.push_back(refusal);
    let id = run.send(&mut letter("Hi"), 0);
    let why = run.wait_for(|event| match event {
        Event::NotSent { draft, why } if draft == id => Some(why),
        _ => None,
    });
    assert_eq!(why, "Gmail did not take it: Invalid To header");
    let mut draft = run.store.draft(id).unwrap().unwrap();
    assert_eq!(draft.failure, Some(why));
    assert!(run.store.outbox().unwrap().is_empty());
    run.send(&mut draft, 0);
    run.sent();
    assert_eq!(outgoing(&fake).len(), 1);

    // These do not even leave.
    for (to, why) in [("", "Add someone"), ("bo", "“bo” is not")] {
        let mut draft = letter("Hi");
        draft.to = to.into();
        run.store.save_draft(&mut draft).unwrap();
        let error = run.store.send_draft(draft.id.unwrap(), Duration::ZERO);
        assert!(error.unwrap_err().to_string().starts_with(why));
    }
}

#[test]
fn drafts_are_saved_at_gmail_once() {
    let (fake, mut run, _) = ready("drafts");
    // Both the first save and a later one do not hear back.
    fake.state().drafts_silent = 1;
    let mut draft = letter("One");
    let id = run.save(&mut draft);
    run.saved();
    draft.body = "One two".into();
    fake.state().drafts_silent = 1;
    assert_eq!(run.save(&mut draft), id);
    run.saved();
    assert_eq!(drafts(&fake), ["One two"]);
    run.sync();
    a_while();
    let kept = run.store.drafts().unwrap();
    assert_eq!(kept.len(), 1);
    // A new mail is in no conversation, but Gmail lists it as one.
    assert!(kept[0].thread_id.is_none() && kept[0].listed_in.is_some());

    // Thrown away, brought back, and thrown away for good.
    run.store.discard(id).unwrap();
    assert!(run.store.drafts().unwrap().is_empty());
    assert!(run.store.bring_back(id).unwrap());
    run.store.discard(id).unwrap();
    let db = rusqlite::Connection::open(path_of("drafts")).unwrap();
    db.execute("UPDATE drafts SET gone_at = 1", []).unwrap();
    run.engine.send_mail();
    eventually("it is gone at Gmail", || fake.state().drafts.is_empty());
    eventually("and here", || !run.store.bring_back(id).unwrap());
}

/// The database of the test with this name.
fn path_of(test: &str) -> PathBuf {
    let folders = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    let start = format!("mail-writing-{}-{test}", std::process::id());
    let mut found = folders.filter(|it| it.file_name().to_string_lossy() == start);
    found.next().unwrap().path().join("mail.db")
}

fn raw(text: &str) -> String {
    format!(
        "To: Cy <cy@x.example>\r\nSubject: Hello\r\nMessage-ID: <{}@gmail.example>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{text}",
        text.len()
    )
}

#[test]
fn a_draft_that_was_thrown_away_leaves_the_list_at_once() {
    let (fake, mut run, _) = ready("list");
    let mut draft = letter("One");
    let id = run.save(&mut draft);
    run.saved();
    let gmail_id = run.store.drafts().unwrap()[0].listed_in.clone().unwrap();
    let listed = |run: &Running| {
        let listing = run.store.listing(&Place::Drafts, 10, true).unwrap();
        let mut threads = listing.rows.into_iter().map(|it| it.1[0].thread_id.clone());
        threads.any(|it| it == gmail_id)
    };
    assert!(run.engine.list(&Place::Drafts, true));
    eventually("it is in the list", || listed(&run));
    run.store.discard(id).unwrap();
    assert!(!listed(&run));
    assert!(run.store.bring_back(id).unwrap());
    assert!(listed(&run));

    // It also stays away between the moment that Gmail deleted it and the next sync.
    run.store.discard(id).unwrap();
    let db = rusqlite::Connection::open(path_of("list")).unwrap();
    db.execute("UPDATE drafts SET gone_at = 1", []).unwrap();
    run.engine.send_mail();
    eventually("it is gone at Gmail", || fake.state().drafts.is_empty());
    eventually("and here", || run.store.draft(id).unwrap().is_none());
    assert!(!listed(&run));
}

#[test]
fn text_is_kept_when_two_places_change_a_draft() {
    let (fake, mut run, _) = ready("conflict");
    let mut draft = letter("Mine");
    let id = run.save(&mut draft);
    run.saved();
    let there = fake.state().drafts[0].0.clone();

    // Changed there only: that is the draft now.
    fake.state().put_draft(Some(&there), None, &raw("Theirs"));
    let body = |run: &Running| {
        let drafts = run.store.drafts().unwrap().into_iter();
        let mut bodies: Vec<_> = drafts.map(|it| it.start).collect();
        bodies.sort();
        bodies
    };
    run.sync();
    eventually("the other text is here", || body(&run) == ["Theirs"]);
    // An editor that still has the old text makes another one of it.
    draft.body = "Mine still".into();
    assert_ne!(run.save(&mut draft), id);
    run.saved();
    assert_eq!(drafts(&fake), ["Theirs", "Mine still"]);

    // Changed in both places.
    draft.body = "Mine again".into();
    let second = fake.state().drafts[1].0.clone();
    fake.state()
        .put_draft(Some(&second), None, &raw("Theirs again"));
    run.save(&mut draft);
    run.saved();
    run.sync();
    eventually("all three are here", || {
        body(&run) == ["Mine again", "Theirs", "Theirs again"]
    });
    assert_eq!(drafts(&fake).len(), 3);

    // Deleted there: only what is not saved yet survives.
    let all: Vec<_> = fake.state().drafts.iter().map(|it| it.0.clone()).collect();
    draft.body = "Mine survives".into();
    for id in &all {
        fake.state().delete_draft(id);
    }
    run.save(&mut draft);
    run.saved();
    run.sync();
    eventually("the others are gone", || body(&run) == ["Mine survives"]);
    assert_eq!(drafts(&fake), ["Mine survives"]);
}

#[test]
fn a_draft_with_formatting_stays_as_it_is_at_gmail() {
    let (fake, mut run, _) = ready("formatted");
    let html = "To: cy@x.example\r\nSubject: Hi\r\nMessage-ID: <f@gmail.example>\r\n\
        In-Reply-To: <m1@x.example>\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
        <div>A <b>bold</b> word<br>and more</div>";
    fake.state().put_draft(None, Some("plan"), html);
    run.sync();
    eventually("it is here", || run.store.drafts().unwrap().len() == 1);
    let note = run.store.drafts().unwrap().remove(0);
    assert_eq!(note.thread_id.as_deref(), Some("plan"));
    let mut draft = run.store.draft(note.id).unwrap().unwrap();
    assert_eq!(draft.body, "A bold word\nand more");
    draft.body += "!";
    run.save(&mut draft);
    run.saved();
    let texts = drafts(&fake);
    assert_eq!(texts.len(), 2);
    assert!(texts[0].contains("<b>bold</b>") && texts[1].ends_with("and more!"));
    // The copy still answers the same message.
    let last = fake.state().messages.last().unwrap().clone();
    assert_eq!(header(&last, "In-Reply-To"), "<m1@x.example>");
}

#[test]
fn asks_when_the_sender_wants_answers_elsewhere() {
    let (fake, mut run, path) = ready("elsewhere");
    // Nothing else asks about the message after this.
    eventually("the conversation is complete", || {
        run.store.is_whole("plan").unwrap()
    });
    let headers = json!({ "name": "Reply-To", "value": "List <list@x.example>" });
    fake.state().messages[0]["payload"]["headers"]
        .as_array_mut()
        .unwrap()
        .push(headers);
    // As if the message was stored by an older version.
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("UPDATE messages SET headers = NULL", [])
        .unwrap();
    let original = run.store.original("m1").unwrap().unwrap();
    let mut draft = reply(&original, ME, &[], false);
    assert!(draft.unsure_where);
    let id = run.send(&mut draft, 0);
    let why = run.wait_for(|event| match event {
        Event::NotSent { why, .. } => Some(why),
        _ => None,
    });
    assert!(why.contains("list@x.example"), "{why}");
    assert!(outgoing(&fake).is_empty());
    // The second time, the user knows.
    let mut draft = run.store.draft(id).unwrap().unwrap();
    run.send(&mut draft, 0);
    run.sent();
    // And it is learned for the other messages.
    run.sync();
    eventually("the next answer goes there", || {
        let original = run.store.original("m1").unwrap().unwrap();
        reply(&original, ME, &[], false).to == "List <list@x.example>"
    });
}

#[test]
fn signing_out_saves_drafts_first_and_leaves_none() {
    let (fake, mut run, _) = ready("sign-out");
    run.store.save_draft(&mut letter("Not lost")).unwrap();
    assert!(run.store.has_unsaved_drafts().unwrap());
    // One that waits is not sent by this.
    let mut waits = letter("Waits");
    run.store.save_draft(&mut waits).unwrap();
    run.store
        .send_draft(waits.id.unwrap(), Duration::from_secs(60))
        .unwrap();
    run.engine.sign_out();
    run.wait_for(|event| matches!(event, Event::Status(Status::SignedOut { .. })).then_some(()));
    a_while();
    assert!(run.store.drafts().unwrap().is_empty());
    let mut texts = drafts(&fake);
    texts.sort();
    assert_eq!(texts, ["Not lost", "Waits"]);
    assert!(outgoing(&fake).is_empty());
}

#[test]
fn suggests_people_by_how_well_the_user_knows_them() {
    let (_, mut run, _) = ready("people");
    run.send(&mut letter("Hi"), 0);
    run.sent();
    let original = run.store.original("m1").unwrap().unwrap();
    run.send(&mut reply(&original, ME, &[], false), 0);
    run.sent();
    eventually("it is in the conversation", || {
        run.store.conversation("plan").unwrap().len() == 2
    });
    let people = run.store.people().unwrap();
    assert_eq!(people[0].address, "bo@x.example");
    assert_eq!(people[0].name, "Bo");
}

#[test]
fn an_earlier_mail_to_the_same_people_is_not_taken_for_this_one() {
    for (ix, mishap) in [Mishap::Lost, Mishap::Vanished].into_iter().enumerate() {
        let (fake, mut run, _) = ready(&format!("earlier{ix}"));
        let original = run.store.original("m1").unwrap().unwrap();
        let mut first = reply(&original, ME, &[], false);
        first.body = "First answer".into();
        run.send(&mut first, 0);
        run.sent();
        let mut second = reply(&original, ME, &[], false);
        second.body = "Second answer, forgot this".into();
        fake.state().mishaps.push_back(mishap);
        let id = run.send(&mut second, 0);
        let sent = run.wait_for(|event| match event {
            Event::Sent { draft } => Some(draft == id),
            Event::Unclear { .. } => Some(false),
            _ => None,
        });
        assert_eq!(sent, mishap == Mishap::Lost);
        assert_eq!(outgoing(&fake).len(), if sent { 2 } else { 1 });
    }
}

#[test]
fn one_mail_that_gmail_cannot_take_does_not_hold_up_the_others() {
    let (fake, mut run, _) = ready("poison");
    fake.state().broken_draft = Some("Subject: Poison".into());
    let mut bad = letter("x");
    bad.subject = "Poison".into();
    let bad = run.send(&mut bad, 0);
    std::thread::sleep(Duration::from_millis(50));
    let good = run.send(&mut letter("fine"), 0);
    assert_eq!(run.sent(), good);
    // A draft that nobody has sent yet is saved, too.
    let mut other = letter("later");
    let other = run.save(&mut other);
    eventually("the other draft is saved", || {
        drafts(&fake).contains(&"later".into())
    });
    assert_ne!(bad, other);
    let why = run.wait_for(|event| match event {
        Event::NotSent { draft, why } if draft == bad => Some(why),
        _ => None,
    });
    assert!(why.contains("Gmail"), "{why}");
    assert_eq!(outgoing(&fake).len(), 1);
}
