//! Turns Gmail's message format into what the app stores.

use std::collections::HashMap;

use base64::{
    Engine as _,
    alphabet::URL_SAFE,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use serde::{Deserialize, Serialize};

use crate::{
    compose::Headers,
    files::safe_name,
    html::{decode, is_invisible, places_of_pictures},
};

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
            bcc: parse_people(header("Bcc")),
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
    /// Only in mail of the user's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bcc: Vec<Person>,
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
            (None, Some(data)) => decode_bytes(&data).map(Source::Here),
            _ => None,
        };
        found.extend(source.map(|source| (part.part_id, source)));
        parts.extend(part.parts);
    }
    found
}

pub(crate) fn decode_bytes(data: &str) -> Option<Vec<u8>> {
    BASE64.decode(data).ok()
}

/// Splits a `To` or `Cc` header. Names may hold commas inside quotes, remarks stand in round
/// brackets, and a group has a name of its own, as in `Team: a@x.example, b@x.example;`.
pub(crate) fn parse_people(list: &str) -> Vec<Person> {
    // A bracket that never closes is no remark, and must not swallow everybody after it.
    split_people(list, true)
        .or_else(|| split_people(list, false))
        .unwrap_or_default()
}

/// `None` if a remark never ends.
fn split_people(list: &str, has_remarks: bool) -> Option<Vec<Person>> {
    let mut people = vec![];
    let (mut one, mut remark) = (String::new(), String::new());
    let mut finish = |one: &mut String, remark: &mut String| {
        if !one.trim().is_empty() {
            let (mut name, address) = parse_sender(one.trim());
            // Old programs write the name there.
            if name == address && !remark.trim().is_empty() {
                remark.trim().clone_into(&mut name);
            }
            people.push(Person { name, address });
        }
        one.clear();
        remark.clear();
    };
    let (mut quoted, mut escaped, mut in_address, mut depth) = (false, false, false, 0usize);
    for c in list.chars() {
        let plain = !quoted && !escaped;
        match c {
            '(' if plain && has_remarks => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ')' if plain && depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    continue;
                }
            }
            _ => {}
        }
        if depth > 0 {
            escaped = c == '\\' && !escaped;
            remark.push(c);
            continue;
        }
        match c {
            '"' if !escaped => quoted = !quoted,
            '<' if plain => in_address = true,
            '>' if plain => in_address = false,
            ',' | ';' if plain => {
                in_address = false;
                finish(&mut one, &mut remark);
                continue;
            }
            // What came before is the name of a group.
            ':' if plain && !in_address => {
                one.clear();
                continue;
            }
            _ => {}
        }
        escaped = c == '\\' && !escaped;
        one.push(c);
    }
    finish(&mut one, &mut remark);
    (depth == 0).then_some(people)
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
    let mut text = decode(snippet);
    text.retain(|c| !is_invisible(c));
    // What joins emoji joins nothing here.
    let words = text.split_whitespace().filter(|word| *word != "\u{200d}");
    words.collect::<Vec<_>>().join(" ")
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
        });
    }

    #[test]
    fn a_long_mail_takes_no_longer_than_it_should() {
        crate::hostile::long(|text| {
            parse_people(text);
            unescape(text);
            decode_percent(text);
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
        assert!(parse("undisclosed-recipients:;").is_empty());
        assert_eq!(
            parse(
                "Team: a@x.example, Bo <b@x.example>; c@x.example (Cy (Jr)), \"d: e\" <d@x.example>"
            ),
            ["a@x.example", "Bo", "Cy (Jr)", "d: e"]
        );
        // A bracket that somebody forgot to close.
        assert_eq!(parse("Bo (x <b@x.example>, me@x.example").len(), 2);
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
    fn percent_signs() {
        assert_eq!(decode_percent("a%20b"), "a b");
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
