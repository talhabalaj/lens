//! The whole engine against a fake Gmail.

#![expect(clippy::unwrap_used, reason = "failing loudly is right here")]

#[expect(dead_code, reason = "shared, and none needs all of it")]
mod fake;

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use fake::{Fake, Line, REFRESH, message};
use mail_core::{Config, Engine, Event, Images, Matches, Query, Status, Store, Summary};

struct Running {
    engine: Engine,
    events: Receiver<Event>,
    store: Store,
}

fn database(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mail-core-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder.join("mail.db")
}

fn run(fake: &Fake, database: &Path, token: Option<&str>) -> Running {
    let (send, events) = channel();
    // Before the engine, like the app does: only one connection can create the file.
    let store = Store::open(database).unwrap();
    let config = Config::fake(&fake.origin, database.to_owned(), token);
    Running {
        engine: Engine::start(config, move |event| {
            let _ = send.send(event);
        }),
        events,
        store,
    }
}

impl Running {
    /// Waits for a status that is not a step on the way, answering the browser if asked.
    fn settle(&self) -> Status {
        loop {
            match self.events.recv_timeout(Duration::from_secs(20)).unwrap() {
                Event::Status(
                    Status::Starting | Status::WaitingForBrowser | Status::Syncing { .. },
                ) => {}
                Event::Status(status) => return status,
                // Follows the redirect back to the app, like a browser.
                Event::OpenUrl(url) => {
                    ureq::get(&url).call().unwrap();
                }
                _ => {}
            }
        }
    }

    fn sync(&self) -> Status {
        self.engine.sync();
        self.settle()
    }

    fn wait_for<T>(&self, find: impl Fn(Event) -> Option<T>) -> T {
        loop {
            let event = self.events.recv_timeout(Duration::from_secs(20)).unwrap();
            if let Some(found) = find(event) {
                return found;
            }
        }
    }

    /// Waits until all bodies are here.
    fn bodies(&self) -> Vec<Summary> {
        let start = Instant::now();
        loop {
            let inbox = self.store.inbox().unwrap();
            if inbox.iter().all(|message| message.has_body) {
                return inbox;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn ids(&self) -> Vec<String> {
        let inbox = self.store.inbox().unwrap();
        inbox.into_iter().map(|message| message.id).collect()
    }
}

fn plain(ix: usize) -> serde_json::Value {
    message(
        &format!("m{ix}"),
        ix as i64 * 1000,
        "Priya Shah <priya@x.example>",
        &format!("Subject {ix}"),
        &["INBOX", "UNREAD"],
        None,
        "It's here & now",
    )
}

fn mailbox(count: usize) -> Fake {
    let fake = Fake::start(0);
    fake.state().messages = (0..count).map(plain).collect();
    fake
}

#[test]
fn signs_in_and_reads_the_newest_mail() {
    let fake = mailbox(520);
    fake.state().add(message(
        "rich",
        9_000_000,
        "\"Shah, Priya\" <priya@x.example>",
        "Grüße 日本",
        &["INBOX", "STARRED", "Label_1"],
        Some("<b>Grüße</b>"),
        "Grüße",
    ));
    let run = run(&fake, &database("sign-in"), None);
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    run.engine.sign_in();
    assert_eq!(run.settle(), Status::UpToDate);

    let inbox = run.store.inbox().unwrap();
    assert_eq!(inbox.len(), 200);
    assert_eq!(run.store.account().unwrap().unwrap(), "me@personal.example");
    assert_eq!(inbox[0].id, "rich");
    assert_eq!(inbox[0].sender, "Shah, Priya");
    assert_eq!(inbox[0].subject, "Grüße 日本");
    assert_eq!(inbox[0].labels, ["Receipts"]);
    let inbox = run.bodies();
    assert!(inbox[0].has_html && !inbox[1].has_html);
    assert_eq!(inbox[1].id, "m519");
    assert_eq!(inbox[1].snippet, "It's here & now");
    // The attached report.html is not part of the message.
    let body = run.store.body("rich").unwrap().unwrap();
    assert_eq!(body, (Some("<b>Grüße</b>".into()), Some("Grüße".into())));
    let (recipients, files) = run.store.details("rich").unwrap();
    let to: Vec<_> = recipients.to.iter().map(|to| to.name.as_str()).collect();
    assert_eq!(to, ["Me", "Shah, Bo"]);
    assert_eq!(
        (files[0].name.as_str(), files[0].bytes),
        ("report.html", 1_258_291)
    );
}

#[test]
fn follows_changes_without_downloading_everything_again() {
    let fake = mailbox(30);
    let run = run(&fake, &database("changes"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.bodies().len(), 30);
    {
        let mut state = fake.state();
        state.calls.clear();
        state.add(plain(100));
        state.add(plain(101));
        state.delete("m101");
        state.delete("m5");
        state.relabel("m6", &["INBOX"]);
        state.relabel("m7", &["STARRED"]);
        // Mail that was never in the inbox, such as something sent.
        let mut sent = plain(102);
        sent["labelIds"] = serde_json::json!(["SENT"]);
        state.add(sent);
    }
    assert_eq!(run.sync(), Status::UpToDate);
    let ids = run.ids();
    assert_eq!(ids.len(), 29);
    assert_eq!(ids[0], "m100");
    for gone in ["m5", "m7", "m101", "m102"] {
        assert!(!ids.iter().any(|id| id == gone), "{gone}");
    }
    let inbox = run.store.inbox().unwrap();
    let read = inbox.iter().find(|message| message.id == "m6").unwrap();
    assert_eq!(read.label_ids, ["INBOX"]);
    let state = fake.state();
    // Only to ask what is in the primary tab.
    assert_eq!(state.calls["/me/messages"], 1);
    // Known messages are changed in place.
    for known in ["m6", "m7", "m8"] {
        assert_eq!(state.calls.get(&format!("/me/messages/{known}")), None);
    }
}

#[test]
fn starts_over_when_gmail_forgot_the_history() {
    let fake = mailbox(30);
    let run = run(&fake, &database("expired"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    {
        let mut state = fake.state();
        state.add(plain(100));
        state.delete("m5");
        state.relabel("m6", &["INBOX"]);
        state.oldest_history = 2;
    }
    assert_eq!(run.sync(), Status::UpToDate);
    let inbox = run.store.inbox().unwrap();
    assert_eq!(inbox.len(), 30);
    assert_eq!(inbox[0].id, "m100");
    assert!(inbox.iter().all(|message| message.id != "m5"));
    let read = inbox.iter().find(|message| message.id == "m6").unwrap();
    assert_eq!(read.label_ids, ["INBOX"]);
}

#[test]
fn survives_rate_limits_and_expired_access() {
    let fake = mailbox(60);
    fake.state().rate_limited = 4;
    let run = run(&fake, &database("limits"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.ids().len(), 60);
    {
        let mut state = fake.state();
        state.access = "access-2".into();
        state.add(plain(100));
    }
    assert_eq!(run.sync(), Status::UpToDate);
    assert_eq!(run.ids()[0], "m100");
}

#[test]
fn keeps_mail_when_google_ends_the_login() {
    let fake = mailbox(10);
    let run = run(&fake, &database("ended"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    {
        let mut state = fake.state();
        state.login_valid = false;
        state.access = "access-2".into();
        state.add(plain(100));
    }
    assert!(matches!(run.sync(), Status::SignedOut { note: Some(_) }));
    assert_eq!(run.ids().len(), 10);
    fake.state().login_valid = true;
    run.engine.sign_in();
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.ids().len(), 11);
}

#[test]
fn signing_out_or_switching_accounts_removes_the_mail() {
    let fake = mailbox(10);
    let run = run(&fake, &database("accounts"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);

    {
        let mut state = fake.state();
        state.account = "other@personal.example".into();
        state.messages = vec![plain(50)];
    }
    run.engine.sign_in();
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.ids(), ["m50"]);

    run.engine.sign_out();
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    assert!(run.ids().is_empty());
    assert!(run.store.body("m50").unwrap().is_none());
    assert!(!fake.state().login_valid);
}

#[test]
fn refuses_a_login_without_permission_to_read() {
    let fake = mailbox(10);
    fake.state().scope = "openid".into();
    let run = run(&fake, &database("scope"), None);
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    run.engine.sign_in();
    assert!(matches!(run.settle(), Status::SignedOut { note: Some(_) }));
    assert!(run.ids().is_empty());
}

#[test]
fn ignores_other_programs_on_the_login_port() {
    let fake = mailbox(1);
    let run = run(&fake, &database("intruder"), None);
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    run.engine.sign_in();
    let login = loop {
        if let Event::OpenUrl(url) = run.events.recv().unwrap() {
            break url::Url::parse(&url).unwrap();
        }
    };
    let (_, back) = login
        .query_pairs()
        .find(|(key, _)| key == "redirect_uri")
        .unwrap();
    for query in [
        "?code=stolen",
        "?code=stolen&state=guess",
        "?error=access_denied",
    ] {
        assert!(ureq::get(format!("{back}/{query}")).call().is_err());
    }
    ureq::get(login.as_str()).call().unwrap();
    assert_eq!(run.settle(), Status::UpToDate);
}

#[test]
fn reports_being_offline() {
    let database = database("offline");
    let mut gone = Fake::start(0);
    gone.origin = "http://127.0.0.1:1".into();
    let run = run(&gone, &database, Some(REFRESH));
    assert_eq!(run.settle(), Status::Failed("Can't reach Gmail".into()));
}

#[test]
fn hears_about_new_mail_at_once() {
    let fake = mailbox(10);
    let run = run(&fake, &database("push"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    // The sync that follows the first contact with the push service.
    assert_eq!(run.settle(), Status::UpToDate);

    let sent = Instant::now();
    fake.deliver(plain(100));
    let mut read = plain(101);
    read["labelIds"] = serde_json::json!(["INBOX"]);
    fake.deliver(read);
    let new = run.wait_for(|event| match event {
        Event::NewMail(new) => Some(new),
        Event::Status(_)
        | Event::MailChanged
        | Event::BodiesArrived(_)
        | Event::Refused(_)
        | Event::Found { .. }
        | Event::Listed { .. }
        | Event::Indexed { .. } => None,
        Event::OpenUrl(_) => panic!("no login is needed"),
        Event::DraftsChanged
        | Event::OutboxChanged
        | Event::Sent { .. }
        | Event::NotSent { .. }
        | Event::Unclear { .. } => panic!("nothing was written"),
    });
    assert!(sent.elapsed() < Duration::from_secs(2));
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].id, "m100");
    assert_eq!(new[0].sender, "Priya Shah");
    assert_eq!(new[0].subject, "Subject 100");
}

#[test]
fn works_without_permission_for_pushes() {
    let fake = mailbox(10);
    fake.state().no_push = true;
    let run = run(&fake, &database("no-push"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    fake.deliver(plain(100));
    assert_eq!(run.sync(), Status::UpToDate);
    assert_eq!(run.ids()[0], "m100");
}

#[test]
fn an_opened_message_comes_before_the_others() {
    let fake = mailbox(300);
    fake.state().line = Some(Line {
        round_trip: Duration::from_millis(100),
        bytes_per_second: 20_000,
    });
    let run = run(&fake, &database("first"), Some(REFRESH));
    // The list is there, and the sync still going.
    run.wait_for(|event| matches!(event, Event::MailChanged).then_some(()));
    run.wait_for(|event| match event {
        Event::Status(Status::Syncing { done, .. }) if done > 0 => Some(()),
        _ => None,
    });
    let oldest = run.ids().pop().unwrap();
    run.engine.want_bodies(vec![oldest.clone()]);
    let first = run.wait_for(|event| match event {
        Event::BodiesArrived(bodies) => Some(bodies),
        _ => None,
    });
    assert_eq!(first, [(oldest, false)]);
}

#[test]
fn whoever_asks_for_a_text_hears_that_it_is_here_already() {
    let fake = mailbox(3);
    let run = run(&fake, &database("here"), Some(REFRESH));
    run.wait_until(|| run.ids().len() == 3);
    let newest = run.ids().remove(0);
    let has_body = |id: &String| run.store.body(id).unwrap().is_some();
    run.wait_until(|| run.ids().iter().all(has_body));
    // The download tells of the last one a moment after it is on the disk.
    std::thread::sleep(Duration::from_millis(200));
    while run.events.try_recv().is_ok() {}
    fake.state().calls.clear();
    run.engine.want_bodies(vec![newest.clone()]);
    let told = run.wait_for(|event| match event {
        Event::BodiesArrived(bodies) => Some(bodies),
        _ => None,
    });
    assert_eq!(told, [(newest, false)]);
    assert!(!fake.state().calls.contains_key("/batch"));
}

#[test]
fn picks_up_an_interrupted_first_sync() {
    let fake = mailbox(190);
    let path = database("resume");
    fake.state().line = Some(Line {
        round_trip: Duration::from_millis(50),
        bytes_per_second: 50_000,
    });
    let interrupted = run(&fake, &path, Some(REFRESH));
    interrupted.wait_for(|event| match event {
        Event::Status(Status::Syncing { done, .. }) if done > 0 => Some(()),
        _ => None,
    });
    fake.state().login_valid = false;
    fake.state().access = "access-2".into();
    interrupted.wait_for(|event| match event {
        Event::Status(Status::SignedOut { .. }) => Some(()),
        _ => None,
    });
    let had = interrupted.ids();
    assert!(!had.is_empty() && had.len() < 190, "{}", had.len());
    drop(interrupted);
    {
        let mut state = fake.state();
        state.login_valid = true;
        state.line = None;
        state.calls.clear();
        state.relabel("m189", &["INBOX"]);
    }
    let run = run(&fake, &path, Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    let inbox = run.bodies();
    assert_eq!(inbox.len(), 190);
    assert_eq!(inbox[0].label_ids, ["INBOX"]);
    // Once for its text; what the list shows was already here.
    assert_eq!(fake.state().calls["/me/messages/m189"], 1);
}

#[test]
fn asking_for_the_login_page_too_late_changes_nothing() {
    let fake = mailbox(5);
    let run = run(&fake, &database("twice"), None);
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    fake.state().line = Some(Line {
        round_trip: Duration::from_millis(200),
        bytes_per_second: 50_000,
    });
    run.engine.sign_in();
    run.wait_for(|event| match event {
        Event::OpenUrl(url) => Some(ureq::get(&url).call().unwrap()),
        _ => None,
    });
    run.wait_for(|event| matches!(event, Event::Status(Status::Starting)).then_some(()));
    run.engine.sign_in();
    run.wait_for(|event| match event {
        Event::Status(Status::UpToDate) => Some(()),
        Event::OpenUrl(_) => panic!("signed in again"),
        _ => None,
    });
    assert_eq!(run.ids().len(), 5);
}

fn is_unread(run: &Running, id: &str) -> bool {
    let inbox = run.store.inbox().unwrap();
    let message = inbox.iter().find(|message| message.id == id).unwrap();
    message.label_ids.iter().any(|label| label == "UNREAD")
}

#[test]
fn marks_opened_mail_read_in_gmail() {
    let fake = mailbox(10);
    let mut run = run(&fake, &database("read"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    run.store.mark_read("m3").unwrap();
    assert!(!is_unread(&run, "m3"));
    run.engine.send_changes();
    let start = Instant::now();
    while fake.state().messages[3]["labelIds"] != serde_json::json!(["INBOX"]) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }

    // Read while Gmail refuses calls, then downloaded again before it was told.
    fake.state().rate_limited = 1;
    run.store.mark_read("m4").unwrap();
    fake.state().oldest_history = 100;
    run.engine.sync();
    run.settle();
    assert!(!is_unread(&run, "m3") && !is_unread(&run, "m4"));
    assert!(is_unread(&run, "m5"));
}

/// Syncs, and tells whether the window had to read its lists again, and how often Gmail listed mail.
fn cost_of_a_sync(fake: &Fake, run: &Running) -> (bool, usize) {
    let lists = |fake: &Fake| fake.state().calls.get("/me/messages").copied();
    let before = lists(fake).unwrap_or_default();
    while run.events.try_recv().is_ok() {}
    run.engine.sync();
    let reads = std::cell::Cell::new(false);
    run.wait_for(|event| match event {
        Event::MailChanged => {
            reads.set(true);
            None
        }
        Event::Status(Status::UpToDate) => Some(()),
        _ => None,
    });
    (reads.get(), lists(fake).unwrap_or_default() - before)
}

#[test]
fn what_was_done_here_is_no_news_when_gmail_tells_it() {
    let fake = mailbox(10);
    let mut run = run(&fake, &database("echo"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.settle(), Status::UpToDate);
    run.bodies();
    // Until it has asked often enough about the primary tab.
    while cost_of_a_sync(&fake, &run) != (false, 0) {}

    run.store.mark_read("m3").unwrap();
    run.engine.send_changes();
    let start = Instant::now();
    while fake.state().messages[3]["labelIds"] != serde_json::json!(["INBOX"]) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(cost_of_a_sync(&fake, &run), (false, 0));

    // The same from a phone is news.
    fake.state().relabel("m4", &["INBOX"]);
    assert_eq!(cost_of_a_sync(&fake, &run), (true, 1));
    assert!(!is_unread(&run, "m4"));
}

#[test]
fn news_of_a_sync_that_failed_is_told_by_the_next() {
    let fake = mailbox(10);
    let run = run(&fake, &database("untold"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.settle(), Status::UpToDate);
    run.bodies();
    while cost_of_a_sync(&fake, &run) != (false, 0) {}

    // Read and labeled on a phone. That is saved here, and then Gmail does not say what the label is called.
    fake.state().labels_fail = true;
    fake.state().relabel("m4", &["INBOX", "Label_9"]);
    run.engine.sync();
    run.wait_for(|event| matches!(event, Event::Status(Status::Failed(_))).then_some(()));
    assert!(!is_unread(&run, "m4"));
    // Nothing is left to change here, and the window has not heard of it yet.
    fake.state().labels_fail = false;
    assert!(cost_of_a_sync(&fake, &run).0);
}

#[test]
fn asks_to_sign_in_again_for_permission_to_mark_read() {
    let fake = mailbox(10);
    fake.state().read_only = true;
    let mut run = run(&fake, &database("read-only"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    run.store.mark_read("m3").unwrap();
    run.engine.send_changes();
    loop {
        match run.settle() {
            Status::SignedOut { note } => break assert!(note.is_some()),
            status => assert_eq!(status, Status::UpToDate),
        }
    }
    assert!(!is_unread(&run, "m3"));
    fake.state().read_only = false;
    run.engine.sign_in();
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(
        fake.state().messages[3]["labelIds"],
        serde_json::json!(["INBOX"])
    );
}

#[test]
fn sorts_mail_into_the_same_tabs_as_gmail() {
    let labeled = |ix: usize, label: &str, primary: bool| {
        let mut message = plain(ix);
        message["labelIds"] = serde_json::json!(["INBOX", label]);
        message["primary"] = primary.into();
        message
    };
    let fake = Fake::start(0);
    // Old social and forum mail, under more updates than are downloaded.
    fake.state().messages = (0..30)
        .map(|ix| match ix {
            0..5 => labeled(ix, "CATEGORY_FORUMS", true),
            _ => labeled(ix, "CATEGORY_SOCIAL", false),
        })
        .chain((30..330).map(|ix| labeled(ix, "CATEGORY_UPDATES", ix % 2 == 0)))
        .collect();
    let run = run(&fake, &database("tabs"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    let count = |label: &str, primary: bool| {
        let inbox = run.store.inbox().unwrap().into_iter();
        inbox
            .filter(|row| row.primary == primary && row.label_ids.iter().any(|id| id == label))
            .count()
    };
    assert_eq!(count("CATEGORY_SOCIAL", false), 25);
    assert_eq!(count("CATEGORY_FORUMS", false), 0);
    assert_eq!(count("CATEGORY_UPDATES", true), 150);
    assert_eq!(count("CATEGORY_UPDATES", false), 150);

    fake.state().add(labeled(900, "CATEGORY_UPDATES", true));
    fake.state().add(labeled(901, "CATEGORY_UPDATES", false));
    assert_eq!(run.sync(), Status::UpToDate);
    assert_eq!(count("CATEGORY_UPDATES", true), 151);
    assert_eq!(count("CATEGORY_UPDATES", false), 151);
}

#[test]
fn asks_again_when_the_search_is_behind() {
    let fake = mailbox(3);
    let run = run(&fake, &database("behind"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    let mut late = plain(50);
    late["labelIds"] = serde_json::json!(["INBOX", "CATEGORY_UPDATES"]);
    fake.state().add(late);
    assert_eq!(run.sync(), Status::UpToDate);
    assert!(!run.store.inbox().unwrap()[0].primary);
    fake.state().messages.last_mut().unwrap()["primary"] = true.into();
    assert_eq!(run.sync(), Status::UpToDate);
    assert!(run.store.inbox().unwrap()[0].primary);
}

#[test]
fn reports_mail_again_that_turns_out_to_be_in_the_primary_tab() {
    let fake = mailbox(3);
    let run = run(&fake, &database("sorted-later"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.settle(), Status::UpToDate);
    let update = |ix: usize| {
        let mut message = plain(ix);
        message["labelIds"] = serde_json::json!(["INBOX", "UNREAD", "CATEGORY_UPDATES"]);
        message
    };
    let news = || {
        run.wait_for(|event| match event {
            Event::NewMail(new) => Some(new.into_iter().map(|new| new.id).collect::<Vec<_>>()),
            _ => None,
        })
    };
    fake.state().add(update(51));
    fake.deliver(update(50));
    let mut first = news();
    first.sort();
    assert_eq!(first, ["m50", "m51"]);
    assert!(
        run.store
            .inbox()
            .unwrap()
            .iter()
            .take(2)
            .all(|it| !it.primary)
    );
    fake.state().messages.last_mut().unwrap()["primary"] = true.into();
    // Nobody asks for this sync, and Gmail says nothing either.
    assert_eq!(news(), ["m50"]);
    // The other one stays where it is, and in the end Gmail is left alone.
    std::thread::sleep(Duration::from_secs(4));
    let asked = fake.state().calls["/me/messages"];
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(fake.state().calls["/me/messages"], asked);
    while let Ok(event) = run.events.try_recv() {
        assert!(!matches!(event, Event::NewMail(_)));
    }
}

#[test]
fn completes_conversations_after_a_rate_limit_without_a_sync() {
    let fake = mailbox(1);
    let mut answer = plain(2);
    answer["threadId"] = fake.state().messages[0]["threadId"].clone();
    answer["labelIds"] = serde_json::json!(["SENT"]);
    fake.state().messages.push(answer);
    // More than a few syncs at the start would get past.
    fake.state().threads_limited = 20;
    let run = run(&fake, &database("limited"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    for _ in 0..300 {
        if run.store.conversations().unwrap()[0].len() == 2 {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the conversation is still incomplete");
}

#[test]
fn conversations_have_what_was_sent_and_archived() {
    let part = |ix: usize, thread: &str, labels: &[&str]| {
        let mut message = plain(ix);
        message["threadId"] = thread.into();
        message["labelIds"] = serde_json::json!(labels);
        message
    };
    let fake = Fake::start(0);
    fake.state().messages = vec![
        part(1, "a", &["INBOX"]),
        part(2, "a", &["SENT"]),
        part(3, "gone", &[]),
        part(4, "b", &["INBOX"]),
        part(5, "a", &["INBOX", "UNREAD"]),
        part(6, "a", &["DRAFT"]),
    ];
    let run = run(&fake, &database("conversations"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    let found = || -> Vec<Vec<String>> {
        let found = run.store.conversations().unwrap().into_iter();
        found
            .map(|parts| parts.into_iter().map(|part| part.id).collect())
            .collect()
    };
    let wait = |wanted: &[&[&str]]| {
        for _ in 0..200 {
            if found() == wanted {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(found(), wanted);
    };
    wait(&[&["m1", "m2", "m5"], &["m4"]]);

    // An answer sent from elsewhere, and one that brings back an archived conversation.
    fake.state().add(part(7, "b", &["SENT"]));
    fake.state().add(part(8, "gone", &["INBOX", "UNREAD"]));
    fake.state().add(part(9, "other", &["SENT"]));
    assert_eq!(run.sync(), Status::UpToDate);
    wait(&[&["m3", "m8"], &["m4", "m7"], &["m1", "m2", "m5"]]);
    let ids = |parts: Vec<Summary>| parts.into_iter().map(|part| part.id).collect::<Vec<_>>();
    assert_eq!(ids(run.store.conversation("b").unwrap()), ["m4", "m7"]);
}

impl Running {
    fn ask(&self, turn: u64, query: &str) -> Result<Matches, String> {
        assert!(self.engine.search(turn, query));
        self.answer(turn)
    }

    fn answer(&self, wanted: u64) -> Result<Matches, String> {
        self.wait_for(|event| match event {
            Event::Found { turn, result } => {
                assert_eq!(turn, wanted, "an answer that nobody waits for");
                Some(result)
            }
            _ => None,
        })
    }

    fn find(&self, text: &str) -> Vec<String> {
        self.store.search(&Query::new(text), 50).unwrap().threads
    }

    fn wait_until(&self, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Mail that a first sync does not bring: in the archive, or too far down the inbox.
fn old(id: &str, date: i64, thread: &str, labels: &[&str], text: &str) -> serde_json::Value {
    let mut message = message(id, date, "Bo <bo@x.example>", "Zebra", labels, None, text);
    message["threadId"] = thread.into();
    message
}

#[test]
fn finds_mail_on_this_mac_and_the_rest_in_gmail() {
    let fake = mailbox(210);
    {
        let mut state = fake.state();
        state
            .messages
            .insert(0, old("a1", 1, "a", &[], "First letter"));
        state
            .messages
            .insert(1, old("a2", 2, "a", &["SENT"], "Second letter"));
        state
            .messages
            .insert(2, old("i1", 3, "i", &["INBOX", "UNREAD"], "Long ago"));
    }
    let run = run(&fake, &database("search"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    run.bodies();
    run.wait_until(|| run.store.to_index().unwrap() == 0);
    assert_eq!(run.find("subject:\"subject 209\""), ["m209"]);
    assert!(run.find("zebra").is_empty());
    let before = run.ids();

    let found = run.ask(1, "zebra").unwrap();
    assert_eq!(found.threads, ["i", "a"]);
    assert!(!found.more);
    // Both can be listed, and the inbox is what it was.
    assert_eq!(run.store.threads(&found.threads).unwrap().len(), 2);
    assert_eq!(run.ids(), before);
    assert_eq!(run.store.conversations().unwrap().len(), before.len());

    // Opening one brings the rest of the conversation and the text.
    assert!(!run.store.is_whole("a").unwrap());
    run.engine.complete_thread("a");
    run.wait_until(|| run.store.is_whole("a").unwrap());
    let parts = run.store.conversation("a").unwrap();
    let parts: Vec<_> = parts.into_iter().map(|part| part.id).collect();
    assert_eq!(parts, ["a1", "a2"]);
    run.engine.want_bodies(parts);
    run.wait_until(|| run.store.body("a1").unwrap().is_some());

    // The index follows by itself, and a second search downloads nothing.
    run.wait_until(|| run.find("zebra first").len() == 1);
    fake.state().calls.clear();
    assert_eq!(run.ask(2, "zebra").unwrap().threads.len(), 2);
    assert!(!fake.state().calls.contains_key("/batch"));

    // Neither is lost when it really arrives in the inbox, nor after starting over.
    fake.state().relabel("a1", &["INBOX"]);
    assert_eq!(run.sync(), Status::UpToDate);
    assert!(run.ids().contains(&"a1".into()) && !run.ids().contains(&"i1".into()));
    fake.state()
        .messages
        .retain(|message| message["id"] != "a1");
    fake.state().oldest_history = 1000;
    fake.state().history = vec![serde_json::json!({}); 1000];
    assert_eq!(run.sync(), Status::UpToDate);
    run.wait_until(|| run.find("zebra first").is_empty());

    run.engine.sign_out();
    run.wait_for(|event| match event {
        Event::Status(Status::SignedOut { .. }) => Some(()),
        _ => None,
    });
    assert!(run.find("subject").is_empty());
    assert!(!run.engine.search(3, "zebra"), "signed out");
}

#[test]
fn mail_that_a_search_found_first_still_arrives() {
    let fake = mailbox(5);
    fake.state().no_push = true;
    let run = run(&fake, &database("search-first"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    // Gmail's search knows it before the next sync does.
    fake.state()
        .add(old("new", 9_000_000, "new", &["INBOX", "UNREAD"], "Hi"));
    assert_eq!(run.ask(1, "zebra").unwrap().threads, ["new"]);
    assert_eq!(run.ids().len(), 5);
    run.engine.sync();
    let new = run.wait_for(|event| match event {
        Event::NewMail(new) => Some(new),
        _ => None,
    });
    assert_eq!(new[0].id, "new");
    assert_eq!(run.ids()[0], "new");
}

#[test]
fn downloads_only_so_much_for_one_search() {
    let fake = mailbox(1);
    for ix in 0..60 {
        let id = format!("z{ix}");
        fake.state().messages.push(old(&id, ix, &id, &[], "Letter"));
    }
    let run = run(&fake, &database("search-many"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    let found = run.ask(1, "zebra").unwrap();
    assert!(found.more);
    assert_eq!(found.threads.len(), 25);
    assert_eq!(found.threads[0], "z59");
}

#[test]
fn a_search_waits_out_a_rate_limit_and_gives_way_to_the_next() {
    let fake = mailbox(1);
    fake.state().messages.push(old("z", 5, "z", &[], "Letter"));
    let run = run(&fake, &database("search-limited"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    fake.state().searches_limited = 3;
    assert_eq!(run.ask(1, "zebra").unwrap().threads, ["z"]);

    // Someone who types on gets only the last answer. `answer` checks that.
    fake.state().searches_limited = 100;
    assert!(run.engine.search(2, "zeb"));
    run.wait_until(|| fake.state().searches.iter().any(|query| query == "zeb"));
    assert!(run.engine.search(3, "zebr"));
    assert_eq!(run.answer(3).unwrap_err(), "Gmail is busy");
}

#[test]
fn says_why_gmail_was_not_searched() {
    let mut gone = Fake::start(0);
    gone.origin = "http://127.0.0.1:1".into();
    let run = run(&gone, &database("search-offline"), Some(REFRESH));
    assert!(matches!(run.settle(), Status::Failed(_)));
    assert_eq!(run.ask(1, "zebra").unwrap_err(), "Can't reach Gmail");
}

#[test]
fn files_come_from_gmail_when_somebody_wants_them() {
    let png = b"\x89PNG not really";
    let fake = mailbox(1);
    let mut mail = message(
        "files",
        9_000_000,
        "Priya Shah <priya@x.example>",
        "Two files",
        &["INBOX"],
        Some("<img src='cid:logo'><img src='cid:photo'>"),
        "Two files",
    );
    fake::attach(&mut mail, "logo.png", "image/png", Some("logo"), png);
    fake::attach(&mut mail, "photo.png", "image/png", Some("photo"), png);
    fake::attach(
        &mut mail,
        "../../plan.pdf",
        "application/pdf",
        Some("x"),
        b"%PDF",
    );
    fake.state().add(mail);
    let database = database("files");
    let run = run(&fake, &database, Some(REFRESH));
    let images = Images::new(database.with_file_name("images"), true);
    let attachments = run.engine.attachments(&images);
    assert_eq!(run.settle(), Status::UpToDate);
    run.bodies();
    let (_, files) = run.store.details("files").unwrap();
    let described: Vec<_> = files
        .iter()
        .map(|file| (&*file.name, &*file.part, file.shown_as.as_deref()))
        .collect();
    assert_eq!(
        described,
        [
            ("report.html", "2", None),
            ("logo.png", "3", Some("logo")),
            ("photo.png", "4", Some("photo")),
            ("plan.pdf", "5", None),
        ]
    );
    let get = |part: &str| {
        let (send, answer) = channel();
        attachments.get("files".into(), part.into(), move |file| {
            send.send(file).unwrap();
        });
        answer.recv_timeout(Duration::from_secs(20)).unwrap()
    };
    let picture = |part: &str| {
        let (send, answer) = channel();
        let answered = move |image: Option<mail_core::Image>| send.send(image).unwrap();
        attachments.picture("files".into(), part.into(), "image/png".into(), answered);
        let image = answer.recv_timeout(Duration::from_secs(20)).unwrap();
        image.map(|image| (image.kind, image.bytes))
    };
    let whole = "/me/messages/files";
    // Nothing was downloaded ahead of time.
    let calls = std::mem::take(&mut fake.state().calls);
    assert!(!calls.keys().any(|path| path.contains("/attachments/")));

    let shown = Some(("image/png".to_owned(), png.to_vec()));
    assert_eq!(picture("3"), shown);
    assert_eq!(picture("4"), shown);
    assert_eq!(fake.state().calls[whole], 1);
    // The ids from that answer are worth nothing by now.
    {
        let mut state = fake.state();
        state.oldest_round = state.round + 1;
    }
    assert_eq!(*get("5").unwrap(), b"%PDF");
    assert_eq!(fake.state().calls[whole], 2);
    // Small files are in the message itself.
    assert_eq!(*get("2").unwrap(), b"ATTACHMENT");
    assert!(get("9").is_err());

    fake.state().calls.clear();
    // Again, also without a login: pictures stay with their message.
    run.engine.sign_out();
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    assert_eq!(picture("3"), shown);
    assert!(matches!(get("5"), Err(mail_core::Error::SignedOut)));
    images.clear();
    assert_eq!(picture("3"), None);
    assert!(!fake.state().calls.contains_key(whole));
}

#[test]
fn what_was_under_way_does_not_come_back_after_signing_out() {
    let fake = mailbox(10);
    fake.state().slow_threads = Some(Duration::from_millis(700));
    let run = run(&fake, &database("sign-out-race"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    run.wait_until(|| fake.state().calls.contains_key("slow"));
    run.engine.sign_out();
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    std::thread::sleep(Duration::from_millis(1200));
    assert!(run.ids().is_empty());
}

#[test]
fn a_rest_of_a_mailbox_does_not_mix_into_the_next_one() {
    let path = database("rest-of-another");
    let fake = mailbox(1);
    let run = run(&fake, &path, None);
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet)
         VALUES ('old', 'old', 1, '', '', '', '');
         INSERT INTO message_labels VALUES ('old', 'INBOX');",
    )
    .unwrap();
    assert_eq!(run.ids(), ["old"]);
    run.engine.sign_in();
    assert_eq!(run.settle(), Status::UpToDate);
    assert_eq!(run.ids(), ["m0"]);
}

#[test]
fn announces_all_new_mail_after_a_failure_halfway() {
    let fake = mailbox(1);
    let run = run(&fake, &database("news"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    {
        // The first batch arrives, and the second one fails for longer than one sync tries.
        let mut state = fake.state();
        state.broken = ("m55".into(), 6);
        for ix in 1..61 {
            state.add(plain(ix));
        }
    }
    run.engine.sync();
    let new = run.wait_for(|event| match event {
        Event::NewMail(new) => Some(new.len()),
        _ => None,
    });
    assert_eq!(new, 60);
}

#[test]
fn listens_for_new_mail_once_gmail_lets_it() {
    let fake = mailbox(1);
    fake.state().no_watch = 1;
    let run = run(&fake, &database("watch-later"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    assert!(!fake.state().watched);
    run.wait_until(|| {
        run.engine.sync();
        fake.state().watched
    });
    // Nobody asks for this one.
    while run.events.try_recv().is_ok() {}
    std::thread::sleep(Duration::from_millis(1200));
    fake.deliver(plain(7));
    run.wait_for(|event| matches!(event, Event::NewMail(_)).then_some(()));
}

#[test]
fn what_was_on_its_way_does_not_come_back_after_signing_out() {
    let fake = mailbox(1);
    fake.state().senders =
        vec![serde_json::json!({ "sendAsEmail": "me@personal.example", "isPrimary": true })];
    let run = run(&fake, &database("late-names"), Some(REFRESH));
    assert_eq!(run.settle(), Status::UpToDate);
    let eventually = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    eventually("the addresses are here", &|| {
        !run.store.senders().unwrap().is_empty()
    });
    let thread = run.store.conversations().unwrap()[0][0].thread_id.clone();

    // Lens hears of a label that it does not know, and asks for the names.
    {
        let mut state = fake.state();
        state.labels.push(("Label_9".into(), "Secret".into()));
        state.messages[0]["labelIds"] = serde_json::json!(["INBOX", "Label_9"]);
        state.slow_path = Some(("/labels", Duration::from_millis(1200)));
    }
    run.engine.complete_thread(&thread);
    eventually("the question is on its way", &|| {
        fake.state().calls.contains_key("slow")
    });
    run.engine.sign_out();
    assert_eq!(run.settle(), Status::SignedOut { note: None });
    std::thread::sleep(Duration::from_millis(1500));
    assert!(run.store.conversations().unwrap().is_empty());
    assert!(run.store.label_names().unwrap().is_empty());
    assert!(run.store.senders().unwrap().is_empty());
}
