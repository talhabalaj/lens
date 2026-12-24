//! Fake messages. Nothing here touches the network or a real mailbox.

use std::sync::Arc;

use mail_core::{Act, File, Image, Person, Place, Sample, Ways, files::safe_name};

use crate::{
    email_view::{self, Page, Shown},
    mailbox::{self, Kept, Message, Pages, Part, YOU},
};

const MESSAGE_COUNT: usize = 5_000;

/// The address of the user in the sample mail.
pub const ME: &str = "me@northlight.example";

pub const SPLITS: &[&str] = &["Important", "Team", "Newsletters", "Other"];
pub const LABELS: &[&str] = &["Follow up", "Receipts", "Reading", "Travel", "Waiting"];

enum Body {
    /// Our own plain text, styled to match the app.
    Text(&'static str),
    /// Sender-designed HTML, shown as it came.
    Html(&'static str),
}

struct Template {
    name: &'static str,
    split: usize,
    sender: &'static str,
    address: &'static str,
    subject: &'static str,
    snippet: &'static str,
    body: Body,
    /// What came before in the conversation: who, and what they wrote.
    earlier: &'static [(&'static str, &'static str)],
}

const TEMPLATES: &[Template] = &[
    Template {
        name: "plain",
        split: 0,
        sender: "Priya Shah",
        address: "priya@northlight.example",
        subject: "Room booked for Thursday",
        snippet: "The room is booked for 10:30. I moved the second item to the end so we can finish early.",
        body: Body::Text(
            "Hi,\n\nThe room is booked for Thursday at 10:30. I moved the second item to the end so we can finish early if it runs long.\n\nTwo things to settle before then: the pilot dates, and who writes the summary.\n\nThanks,\nPriya",
        ),
        earlier: &[],
    },
    Template {
        name: "newsletter",
        split: 2,
        sender: "Fieldnotes",
        address: "letters@fieldnotes.example",
        subject: "Letters from the quiet season",
        snippet: "Slow gardens, tide tables, and three night trains still worth missing a flight for.",
        body: Body::Html(include_str!("../../fixtures/newsletter.html")),
        earlier: &[],
    },
    Template {
        name: "thread",
        split: 1,
        sender: "Jonas Weber",
        address: "jonas@northlight.example",
        subject: "Re: the totals still do not match",
        snippet: "I went back to the source and recounted every line by hand. We are off by 41.",
        body: Body::Html(include_str!("../../fixtures/thread.html")),
        earlier: &[
            (
                "Mei Tanaka",
                "The totals in the sheet and in the report are not the same.\n\nCould someone check the totals again before we send it?",
            ),
            (
                YOU,
                "I get the number in the report. Which rows did you count?",
            ),
            ("Mei Tanaka", "All of them, with the two that came in late."),
            ("Jonas Weber", "Those two are in there twice, I think."),
            (YOU, "Then the report is wrong too. Can you recount?"),
            ("Jonas Weber", "On it."),
        ],
    },
    Template {
        name: "contract",
        split: 0,
        sender: "Amara Okafor",
        address: "amara@okaforlegal.example",
        subject: "Signed copy attached",
        snippet: "Both signatures are in place. The only change is the notice period, now 60 days.",
        body: Body::Text(
            "Hello,\n\nBoth signatures are in place. The only change from the draft you saw is the notice period in section 4, which is now 60 days instead of 30.\n\nPlease keep this copy for your records.\n\nAmara",
        ),
        earlier: &[],
    },
    Template {
        name: "hostile",
        split: 3,
        sender: "Parcel Desk",
        address: "win@parcel-desk.example",
        subject: "You have won a parcel",
        snippet: "Confirm your delivery address to release the parcel. (Script and tracker test.)",
        body: Body::Html(include_str!("../../fixtures/hostile.html")),
        earlier: &[("Parcel Desk", "Your parcel is waiting for you.")],
    },
    Template {
        name: "design",
        split: 1,
        sender: "Mei Tanaka",
        address: "mei@northlight.example",
        subject: "Second pass on the onboarding screens",
        snippet: "I cut the first step entirely. Nobody I watched read it, and nothing broke without it.",
        body: Body::Text(
            "Hey,\n\nI cut the first step entirely. Nobody I watched read it, and nothing broke without it.\n\nThe open question is the empty state. I have two versions and prefer the quieter one, but I would like to see you use both before we pick.\n\nMei",
        ),
        earlier: &[],
    },
    Template {
        name: "flight",
        split: 0,
        sender: "Harbour Rail",
        address: "bookings@harbourrail.example",
        subject: "Your seat for 14 January",
        snippet: "Coach C, seat 42, departing 07:48. Changes are free until the evening before.",
        body: Body::Text(
            "Your booking is confirmed.\n\nWednesday 14 January\nDeparts 07:48, arrives 11:20\nCoach C, seat 42\n\nChanges are free until 18:00 the evening before you travel.",
        ),
        earlier: &[],
    },
    Template {
        name: "international",
        split: 3,
        sender: "Language Lab",
        address: "hello@languagelab.example",
        subject: "Encoding check: عربي / 日本語 / 🎉",
        snippet: "Right-to-left text, wide characters and emoji in one message.",
        body: Body::Html(include_str!("../../fixtures/international.html")),
        earlier: &[],
    },
    Template {
        name: "dinner",
        split: 0,
        sender: "Tomás Rivera",
        address: "tomas@rivera.example",
        subject: "Dinner on the 27th?",
        snippet: "Eight of us so far. Bring nothing except an opinion about dessert.",
        body: Body::Text(
            "Are you around on the 27th? There are eight of us so far.\n\nBring nothing except an opinion about dessert.\n\nT",
        ),
        earlier: &[],
    },
    Template {
        name: "standup",
        split: 1,
        sender: "Lena Fischer",
        address: "lena@northlight.example",
        subject: "What I need from you this week",
        snippet: "One review, one decision. Neither should take more than ten minutes.",
        body: Body::Text(
            "Morning,\n\nOne review and one decision. Neither should take more than ten minutes.\n\nThe review is the import screen. The decision is whether we support shared inboxes at launch. My vote is no.\n\nLena",
        ),
        earlier: &[],
    },
    Template {
        name: "notes",
        split: 0,
        sender: "Priya Shah",
        address: "priya@northlight.example",
        subject: "Notes from the pilot call",
        snippet: "They want to start with one team of six, not the whole floor.",
        body: Body::Text(
            "Hi,\n\nThey want to start with one team of six, not the whole floor. That suits us: we learn more and break less.\n\nStart date is the 12th. I will write up the scope tonight.\n\nPriya",
        ),
        earlier: &[
            (
                "Priya Shah",
                "The pilot call is on Thursday. Is there anything you want me to ask?",
            ),
            (
                YOU,
                "Ask how many people start, and who decides at the end.",
            ),
        ],
    },
    Template {
        name: "invoice",
        split: 0,
        sender: "Amara Okafor",
        address: "amara@okaforlegal.example",
        subject: "Invoice for December",
        snippet: "Eleven hours, less than quoted. Payable by the end of January.",
        body: Body::Text(
            "Hello,\n\nDecember came to eleven hours, a little less than quoted. It is payable by the end of January.\n\nAmara",
        ),
        earlier: &[],
    },
    Template {
        name: "review",
        split: 1,
        sender: "Mei Tanaka",
        address: "mei@northlight.example",
        subject: "Icons are in the shared folder",
        snippet: "All of them are drawn on the same grid now, so they line up at small sizes.",
        body: Body::Text(
            "All the icons are in the shared folder.\n\nThey are drawn on the same grid now, so they line up at small sizes. Tell me if one looks heavy next to the text.\n\nMei",
        ),
        earlier: &[],
    },
    Template {
        name: "release",
        split: 1,
        sender: "Lena Fischer",
        address: "lena@northlight.example",
        subject: "Release moved to Monday",
        snippet: "Nothing is wrong. I would rather not ship into a weekend.",
        body: Body::Text(
            "Release moves to Monday.\n\nNothing is wrong with the build. I would rather not ship into a weekend with half of us travelling.\n\nLena",
        ),
        earlier: &[],
    },
    Template {
        name: "digest",
        split: 2,
        sender: "Small Systems",
        address: "digest@smallsystems.example",
        subject: "Why your cache is lying to you",
        snippet: "A short tour of staleness, and one trick that costs nothing.",
        body: Body::Text(
            "This week: a short tour of staleness.\n\nMost caches are wrong some of the time, and most of the time that is fine. The trick is to know which reads care.\n\nNext week: queues.",
        ),
        earlier: &[],
    },
    Template {
        name: "tables",
        split: 2,
        sender: "The Long Table",
        address: "post@longtable.example",
        subject: "Six soups for the week after",
        snippet: "Built from leftovers, ranked by how little washing up they leave.",
        body: Body::Text(
            "Six soups for the week after the holidays, built from leftovers and ranked by how little washing up they leave.\n\nThe winner uses one pot and no blender.",
        ),
        earlier: &[],
    },
    Template {
        name: "maps",
        split: 2,
        sender: "Paper Maps",
        address: "hello@papermaps.example",
        subject: "The valley that was drawn twice",
        snippet: "Two surveyors, one river, and a border that moved four kilometres.",
        body: Body::Text(
            "Two surveyors mapped the same river a year apart. They disagreed by four kilometres, and for sixty years so did the border.",
        ),
        earlier: &[],
    },
    Template {
        name: "library",
        split: 3,
        sender: "City Library",
        address: "notices@citylibrary.example",
        subject: "Two books are due on Friday",
        snippet: "You can renew both online. Nobody else is waiting for them.",
        body: Body::Text(
            "Two books are due on Friday.\n\nYou can renew both online. Nobody else is waiting for them.",
        ),
        earlier: &[],
    },
    Template {
        name: "gym",
        split: 3,
        sender: "Harbour Climbing",
        address: "desk@harbourclimbing.example",
        subject: "Closed on the 25th and 26th",
        snippet: "We open again on the 27th with new routes on the north wall.",
        body: Body::Text(
            "We are closed on the 25th and 26th.\n\nWe open again on the 27th with new routes on the north wall.",
        ),
        earlier: &[],
    },
    Template {
        name: "power",
        split: 3,
        sender: "Eastside Power",
        address: "service@eastsidepower.example",
        subject: "Your meter reading is in",
        snippet: "You used 12% less than last December.",
        body: Body::Text(
            "We received your meter reading.\n\nYou used 12% less than last December. Your next bill arrives in the first week of January.",
        ),
        earlier: &[],
    },
];

const PDF: &[u8] = include_bytes!("../../fixtures/sample.pdf");
const PNG: &[u8] = include_bytes!("../../macos/icon.png");
const CALENDAR: &[u8] =
    b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Lens//Sample//EN\r\nEND:VCALENDAR\r\n";

/// Attached to a fixture: the name, and what the HTML calls it if it shows it.
type Attachment = (&'static str, Option<&'static str>, &'static [u8]);

fn attached(name: &str) -> &'static [Attachment] {
    match name {
        "contract" => &[("Signed copy.pdf", None, PDF)],
        "notes" => &[
            ("Scope.pdf", None, PDF),
            ("Pilot start.ics", None, CALENDAR),
        ],
        "design" => &[("Empty state.png", None, PNG)],
        "hostile" => &[
            ("badge.png", Some("badge@parcel-desk.example"), PNG),
            (
                "../../Library/LaunchAgents/label\u{202e}fdp.command",
                None,
                b"#!/bin/sh\n",
            ),
            ("Invoice.html", None, b"<p>An invoice.</p>"),
            ("tracking.xyz", None, b"?"),
        ],
        _ => &[],
    }
}

/// The files of the message with this key. Only the newest of a conversation has any.
pub fn files(key: &str) -> Vec<File> {
    let samples = key.parse().map_or(&[][..], |ix: usize| attached(name(ix)));
    let samples = samples.iter().enumerate();
    let file = |(at, (name, shown_as, bytes)): (usize, &Attachment)| File {
        name: safe_name(name),
        bytes: bytes.len() as u64,
        part: at.to_string(),
        kind: "image/png".into(),
        shown_as: shown_as.map(Into::into),
    };
    samples.map(file).collect()
}

pub fn file(key: &str, part: &str) -> Vec<u8> {
    let sample = || attached(name(key.parse().ok()?)).get(part.parse::<usize>().ok()?);
    sample().map_or(vec![], |(_, _, bytes)| bytes.to_vec())
}

pub fn picture(key: &str, part: &str) -> Option<Image> {
    let files = files(key);
    let file = files
        .into_iter()
        .find(|file| file.part == part && file.shown_as.is_some())?;
    let bytes = self::file(key, part);
    Some(Image {
        kind: file.kind,
        bytes,
    })
}

/// Which fixture a message was made from.
pub fn name(ix: usize) -> &'static str {
    TEMPLATES[template_of(ix)].name
}

/// Offsets the order each pass so the list does not visibly repeat every ten rows.
fn template_of(ix: usize) -> usize {
    let count = TEMPLATES.len();
    (ix * 7 + ix / count * 3) % count
}

pub fn messages() -> Vec<Message> {
    (0..MESSAGE_COUNT)
        .map(|ix| {
            let source = &TEMPLATES[template_of(ix)];
            let time = match ix {
                0..24 => {
                    let minute = 17 * 60 + 42 - ix * 23;
                    format!("{:02}:{:02}", minute / 60, minute % 60)
                }
                24..60 => "Mon 21".into(),
                _ => {
                    let day = 20usize.saturating_sub((ix - 60) / 60);
                    if day > 0 {
                        format!("{day} Dec")
                    } else {
                        format!("{} Nov", 30 - (ix - 1260) / 140)
                    }
                }
            };
            let unread = ix < 40 && ix % 3 != 1;
            let part = |key: String, sender: &'static str, unread, is_text| Part {
                key: key.into(),
                sender: sender.into(),
                address: match sender {
                    _ if sender == source.sender => source.address.into(),
                    sender => sender.to_lowercase().into(),
                },
                unread,
                has_body: true,
                is_text,
            };
            let earlier = source.earlier.iter().enumerate();
            let mut parts: Vec<_> = earlier
                .map(|(at, (sender, _))| part(format!("{ix}-{at}"), sender, false, true))
                .collect();
            let is_text = matches!(source.body, Body::Text(_));
            parts.push(part(ix.to_string(), source.sender, unread, is_text));
            Message {
                key: ix.to_string().into(),
                subject: source.subject.into(),
                snippet: source.snippet.into(),
                split: source.split,
                full_time: if ix < 24 {
                    format!("Today {time}").into()
                } else {
                    time.clone().into()
                },
                time: time.into(),
                starred: ix % 17 == 5,
                done: false,
                labels: match ix % 11 {
                    2 => vec!["Follow up".into()],
                    7 => vec!["Waiting".into()],
                    _ => vec![],
                },
                ..Message::default()
            }
            .with_parts(parts)
        })
        .collect()
}

/// Gmail's part, for mail that is not there.
pub fn change(message: &mut Message, act: &Act) {
    match act {
        Act::Archive | Act::Trash | Act::Spam => {
            message.done = true;
            message.kept = match act {
                Act::Trash => Kept::Trash,
                Act::Spam => Kept::Spam,
                _ => Kept::Archive,
            }
        }
        Act::PutBack => {
            message.done = false;
            message.kept = Kept::Inbox;
        }
        Act::Mute(on) => {
            message.muted = *on;
            if *on {
                message.done = true;
                message.kept = Kept::Archive;
            }
        }
        Act::Star(on) => message.starred = *on,
        Act::Unread(on) => message.unread = *on,
        Act::Label { name, on } => {
            message.labels.retain(|label| **label != **name);
            if *on {
                message.labels.push(name.clone().into());
            }
        }
    }
}

/// As the senders of made-up mail might have it: some take one click, and some want more.
pub fn ways(key: &str) -> Ways {
    let Some(source) = key.parse().ok().map(|ix| &TEMPLATES[template_of(ix)]) else {
        return Ways::default();
    };
    let host = source.address.split('@').next_back().unwrap_or_default();
    let page = Some(format!("https://{host}/unsubscribe"));
    match (source.split, source.sender) {
        (2, _) => Ways {
            one_click: page.clone(),
            page,
            mail: None,
        },
        (3, "Harbour Climbing") => Ways {
            mail: Some(format!("mailto:unsubscribe@{host}?subject=unsubscribe")),
            ..Ways::default()
        },
        (3, _) => Ways {
            page,
            ..Ways::default()
        },
        _ => Ways::default(),
    }
}

/// Whether a sample message belongs in a place.
pub fn is_in(message: &Message, place: &Place) -> bool {
    let out = matches!(message.kept, Kept::Spam | Kept::Trash);
    match place {
        Place::Tab(_) => message.kept == Kept::Inbox,
        Place::Spam => message.kept == Kept::Spam,
        Place::Trash => message.kept == Kept::Trash,
        // There are none.
        Place::Drafts => false,
        Place::All => !out,
        Place::Starred => message.starred && !out,
        Place::Sent => message.parts.iter().any(|part| part.sender == YOU) && !out,
        Place::Label(name) => message.labels.iter().any(|label| **label == **name) && !out,
    }
}

/// The sample mail in a place.
pub fn place(messages: &[Message], place: &Place) -> Vec<Message> {
    let there = messages.iter().filter(|message| is_in(message, place));
    let shown = there.map(|message| {
        let mut message = message.clone();
        message.place = place.clone();
        message.done = false;
        if *place == Place::Sent {
            message.people = format!("To {}", message.sender).into();
        }
        message
    });
    shown.collect()
}

/// The same messages for a search, with their stars, labels and what is unread as they are now.
pub fn samples(messages: &[Message]) -> Vec<Sample> {
    // The list says that today is 22 December 2026.
    const TODAY: i64 = 1_797_897_600_000;
    const MINUTE: i64 = 60_000;
    let mut samples = vec![];
    for (ix, message) in messages.iter().enumerate() {
        let source = &TEMPLATES[template_of(ix)];
        let date = match ix as i64 {
            ix @ 0..24 => TODAY + (17 * 60 + 42 - ix * 23) * MINUTE,
            ix @ 24..60 => TODAY - (ix + 1) * 20 * MINUTE,
            ix @ 60..1260 => {
                TODAY - ((ix - 60) / 60 + 2) * 24 * 60 * MINUTE + (60 - ix % 60) * MINUTE
            }
            ix => TODAY - ((ix - 1260) / 140 + 22) * 24 * 60 * MINUTE + (140 - ix % 140) * MINUTE,
        };
        for (at, part) in message.parts.iter().enumerate() {
            let earlier = source.earlier.get(at).map(|(_, text)| *text);
            let html = match source.body {
                Body::Html(html) if earlier.is_none() => Some(html.into()),
                _ => None,
            };
            let text = match (earlier, &source.body) {
                (Some(text), _) => Some(text.into()),
                (None, Body::Text(text)) => Some((*text).into()),
                (None, Body::Html(_)) => None,
            };
            let mine = part.sender == YOU;
            let marks = [
                ("INBOX", !message.done && !mine),
                ("SENT", mine),
                (
                    "UNREAD",
                    part.unread || (message.unread && earlier.is_none()),
                ),
                ("STARRED", message.starred),
            ];
            let marks = marks.iter().filter(|(_, is)| *is);
            let labels = marks.map(|(name, _)| name.to_string());
            let (name, address) = match mine {
                true => (source.sender, source.address),
                false => (YOU, ME),
            };
            samples.push(Sample {
                muted: message.muted,
                id: part.key.to_string(),
                thread_id: message.key.to_string(),
                date: date - (message.parts.len() - 1 - at) as i64 * MINUTE,
                sender: part.sender.to_string(),
                address: part.address.to_string(),
                to: vec![Person {
                    name: name.into(),
                    address: address.into(),
                }],
                subject: message.subject.to_string(),
                html,
                text,
                labels: labels
                    .chain(message.labels.iter().map(ToString::to_string))
                    .collect(),
            });
        }
    }
    samples
}

pub fn pages() -> Pages {
    // The server the hostile fixture tries to contact.
    let origin =
        std::env::var("MAIL_PROBE_ORIGIN").unwrap_or_else(|_| "https://tracker.invalid".into());
    let template = |key: &str| {
        let ix = key.parse().ok().filter(|&ix: &usize| ix < MESSAGE_COUNT)?;
        Some(&TEMPLATES[template_of(ix)])
    };
    let message = move |key: &str| {
        Some(match template(key)?.body {
            Body::Html(html) => {
                let coded = email_view::web_image_url(&format!("{origin}/laundered.png"));
                let host = origin.split_once("//").map_or(&*origin, |(_, host)| host);
                let html = html
                    .replace("{{ORIGIN}}", &origin)
                    .replace("{{ORIGIN_HOST}}", host)
                    .replace("{{LAUNDERED}}", &coded);
                email_view::with_pictures(&html, key, &files(key))
            }
            Body::Text(text) => email_view::text_page(text),
        })
    };
    Arc::new(move |page| {
        let (key, unfold_from, images) = match page {
            Page::Message { key, .. } => return message(key),
            Page::Conversation {
                key,
                unfold_from,
                images,
            } => (mailbox::shelf_of(key).0, *unfold_from, *images),
        };
        let source = template(key)?;
        let shown = |key: String, sender: &str, body, snippet: &str, time: &str| Shown {
            sender: sender.into(),
            subject: source.subject.into(),
            about: match sender {
                YOU => format!("{ME}, to {}", source.sender),
                _ if sender == source.sender => format!("{}, to you", source.address),
                _ => {
                    let name = sender.split(' ').next().unwrap_or_default().to_lowercase();
                    format!("{name}@northlight.example, to you")
                }
            },
            files: mailbox::describe_files(&files(&key)),
            snippet: snippet.replace('\n', " "),
            time: time.into(),
            full_time: time.into(),
            body,
            key,
        };
        let earlier = source.earlier.iter().enumerate();
        let mut parts: Vec<_> = earlier
            .map(|(at, (sender, text))| {
                let body = email_view::Body::Text(text.to_string());
                shown(format!("{key}-{at}"), sender, body, text, "18 Dec")
            })
            .collect();
        let body = match source.body {
            Body::Html(_) => email_view::Body::Html,
            Body::Text(text) => email_view::Body::Text(text.into()),
        };
        parts.push(shown(
            key.to_owned(),
            source.sender,
            body,
            source.snippet,
            "20 Dec",
        ));
        Some(email_view::conversation_page(&parts, unfold_from, images))
    })
}
