//! Serves a made-up mailbox for trying the app without a Google account:
//!
//!     cargo run -p mail-core --example fake_gmail 8765
//!     MAIL_FAKE_GMAIL=http://127.0.0.1:8765 MAIL_FAKE_DATABASE=/tmp/fake/mail.db cargo run
//!
//! The app prints the login page's address instead of opening it. Enter adds a new message.
//! `offline` and `online` cut the connection and restore it, `changes` prints what the app changed,
//! and `forget NAME` deletes a label without telling anyone. `outgoing` prints the mail that was
//! sent, `drafts` how many there are, and `draft TEXT` begins one elsewhere. The next mail is
//! `refuse`d, `vanish`es, or gets `lost`; or it is sent without an answer: `unanswered`.

#[allow(dead_code)]
#[path = "../tests/fake/mod.rs"]
mod fake;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fake::{Fake, Line, Mishap, attach, message};

type Sample = (
    &'static str,
    &'static str,
    &'static [&'static str],
    Option<&'static str>,
    &'static str,
);

const SAMPLES: &[Sample] = &[
    (
        "Priya Shah <priya@northlight.example>",
        "Room booked for Thursday",
        &["INBOX", "UNREAD"],
        None,
        "Hi,\r\n\r\nThe room is booked for 10:30 & it's ours until noon.\r\n\r\nhttps://northlight.example/rooms/a-very-long-address-that-has-no-place-to-break-0123456789012345678901234567890123456789\r\n\r\nPriya",
    ),
    (
        "\"Rivera, Tomás\" <tomas@rivera.example>",
        "Dinner on the 27th?",
        &["INBOX", "STARRED", "Label_1"],
        Some(
            "<div dir=ltr>Eight of us so far.<div><br></div><div>Bring nothing except an opinion about <b>dessert</b>.</div></div>",
        ),
        "Eight of us so far. Bring nothing except an opinion about dessert.",
    ),
    (
        "Fieldnotes <letters@fieldnotes.example>",
        "Letters from the quiet season",
        &["INBOX", "UNREAD", "CATEGORY_PROMOTIONS"],
        Some(include_str!("../../app/fixtures/newsletter.html")),
        "Slow gardens, tide tables, and three night trains.",
    ),
    (
        "Eastside Power <billing@eastside.example>",
        "Your meter reading is in",
        &["INBOX", "CATEGORY_UPDATES", "Label_1"],
        Some(
            "<table width=600><tr><td><h2>Reading received</h2><p>We have recorded 41,207 kWh.</td></tr></table>",
        ),
        "We have recorded 41,207 kWh.",
    ),
    (
        "Harbour Climbing <club@harbour.example>",
        "Closed on the 25th and 26th",
        &["INBOX", "CATEGORY_SOCIAL"],
        None,
        "The wall is closed on both days.",
    ),
];

fn sample(ix: usize, date: i64) -> serde_json::Value {
    let (from, subject, labels, html, text) = SAMPLES[ix % SAMPLES.len()];
    message(&format!("f{ix}"), date, from, subject, labels, html, text)
}

/// Two conversations: one with an answer of the user's and an archived message, and one with
/// more messages than are shown at first.
fn conversations(now: i64) -> Vec<serde_json::Value> {
    let hour = 3_600_000;
    let part = |id: &str, thread: &str, hours: i64, from: &str, labels: &[&str], html| {
        let text = format!("Message {id} of this conversation.\n\nIt has two paragraphs.");
        let subject = format!("About the {thread}");
        let mut message = message(id, now - hours * hour, from, &subject, labels, html, &text);
        message["threadId"] = thread.into();
        let headers = message["payload"]["headers"].as_array_mut().unwrap();
        let own = format!("<{id}@x.example>");
        headers.push(serde_json::json!({ "name": "Message-ID", "value": own }));
        message
    };
    let (kofi, priya) = (
        "Kofi Mensah <kofi@x.example>",
        "Priya Raman <priya@x.example>",
    );
    let me = "Me <me@personal.example>";
    let html = Some("<div style='padding:20px'><h2>Agenda</h2><p>An HTML message.</div>");
    let mut found = vec![
        part("p1", "plan", 9, kofi, &[], None),
        part("p2", "plan", 8, me, &["SENT"], None),
        part("p3", "plan", 1, kofi, &["INBOX", "UNREAD"], html),
        part("p4", "plan", 0, priya, &["INBOX", "UNREAD"], None),
    ];
    for ix in 0..8 {
        let from = [kofi, priya, me][ix % 3];
        let labels: &[&str] = if from == me { &["SENT"] } else { &["INBOX"] };
        let html = html.filter(|_| ix % 2 == 1);
        found.push(part(
            &format!("q{ix}"),
            "offer",
            20 - ix as i64,
            from,
            labels,
            html,
        ));
    }
    // Not in the inbox, so only a search finds these.
    for ix in 0..40 {
        let years = 1 + ix as i64 / 10;
        let id = format!("a{ix}");
        let text = "Your tax letter. Keep it with the others.";
        let mut old = message(
            &id,
            now - (years * 365 * 24 + ix as i64) * hour,
            "Tax Office <post@tax.example>",
            &format!("Tax letter {ix}"),
            &[],
            None,
            text,
        );
        old["threadId"] = format!("tax{}", ix / 2).into();
        found.push(old);
    }
    let mut files = message(
        "files",
        now - hour / 2,
        "Anna Lind <anna@studio.example>",
        "Scope and a picture",
        &["INBOX", "UNREAD"],
        Some(
            "<div style='padding:20px'><h2>Scope</h2><p>The picture comes with the message.</p>\
             <img src='cid:icon@studio.example' width=96 alt='[missing]'>\
             <p>It is also <a href='https://studio.example/scope?from=mail'>on the web</a>, or \
             <a href='mailto:anna@studio.example?subject=Scope'>write to me</a>.</p></div>",
        ),
        "The scope is attached.",
    );
    let icon = include_bytes!("../../app/macos/icon.png");
    let pdf = include_bytes!("../../app/fixtures/sample.pdf");
    let script = b"#!/bin/sh\n";
    let id = Some("icon@studio.example");
    attach(&mut files, "icon.png", "image/png", id, icon);
    attach(&mut files, "Scope.pdf", "application/pdf", None, pdf);
    attach(&mut files, "../install.command", "text/plain", None, script);
    found.push(files);
    found
}

fn main() {
    let port = std::env::args().nth(1).map_or(0, |port| {
        port.parse().expect("the argument is a port number")
    });
    // `fake_gmail PORT 600 6` is a line with 600 ms round trips and 6 kB per second.
    let slow: Vec<u64> = std::env::args().skip(2).flat_map(|n| n.parse()).collect();
    let now = || {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        now.as_millis() as i64
    };
    let fake = Fake::start(port);
    let count = 300;
    fake.state().messages = (0..count)
        .rev()
        .map(|ix| sample(ix, now() - ix as i64 * 2 * 3_600_000))
        .chain(conversations(now()))
        .collect();
    for (ix, name) in ["Clients/Harbour", "Follow up", "Travel", "Waiting"]
        .into_iter()
        .enumerate()
    {
        let label = (format!("Label_{}", ix + 2), name.into());
        fake.state().labels.push(label);
    }
    fake.state().senders = vec![
        serde_json::json!({
            "sendAsEmail": "me@personal.example", "displayName": "Mia Berg", "isPrimary": true,
            "isDefault": true, "signature": "<div>Mia Berg<br>+47 555 0100</div>",
        }),
        serde_json::json!({
            "sendAsEmail": "mia@work.example", "displayName": "Mia at work",
            "signature": "<div>Harbour Works</div>", "verificationStatus": "accepted",
        }),
    ];
    if let [round_trip, kilobytes] = slow[..] {
        fake.state().line = Some(Line {
            round_trip: Duration::from_millis(round_trip),
            bytes_per_second: kilobytes as usize * 1000,
        });
    }
    println!("{}", fake.origin);
    let mut next = count;
    loop {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
            // Without a terminal, serve until stopped.
            std::thread::park();
        }
        match line.trim().split_once(' ').unwrap_or((line.trim(), "")) {
            ("", _) => {}
            ("changes", _) => {
                for change in &fake.state().changes {
                    println!("{}", change.split_whitespace().collect::<String>());
                }
                println!("end");
                continue;
            }
            ("outgoing", _) => {
                for mail in &fake.state().outgoing {
                    println!("{}", String::from_utf8_lossy(mail));
                }
                println!("end");
                continue;
            }
            ("drafts", _) => {
                println!("{}", fake.state().drafts.len());
                println!("end");
                continue;
            }
            ("draft", text) => {
                let raw = format!(
                    "From: me@personal.example\r\nTo: kofi@x.example\r\nSubject: Re: About the plan\r\n\
                     Message-ID: <elsewhere@x.example>\r\n\
                     Content-Type: text/plain; charset=utf-8\r\n\r\n{text}\r\n"
                );
                fake.state().put_draft(None, Some("plan"), &raw);
                continue;
            }
            ("refuse", _) => {
                let refused = Mishap::Refused(400, "invalidArgument");
                fake.state().mishaps.push_back(refused);
                continue;
            }
            (what @ ("vanish" | "lost" | "unanswered"), _) => {
                fake.state().mishaps.push_back(match what {
                    "vanish" => Mishap::Vanished,
                    "lost" => Mishap::Lost,
                    _ => Mishap::Unanswered,
                });
                continue;
            }
            ("forget", name) => {
                fake.state().labels.retain(|(_, label)| label != name);
                continue;
            }
            (line, _) => {
                fake.state().offline = line == "offline";
                continue;
            }
        }
        // Every other one is an answer in the first conversation.
        let mut new = sample(next, now());
        if next % 2 == 0 {
            new["threadId"] = "plan".into();
        }
        fake.deliver(new);
        next += 1;
    }
}
