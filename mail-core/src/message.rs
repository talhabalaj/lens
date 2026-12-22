//! Turns Gmail's message format into what the app stores.

use base64::{
    Engine as _,
    alphabet::URL_SAFE,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use serde::{Deserialize, Serialize};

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
    mime_type: String,
    filename: String,
    headers: Vec<Header>,
    body: Body,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Header {
    name: String,
    value: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Body {
    data: Option<String>,
    size: u64,
}

/// What the inbox shows of a message.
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
}

impl From<Resource> for Message {
    fn from(resource: Resource) -> Self {
        let header = |name: &str| {
            resource
                .payload
                .headers
                .iter()
                .find(|header| header.name.eq_ignore_ascii_case(name))
                .map(|header| header.value.trim())
                .unwrap_or_default()
        };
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
            date: resource.internal_date.parse().unwrap_or_default(),
            sender,
            address,
            subject,
            snippet: unescape(&resource.snippet),
            id: resource.id,
            thread_id: resource.thread_id,
            labels: resource.label_ids,
            recipients,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Person {
    /// The address when the sender gave no name.
    pub name: String,
    pub address: String,
}

/// Something attached to a message. Only described so far, not downloaded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub bytes: u64,
}

impl From<Resource> for Content {
    fn from(resource: Resource) -> Self {
        let (mut html, mut text, mut files) = (vec![], vec![], vec![]);
        collect(&resource.payload, &mut html, &mut text, &mut files);
        let join = |parts: Vec<String>| (!parts.is_empty()).then(|| parts.join("\n"));
        Self {
            id: resource.id,
            html: join(html),
            text: join(text),
            files,
        }
    }
}

fn collect(part: &Part, html: &mut Vec<String>, text: &mut Vec<String>, files: &mut Vec<File>) {
    // A named part is an attachment, even when it is text. A picture with an id is one that
    // the HTML places itself.
    if !part.filename.is_empty() {
        let placed = part.mime_type.starts_with("image/")
            && part
                .headers
                .iter()
                .any(|header| header.name.eq_ignore_ascii_case("Content-ID"));
        if !placed {
            files.push(File {
                name: part.filename.clone(),
                bytes: part.body.size,
            });
        }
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

/// Splits a `To` or `Cc` header, whose names may hold commas inside quotes.
fn parse_people(list: &str) -> Vec<Person> {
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
}
