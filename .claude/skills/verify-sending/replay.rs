//! Copied to mail-core/tests by replay.sh. Each test takes one path that the model found and walks
//! it with the real engine and the fake Gmail. A test passes if the path happens in the real code.

#![expect(clippy::unwrap_used, reason = "failing loudly is right here")]

#[expect(dead_code, reason = "shared, and none needs all of it")]
mod fake;

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use fake::{Fake, Line, Mishap, REFRESH, message};
use mail_core::{Config, Draft, Engine, Leaving, Store, new_mail};

struct Running {
    engine: Engine,
    store: Store,
}

/// As the app starts, but with no time to undo.
fn start(fake: &Fake, database: &Path) -> Running {
    let store = Store::open(database).unwrap();
    store.wait_again(Duration::ZERO).unwrap();
    let config = Config::fake(&fake.origin, database.to_owned(), Some(REFRESH));
    Running {
        engine: Engine::start(config, |_| {}),
        store,
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(15), "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn mailbox(name: &str) -> (Fake, PathBuf) {
    let fake = Fake::start(0);
    let first = message(
        "m1",
        1_700_000_000_000,
        "Bo <bo@x.example>",
        "Plan",
        &["INBOX"],
        None,
        "Hi",
    );
    fake.state().messages = vec![first];
    let folder = std::env::temp_dir().join(format!("mail-replay-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    (fake, folder.join("mail.db"))
}

fn letter(text: &str) -> Draft {
    let mut draft = new_mail(&[]);
    draft.to = "Cy <cy@x.example>".into();
    draft.subject = "Hello".into();
    draft.body = text.into();
    draft
}

impl Running {
    fn send(&mut self, draft: &mut Draft, wait: Duration) -> i64 {
        self.store.save_draft(draft).unwrap();
        let id = draft.id.unwrap();
        self.store.send_draft(id, wait).unwrap();
        self.engine.send_mail();
        id
    }
}

/// How many mails with this text went out, from Lens or from a phone.
fn copies(fake: &Fake, text: &str) -> usize {
    let state = fake.state();
    let mails = state.outgoing.iter();
    mails
        .filter(|raw| String::from_utf8_lossy(raw).contains(text))
        .count()
}

/// Not a bug while the assumption holds: here Gmail acts long after the “two minutes”, which
/// are 0.6 seconds for the fake.
#[test]
fn assumption_late() {
    let (fake, database) = mailbox("late");
    let mut run = start(&fake, &database);
    until("the first sync", || run.store.account().unwrap().is_some());
    fake.state().line = Some(Line {
        round_trip: Duration::from_millis(100),
        bytes_per_second: 10_000_000,
    });
    fake.state()
        .mishaps
        .push_back(Mishap::Late(Duration::from_secs(6)));
    let id = run.send(&mut letter("Taken back"), Duration::ZERO);
    until("it is on its way", || {
        let out = run.store.outbox().unwrap();
        out.first().is_some_and(|it| it.state == Leaving::Sending)
    });
    until("it can be taken back", || run.store.take_back(id).unwrap());
    assert_eq!(copies(&fake, "Taken back"), 0);
    until("it goes out all the same", || {
        copies(&fake, "Taken back") == 1
    });
}
