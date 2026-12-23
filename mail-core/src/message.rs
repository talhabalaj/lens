//! Turns Gmail's message format into what the app stores.

#![expect(
    clippy::string_slice,
    reason = "the places come from the same text, and a test tries hostile ones"
)]

use std::{collections::HashMap, ops::Range};

use base64::{
    Engine as _,
    alphabet::URL_SAFE,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use serde::{Deserialize, Serialize};

use crate::{compose::Headers, files::safe_name};

/// Gmail pads its base64url, but that is not documented, so accept both.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    pub id: String,
    #[serde(default)]
    pub thread_id: String,
    #[serde(default)]
    pub label_ids: Vec<String>,
    #[serde(default)]
    pub snippet: String,
    /// Milliseconds since 1970, as a string.
    #[serde(default)]
    pub internal_date: String,
    #[serde(default)]
    pub payload: Part,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Part {
    part_id: String,
    mime_type: String,
    filename: String,
    headers: Vec<Header>,
    body: Body,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
pub(crate) struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
#[serde(rename_all = "camelCase")]
struct Body {
    data: Option<String>,
    attachment_id: Option<String>,
    size: u64,
}

impl Resource {
    /// In the order of the message, the last one added first.
    pub(crate) fn headers(&self) -> &[Header] {
        &self.payload.headers
    }
}

/// What the inbox shows of a message.
#[derive(Default)]
pub struct Message {
    pub id: String,
    pub thread_id: String,
    pub date: i64,
    pub sender: String,
    pub address: String,
    pub subject: String,
    pub snippet: String,
    pub labels: Vec<String>,
    pub recipients: Recipients,
    /// For answering it.
    pub headers: Headers,
    /// Its `Message-ID` before Gmail replaced it, if it did.
    pub original_id: String,
}

impl Resource {
    pub(crate) fn internal_date(&self) -> i64 {
        self.internal_date.parse().unwrap_or_default()
    }

    /// Empty if the message has no such header.
    pub(crate) fn header(&self, name: &str) -> &str {
        let mut headers = self.payload.headers.iter();
        let found = headers.find(|header| header.name.eq_ignore_ascii_case(name));
        found.map_or_default(|header| header.value.trim())
    }
}

impl From<Resource> for Message {
    fn from(resource: Resource) -> Self {
        let header = |name: &str| resource.header(name);
        let headers = Headers {
            id: header("Message-ID").into(),
            references: match header("References") {
                // Some programs only name the last one.
                "" => header("In-Reply-To").into(),
                references => references.into(),
            },
            reply_to: header("Reply-To").into(),
        };
        let original_id = header("X-Google-Original-Message-ID").to_owned();
        let (sender, address) = parse_sender(header("From"));
        let recipients = Recipients {
            to: parse_people(header("To")),
            cc: parse_people(header("Cc")),
        };
        let subject = match header("Subject") {
            "" => "(no subject)",
            subject => subject,
        }
        .to_owned();
        Self {
            date: resource.internal_date(),
            sender,
            address,
            subject,
            snippet: unescape(&resource.snippet),
            id: resource.id,
            thread_id: resource.thread_id,
            labels: resource.label_ids,
            recipients,
            headers,
            original_id,
        }
    }
}

/// The readable parts of a message.
#[derive(Default)]
pub struct Content {
    pub id: String,
    pub html: Option<String>,
    pub text: Option<String>,
    pub files: Vec<File>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recipients {
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    /// The address when the sender gave no name.
    pub name: String,
    pub address: String,
}

/// Something attached to a message. Only described here: downloading it takes another question.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct File {
    /// Made safe, so not always what the sender called it.
    pub name: String,
    pub bytes: u64,
    /// Which part of the message it is. Gmail's own id for the file is a new one every time.
    #[serde(default)]
    pub part: String,
    /// Such as `image/png`, as the sender says.
    #[serde(default)]
    pub kind: String,
    /// What the HTML calls this picture, if it shows it itself.
    #[serde(default)]
    pub shown_as: Option<String>,
}

impl From<Resource> for Content {
    fn from(resource: Resource) -> Self {
        let (mut html, mut text, mut files) = (vec![], vec![], vec![]);
        collect(&resource.payload, &mut html, &mut text, &mut files);
        let join = |parts: Vec<String>| (!parts.is_empty()).then(|| parts.join("\n"));
        let html = join(html);
        // Many mail apps give every file an id. Only what the text really shows is no attachment.
        let shown = places_of_pictures(html.as_deref().unwrap_or_default());
        for file in &mut files {
            let is_shown = |id: &mut String| shown.iter().any(|(_, name)| name == id);
            file.shown_as = file.shown_as.take_if(is_shown);
        }
        Self {
            id: resource.id,
            html,
            text: join(text),
            files,
        }
    }
}

fn collect(part: &Part, html: &mut Vec<String>, text: &mut Vec<String>, files: &mut Vec<File>) {
    // A named part is an attachment, even when it is text. A picture that the HTML places itself
    // often has no name.
    let header = |name: &str| {
        let mut headers = part.headers.iter();
        let found = headers.find(|header| header.name.eq_ignore_ascii_case(name));
        found.map(|header| header.value.trim())
    };
    let kind = picture_kind(&part.mime_type, &part.filename);
    let id = header("Content-ID").filter(|_| kind.is_some());
    if !part.filename.is_empty() || part.body.attachment_id.is_some() {
        files.push(File {
            name: safe_name(&part.filename),
            bytes: part.body.size,
            part: part.part_id.clone(),
            kind: kind.unwrap_or_else(|| part.mime_type.clone()),
            shown_as: id.map(|id| id.trim_matches(['<', '>']).to_owned()),
        });
    } else if let Some(data) = part.body.data.as_deref().filter(|data| !data.is_empty())
        && let Ok(bytes) = BASE64.decode(data)
    {
        let content = String::from_utf8_lossy(&bytes).into_owned();
        match part.mime_type.as_str() {
            "text/html" => html.push(content),
            "text/plain" => text.push(content),
            _ => {}
        }
    }
    for part in &part.parts {
        collect(part, html, text, files);
    }
}

/// The kind of picture a part is, or `None` if it is none. Some senders only say so in the name.
fn picture_kind(kind: &str, name: &str) -> Option<String> {
    let kind = kind.to_ascii_lowercase();
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '+' | '.');
    if kind.starts_with("image/") && kind.chars().all(is_plain) {
        return Some(kind);
    }
    let ending = name.rsplit_once('.')?.1.to_ascii_lowercase();
    let kind = match ending.as_str() {
        "jpg" => "jpeg",
        "svg" => "svg+xml",
        "png" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "tiff" => &ending,
        _ => return None,
    };
    Some(format!("image/{kind}"))
}

/// Where HTML refers to pictures in the same message (`cid:`), with the name it uses for each. In
/// order, and none inside another.
pub fn places_of_pictures(html: &str) -> Vec<(Range<usize>, String)> {
    // The same length, so places in one are places in the other.
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(Range<usize>, String)> = vec![];
    for (start, scheme) in lower.match_indices("cid:") {
        // A name can hold what looks like the next one, as in `cid:(cid:x`.
        if found.last().is_some_and(|(last, _)| last.end > start) {
            continue;
        }
        let before = lower[..start].trim_end();
        let begins = ["\"", "'", "(", "=", "&quot;", "&#39;", "&#34;"];
        if !begins.iter().any(|begin| before.ends_with(begin)) {
            continue;
        }
        let rest = &lower[start..];
        let end =
            rest.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '<' | '>'));
        let Some(mut end) = end else { continue };
        for quote in ["&quot;", "&#39;", "&#34;"] {
            end = end.min(rest.find(quote).unwrap_or(end));
        }
        let name = html[start + scheme.len()..start + end].replace("&amp;", "&");
        found.push((start..start + end, decode_percent(&name)));
    }
    found
}

pub(crate) fn decode_percent(text: &str) -> String {
    let mut bytes = vec![];
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let code = after.get(..2).filter(|_| *first == b'%');
        let code =
            code.and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(*first));
        rest = &after[if code.is_some() { 2 } else { 0 }..];
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// How to get a file: Gmail's id for it, or the file itself when it is small.
pub(crate) enum Source {
    Id(String),
    Here(Vec<u8>),
}

/// The files of a message by the part they are.
pub(crate) fn sources(resource: Resource) -> HashMap<String, Source> {
    let mut found = HashMap::new();
    let mut parts = vec![resource.payload];
    while let Some(part) = parts.pop() {
        let source = match (part.body.attachment_id, part.body.data) {
            (Some(id), _) => Some(Source::Id(id)),
            (None, Some(data)) => decode(&data).map(Source::Here),
            _ => None,
        };
        found.extend(source.map(|source| (part.part_id, source)));
        parts.extend(part.parts);
    }
    found
}

pub(crate) fn decode(data: &str) -> Option<Vec<u8>> {
    BASE64.decode(data).ok()
}

/// Splits a `To` or `Cc` header, whose names may hold commas inside quotes.
pub(crate) fn parse_people(list: &str) -> Vec<Person> {
    let (mut quoted, mut escaped) = (false, false);
    list.split(|c| {
        let ends = c == ',' && !quoted;
        if c == '"' && !escaped {
            quoted = !quoted;
        }
        escaped = c == '\\' && !escaped;
        ends
    })
    .map(str::trim)
    .filter(|person| !person.is_empty())
    .map(|person| {
        let (name, address) = parse_sender(person);
        Person { name, address }
    })
    .collect()
}

/// Splits `"Shah, Priya" <priya@example.com>` into a name and an address.
fn parse_sender(from: &str) -> (String, String) {
    let (name, address) = match from.rsplit_once('<') {
        Some((name, rest)) => (name.trim(), rest.trim_end().trim_end_matches('>').trim()),
        None => ("", from),
    };
    let name = match name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
    {
        Some(quoted) => quoted.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => name.to_owned(),
    };
    let name = if name.trim().is_empty() {
        address.to_owned()
    } else {
        name
    };
    (name, address.to_owned())
}

/// Gmail escapes snippets as HTML, and senders pad them with invisible characters.
fn unescape(snippet: &str) -> String {
    let mut out = String::with_capacity(snippet.len());
    let mut rest = snippet;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest.find(';').and_then(|end| {
            let character = match &rest[1..end] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "nbsp" => ' ',
                code => code
                    .strip_prefix('#')
                    .and_then(|code| code.parse().ok())
                    .and_then(char::from_u32)?,
            };
            Some((character, end + 1))
        });
        let (character, used) = decoded.unwrap_or(('&', 1));
        out.push(character);
        rest = &rest[used..];
    }
    out.push_str(rest);
    out.retain(|c| {
        !matches!(
            c,
            '\u{200b}'..='\u{200f}' | '\u{34f}' | '\u{ad}' | '\u{feff}' | '\u{2007}'
        )
    });
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_anything_apart() {
        crate::hostile::each(|text| {
            parse_people(text);
            parse_sender(text);
            unescape(text);
            decode_percent(text);
            picture_kind(text, text);
            let mut end = 0;
            for (range, _) in places_of_pictures(text) {
                assert!(end <= range.start, "one place is inside another");
                assert!(text.get(range.clone()).is_some());
                end = range.end;
            }
        });
    }

    #[test]
    fn senders() {
        let parse = |from| {
            let (name, address) = parse_sender(from);
            format!("{name}|{address}")
        };
        assert_eq!(parse("Priya Shah <p@x.example>"), "Priya Shah|p@x.example");
        assert_eq!(
            parse(r#""Shah, \"P\"" <p@x.example>"#),
            r#"Shah, "P"|p@x.example"#
        );
        assert_eq!(parse("p@x.example"), "p@x.example|p@x.example");
        assert_eq!(parse("<p@x.example>"), "p@x.example|p@x.example");
        assert_eq!(parse(""), "|");
    }

    #[test]
    fn people() {
        let parse = |list| {
            let names = parse_people(list).into_iter();
            names.map(|person| person.name).collect::<Vec<_>>()
        };
        assert_eq!(
            parse(r#""Shah, \"P\"" <p@x.example>, me@x.example,, Bo <b@x.example>"#),
            [r#"Shah, "P""#, "me@x.example", "Bo"]
        );
        assert!(parse("").is_empty());
    }

    #[test]
    fn snippets() {
        assert_eq!(
            unescape("it&#39;s A&amp;B &lt;3 & more;"),
            "it's A&B <3 & more;"
        );
        assert_eq!(
            unescape("Hello \u{34f} \u{200c} \u{34f} there"),
            "Hello there"
        );
        assert_eq!(unescape("&amp;lt;"), "&lt;");
    }

    #[test]
    fn pictures_in_the_message() {
        let names = |html: &str| -> Vec<String> {
            let places = places_of_pictures(html).into_iter();
            places
                .map(|(place, name)| {
                    assert!(html[place].to_lowercase().starts_with("cid:"));
                    name
                })
                .collect()
        };
        assert_eq!(
            names(
                r#"é<IMG SRC="CID:Logo@x.example"><img src = 'cid:a%20b&amp;c'><img src=cid:d>
                <td style="background:url(cid:e)"><p style="background:url(&quot;cid:f&quot;)">"#
            ),
            ["Logo@x.example", "a b&c", "d", "e", "f"]
        );
        assert!(names("acid: rain, cid:1 <a title=\"placid:x\">").is_empty());
        assert_eq!(decode_percent("100%é%4"), "100%é%4");
    }

    #[test]
    fn attachments_and_pictures() {
        let part = |id: &str, kind: &str, name: &str, cid: Option<&str>| {
            let headers = cid.map(|cid| serde_json::json!({ "name": "Content-Id", "value": cid }));
            serde_json::json!({
                "partId": id, "mimeType": kind, "filename": name,
                "headers": Vec::from_iter(headers), "body": { "attachmentId": "x", "size": 7 },
            })
        };
        let html = BASE64.encode(r#"<img src="cid:logo"><img src="cid:photo">"#);
        let message = serde_json::json!({ "id": "a", "payload": { "parts": [
            { "partId": "0", "mimeType": "text/html", "body": { "data": html } },
            part("1", "image/png", "logo.png", Some("<logo>")),
            part("2", "application/octet-stream", "photo.JPG", Some("<photo>")),
            part("3", "image/png", "scan.png", Some("<not in the text>")),
            part("4", "application/pdf", "../plan\u{202e}.pdf", Some("<logo>")),
            part("5", "image/gif", "", Some("<logo>")),
            part("6", "message/rfc822", "", None),
        ]}});
        let content = Content::from(serde_json::from_value::<Resource>(message).unwrap());
        let files: Vec<_> = content
            .files
            .iter()
            .map(|file| {
                (
                    &*file.part,
                    &*file.name,
                    &*file.kind,
                    file.shown_as.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            files,
            [
                ("1", "logo.png", "image/png", Some("logo")),
                ("2", "photo.JPG", "image/jpeg", Some("photo")),
                ("3", "scan.png", "image/png", None),
                ("4", "plan.pdf", "application/pdf", None),
                ("5", "Untitled", "image/gif", Some("logo")),
                ("6", "Untitled", "message/rfc822", None),
            ]
        );
    }
}
