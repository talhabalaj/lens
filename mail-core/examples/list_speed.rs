//! Measures how long the lists take in a made-up mailbox of 50,000 messages without their text, and
//! deletes it again:
//!
//!     cargo run -p mail-core --example list_speed
//!
//! `list_speed 50000 FOLDER` leaves it in FOLDER/mail.db instead, to open it with the app.

#![expect(
    clippy::cast_sign_loss,
    clippy::unwrap_used,
    reason = "failing loudly is right here"
)]

use std::time::Instant;

use mail_core::{Place, Store};
use rusqlite::{Connection, params};

fn main() {
    let count = std::env::args().nth(1).map_or(50_000, |count| {
        count.parse().expect("the argument is how many messages")
    });
    let keep = std::env::args().nth(2);
    let folder = match &keep {
        Some(folder) => folder.into(),
        None => std::env::temp_dir().join(format!("lens-lists-{}", std::process::id())),
    };
    let path = folder.join("mail.db");
    let store = Store::open(&path).unwrap();
    let mut db = Connection::open(&path).unwrap();
    let change = db.transaction().unwrap();
    for ix in 0..count {
        // Out of order, like the ids of a real mailbox.
        let id = format!("{:016x}", (ix as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        // A third are conversations of two.
        let thread = format!("{:016x}", ix - ix % 2 * i64::from(ix % 3 == 0));
        change
            .execute(
                "INSERT INTO messages (id, thread_id, date, sender, address, subject, snippet, recipients)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    thread,
                    1_600_000_000_000_i64 + ix * 3_600_000,
                    format!("Person {}", ix % 2000),
                    format!("person{}@x{}.example", ix % 2000, ix % 90),
                    format!("Subject {ix} with a few more words in it"),
                    "The first line of the message, about as long as Gmail makes it. ".repeat(3),
                    r#"{"to":[{"name":"Me","address":"me@x.example"}],"cc":[]}"#
                ],
            )
            .unwrap();
        for (label, has) in [
            ("INBOX", ix % 2 == 0),
            ("SENT", ix % 5 == 1),
            ("UNREAD", ix % 9 == 0),
            ("STARRED", ix % 100 == 0),
            ("Label_1", ix % 4 == 0),
        ] {
            if has {
                change
                    .execute("INSERT INTO message_labels VALUES (?1, ?2)", [&id, label])
                    .unwrap();
            }
        }
    }
    change
        .execute_batch(
            "INSERT INTO labels VALUES ('Label_1', 'Receipts');
             DELETE FROM search_queue;",
        )
        .unwrap();
    change.commit().unwrap();
    let pages: i64 = db
        .query_row(
            "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
            [],
            |row| row.get(0),
        )
        .unwrap();
    println!(
        "{count} messages take {:.0} MB, {:.1} kB each",
        pages as f64 / 1e6,
        pages as f64 / 1e3 / count as f64
    );

    let measure = |name: &str, run: &dyn Fn() -> usize| {
        let mut times = vec![];
        let mut rows = 0;
        for _ in 0..7 {
            let begin = Instant::now();
            rows = run();
            times.push(begin.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{name:12} {rows:6} rows {:7.1} ms median {:7.1} ms longest",
            times[3], times[6]
        );
    };
    for (name, place) in [
        ("All Mail", Place::All),
        ("Sent", Place::Sent),
        ("Label", Place::Label("Receipts".into())),
        ("Starred", Place::Starred),
        ("Trash", Place::Trash),
    ] {
        for most in [200, 2000] {
            measure(name, &|| {
                store.listing(&place, most, true).unwrap().rows.len()
            });
        }
    }
    measure("Whole inbox", &|| store.conversations().unwrap().len());
    drop((db, store));
    if keep.is_none() {
        std::fs::remove_dir_all(folder).unwrap();
    }
}
