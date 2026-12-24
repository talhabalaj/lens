//! Measures search in a made-up mailbox of 50,000 messages, and deletes it again:
//!
//!     cargo run --release -p mail-core --example search_speed
//!
//! `search_speed 20000 FOLDER` only makes FOLDER/mail.db, to open it with the app.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::unwrap_used,
    reason = "failing loudly is right here"
)]

use std::{
    path::Path,
    sync::mpsc::channel,
    time::{Duration, Instant},
};

use mail_core::{Config, Engine, Event, Query, Store};
use rusqlite::{Connection, params};

const WORDS: u64 = 40_000;

struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }

    /// As in real text, a few words are everywhere and most are rare.
    fn word(&mut self) -> String {
        let part = self.below(1 << 30) as f64 / f64::from(1 << 30);
        word(((WORDS as f64).powf(part) - 1.) as u64)
    }

    fn words(&mut self, count: u64) -> String {
        let words: Vec<_> = (0..count).map(|_| self.word()).collect();
        words.join(" ")
    }
}

fn word(mut number: u64) -> String {
    let mut word = String::new();
    number += 7;
    while number > 0 {
        word.push(b"bdfgklmnprstvz"[(number % 14) as usize] as char);
        number /= 14;
        word.push(b"aeiou"[(number % 5) as usize] as char);
        number /= 5;
    }
    word
}

fn fill(path: &Path, count: u64) {
    let mut db = Connection::open(path).unwrap();
    let mut dice = Dice(42);
    let change = db.transaction().unwrap();
    for ix in 0..count {
        let sender = dice.below(2000);
        let name = format!("{} {}", word(sender), word(sender * 7));
        let html = format!(
            "<html><head><style>{}</style></head><body>",
            "td{margin:0;padding:0}".repeat(60)
        );
        let mut html = html;
        for _ in 0..3 + dice.below(12) {
            let words = 10 + dice.below(40);
            html += "<table width=\"600\" style=\"margin:0;padding:12px\"><tr><td align=\"left\">";
            html += &dice.words(words);
            html += "</td></tr></table>";
        }
        let id = format!("{ix:016x}");
        let subject = dice.words(5);
        change
            .execute(
                "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet, recipients)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    format!("{:016x}", ix - ix % 2 * u64::from(ix % 3 == 0)),
                    1_600_000_000_000_i64 + ix as i64 * 3_600_000,
                    name,
                    format!("{}@{}.example", word(sender), word(sender % 90)),
                    subject,
                    "",
                    r#"{"to":[{"name":"Me","address":"me@x.example"}],"cc":[]}"#
                ],
            )
            .unwrap();
        for label in ["INBOX", "UNREAD", "Label_1"]
            .into_iter()
            .take(1 + dice.below(3) as usize)
        {
            change
                .execute(
                    "INSERT INTO message_labels VALUES (?1, ?2)",
                    params![id, label],
                )
                .unwrap();
        }
        let files = match ix % 12 {
            0 => r#"[{"name":"plan.pdf","bytes":1}]"#,
            _ => "[]",
        };
        change
            .execute(
                "INSERT INTO bodies (message_id, html, files) VALUES (?1, ?2, ?3)",
                params![id, html, files],
            )
            .unwrap();
    }
    change
        .execute_batch(
            "INSERT INTO labels VALUES ('Label_1', 'Receipts');
             INSERT INTO meta VALUES ('account', 'me@x.example');",
        )
        .unwrap();
    change.commit().unwrap();
}

fn main() {
    let count = std::env::args().nth(1).map_or(50_000, |count| {
        count.parse().expect("the argument is how many messages")
    });
    let keep = std::env::args().nth(2);
    let folder = match &keep {
        Some(folder) => folder.into(),
        None => std::env::temp_dir().join(format!("lens-search-{}", std::process::id())),
    };
    let path = folder.join("mail.db");
    let mut store = Store::open(&path).unwrap();
    fill(&path, count);
    let (send, events) = channel();
    let start = Instant::now();
    let engine = Engine::start(
        Config::fake("http://127.0.0.1:1", path.clone(), None),
        move |event| {
            let _ = send.send(event);
        },
    );
    // Meanwhile someone opens messages, as fast as they can.
    let mut waits = vec![];
    loop {
        if let Ok(Event::Indexed { left: 0 }) = events.recv_timeout(Duration::from_millis(50)) {
            break;
        }
        let begin = Instant::now();
        store
            .mark_read(&format!("{:016x}", waits.len() * 3))
            .unwrap();
        waits.push(begin.elapsed());
    }
    let took = start.elapsed();
    waits.sort();
    println!(
        "{count} messages indexed in {:.1} s; marking one read took {:.1} ms (median), {:.1} ms (longest) meanwhile",
        took.as_secs_f64(),
        waits[waits.len() / 2].as_secs_f64() * 1e3,
        waits.last().unwrap().as_secs_f64() * 1e3,
    );
    drop(engine);
    if keep.is_some() {
        return;
    }

    let db = Connection::open(&path).unwrap();
    let size = |what: &str| -> f64 {
        let sql = format!("SELECT sum(length(block)) FROM {what}_data UNION ALL SELECT 0 LIMIT 1");
        db.query_row(&sql, [], |row| row.get::<_, i64>(0)).unwrap() as f64 / 1e6
    };
    let pages: i64 = db
        .query_row(
            "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
            [],
            |row| row.get(0),
        )
        .unwrap();
    println!(
        "index {:.0} MB in a database of {:.0} MB",
        size("search_index"),
        pages as f64 / 1e6
    );

    let (common, rare) = (word(0), word(30_000));
    let queries = [
        common.chars().take(1).collect(),
        common.chars().take(2).collect(),
        common.clone(),
        rare,
        format!("{} {}", word(300), word(900)),
        format!("\"{} {}\"", word(1), word(2)),
        format!("from:{}", word(5)),
        format!("{} -{}", word(40), word(3)),
        format!("{} OR {}", word(3000), word(9000)),
        "is:unread".into(),
        "has:attachment newer_than:1y".into(),
        format!("label:receipts before:2023/01/01 {}", word(20)),
    ];
    for text in queries {
        let query = Query::new(&text);
        let mut times = vec![];
        let mut found = 0;
        for _ in 0..15 {
            let begin = Instant::now();
            let matches = store.search(&query, 200).unwrap();
            let listed = store.threads(&matches.threads).unwrap();
            found = listed.len();
            times.push(begin.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{text:45} {found:4} shown  {:6.1} ms median {:6.1} ms longest",
            times[7], times[14]
        );
    }
    drop((db, store));
    std::fs::remove_dir_all(folder).unwrap();
}
