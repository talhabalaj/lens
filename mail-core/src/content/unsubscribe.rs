//! Tells the sender of a list to stop. A message can say how in its headers, and some senders take
//! a single request from the app for it (RFC 8058). The address comes from a stranger, and asking
//! tells the sender that somebody reads this, so nothing here happens unless the user asked.

use std::time::Duration;

use ureq::{Agent, unversioned::transport::DefaultConnector};
use url::Url;

use crate::{
    Error, Hold as _, Result,
    attachments::Connection,
    images::Outside,
    message::{Header, Resource},
    pool::Pool,
};

const LIST: &str = "List-Unsubscribe";
const POST: &str = "List-Unsubscribe-Post";
const CHECKED: &str = "Authentication-Results";
const SIGNATURE: &str = "DKIM-Signature";
/// What to ask Gmail for.
pub(crate) const HEADERS: [&str; 4] = [LIST, POST, CHECKED, SIGNATURE];
/// Both the value of the header and the whole of the request.
const ONE_CLICK: &str = "List-Unsubscribe=One-Click";
/// How Gmail signs its own checks.
const GMAIL: &str = "mx.google.com";
/// Shorter starts of a signature could belong to several.
const LEAST_OF_SIGNATURE: usize = 8;

/// How a message says that one can unsubscribe. May be nothing at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ways {
    /// Takes one request from the app. Only if the message proves that the address is the sender's.
    pub one_click: Option<String>,
    /// A page for the browser.
    pub page: Option<String>,
    /// A `mailto:` address, which wants a message.
    pub mail: Option<String>,
}

/// Its threads end when this is dropped.
pub struct Unsubscriber {
    connection: Connection,
    agent: Agent,
    pool: Pool,
    anywhere: bool,
}

impl Unsubscriber {
    /// `anywhere` also allows this computer and its network, and no encryption, for tests.
    pub(crate) fn new(connection: Connection, anywhere: bool) -> Self {
        let config = Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .https_only(!anywhere)
            // The sender must not answer with one. It could also lead somewhere else.
            .max_redirects(0)
            .http_status_as_error(false)
            // It would look up the address itself, past the check of where that leads.
            .proxy(None)
            .user_agent("Mozilla/5.0")
            .build();
        Self {
            connection,
            agent: Agent::with_parts(config, DefaultConnector::default(), Outside { anywhere }),
            pool: Pool::new("mail-unsubscribe", 1),
            anywhere,
        }
    }

    /// Asks Gmail for the headers of this message, which are not kept here. Answers from another
    /// thread.
    pub fn ways(&self, message: String, answer: impl FnOnce(Result<Ways>) + Send + 'static) {
        let gmail = self.connection.hold().clone();
        let anywhere = self.anywhere;
        self.pool.run(move || {
            let found = gmail.ok_or(Error::SignedOut);
            answer(found.and_then(|gmail| ways(&gmail.headers(&message, &HEADERS)?, anywhere)));
        });
    }

    /// Sends the one request to an address from `Ways::one_click`. Says `true` if the sender took
    /// it. Nothing is tried twice, and no part of the answer but its status counts.
    pub fn send(&self, address: String, answer: impl FnOnce(bool) + Send + 'static) {
        let agent = self.agent.clone();
        self.pool.run(move || {
            let request = agent
                .post(&address)
                .header("Content-Type", "application/x-www-form-urlencoded");
            let answered = request.send(ONE_CLICK);
            answer(answered.is_ok_and(|answered| answered.status().is_success()));
        });
    }
}

fn ways(message: &Resource, anywhere: bool) -> Result<Ways> {
    if message.label_ids.iter().any(|label| label == "SPAM") {
        // It would only tell them that somebody is there.
        return Err(Error::Other("Lens does not unsubscribe from spam".into()));
    }
    let headers = message.headers();
    let list = values(headers, LIST);
    let addresses: Vec<_> = list.iter().flat_map(|value| addresses(value)).collect();
    let find = |schemes: &[&str]| {
        let mut found = addresses.iter();
        let found = found.find(|url| schemes.contains(&url.scheme()));
        found.map(ToString::to_string)
    };
    let is_safe = |url: &&Url| {
        let encrypted = url.scheme() == "https" && url.port().is_none();
        (encrypted || anywhere && url.scheme() == "http")
            && url.username().is_empty()
            && url.password().is_none()
    };
    // With two of a header, the signature may be for the other one.
    let asks = values(headers, POST);
    let is_offered = list.len() == 1 && matches!(asks[..], [value] if value.trim() == ONE_CLICK);
    let one_click = match is_offered && is_signed(headers) {
        true => addresses.iter().find(is_safe).map(ToString::to_string),
        false => None,
    };
    Ok(Ways {
        one_click,
        page: find(&["https", "http"]),
        mail: find(&["mailto"]),
    })
}

fn values<'a>(headers: &'a [Header], name: &str) -> Vec<&'a str> {
    let same = headers
        .iter()
        .filter(|it| it.name.eq_ignore_ascii_case(name));
    same.map(|header| &*header.value).collect()
}

/// The addresses in a header like `<https://x.example/stop>, <mailto:stop@x.example>`.
fn addresses(value: &str) -> Vec<Url> {
    let parts = value.split('<').skip(1);
    let parts = parts.filter_map(|part| part.split_once('>'));
    // A long header is folded, also inside an address.
    let plain = |text: &str| -> String { text.split_whitespace().collect() };
    parts
        .filter_map(|(address, _)| Url::parse(&plain(address)).ok())
        .collect()
}

/// Whether Gmail found a valid signature on both headers.
fn is_signed(headers: &[Header]) -> bool {
    // Gmail puts its own on top. Those below came with the message, so anyone may have written them.
    let checked = values(headers, CHECKED);
    let Some(checked) = checked.first() else {
        return false;
    };
    let checked = without_comments(checked);
    let mut results = split(&checked, |c| c == ';').into_iter();
    let by = results.next().unwrap_or_default();
    if by.split_whitespace().next() != Some(GMAIL) {
        return false;
    }
    let signatures: Vec<_> = values(headers, SIGNATURE).into_iter().map(tags).collect();
    results.any(|result| {
        let words = split(result, char::is_whitespace);
        let mut words = words.into_iter().filter(|word| !word.is_empty());
        if !words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("dkim=pass"))
        {
            return false;
        }
        let start = words.find_map(|word| word.strip_prefix("header.b="));
        let start = start.unwrap_or_default().trim_matches('"');
        if start.len() < LEAST_OF_SIGNATURE {
            return false;
        }
        let mut same = signatures
            .iter()
            .filter(|tags| tag(tags, "b").starts_with(start));
        // With two that begin the same, it is unclear which one is valid.
        let (Some(signature), None) = (same.next(), same.next()) else {
            return false;
        };
        let signed = tag(signature, "h").to_ascii_lowercase();
        [LIST, POST].iter().all(|name| {
            let mut signed = signed.split(':');
            signed.any(|signed| signed.eq_ignore_ascii_case(name))
        })
    })
}

/// The `name=value` parts of a signature, without any space.
fn tags(signature: &str) -> Vec<(String, String)> {
    let plain = |text: &str| -> String { text.split_whitespace().collect() };
    let parts = signature.split(';').filter_map(|part| part.split_once('='));
    parts
        .map(|(name, value)| (plain(name), plain(value)))
        .collect()
}

fn tag<'a>(tags: &'a [(String, String)], name: &str) -> &'a str {
    let found = tags.iter().find(|(other, _)| other == name);
    found.map_or("", |(_, value)| value)
}

fn without_comments(text: &str) -> String {
    let (mut depth, mut quoted) = (0, false);
    let mut left = String::new();
    for c in text.chars() {
        match c {
            '"' if depth == 0 => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted && depth > 0 => {
                depth -= 1;
                left.push(' ');
                continue;
            }
            _ => {}
        }
        if depth == 0 {
            left.push(c);
        }
    }
    left
}

/// Splits, but not inside quotes.
fn split(text: &str, at: impl Fn(char) -> bool) -> Vec<&str> {
    let mut quoted = false;
    text.split(|c| {
        quoted ^= c == '"';
        !quoted && at(c)
    })
    .collect()
}

/// For the app to say where a request would go.
pub fn host(address: &str) -> String {
    let url = Url::parse(address).ok();
    let host = url.as_ref().and_then(Url::host_str);
    host.unwrap_or_default().trim_start_matches("www.").into()
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read as _, Write as _},
        net::TcpListener,
        sync::{Arc, Mutex, mpsc::channel},
        time::Instant,
    };

    use super::*;

    const SIGNED: &str = "v=1; a=rsa-sha256; d=news.example; s=k1;\r\n h=from:to:subject:list-unsubscribe:\r\n List-Unsubscribe-Post; bh=x=; b=AbCd/efg\r\n hIJKLMN==";
    const PASS: &str = "mx.google.com; dkim=pass (2048-bit; ok) header.i=@news.example header.s=k1 header.b=\"AbCd/efg\"; spf=pass smtp.mailfrom=x";
    const WAY: &str =
        "<mailto:stop@news.example?subject=stop>,\r\n <https://news.example/\r\n stop?u=1>";

    fn found(headers: &[(&str, &str)], label: &str) -> Result<Ways> {
        let headers = headers
            .iter()
            .map(|(name, value)| serde_json::json!({ "name": name, "value": value }));
        let message = serde_json::json!({
            "id": "a", "labelIds": [label],
            "payload": { "headers": headers.collect::<Vec<_>>() },
        });
        ways(&serde_json::from_value(message).unwrap(), false)
    }

    fn one_click(headers: &[(&str, &str)]) -> Option<String> {
        found(headers, "INBOX").unwrap().one_click
    }

    #[test]
    fn a_signed_message_can_take_one_click() {
        let headers = [
            (CHECKED, PASS),
            (SIGNATURE, SIGNED),
            (LIST, WAY),
            (POST, ONE_CLICK),
        ];
        let ways = found(&headers, "INBOX").unwrap();
        let address = Some("https://news.example/stop?u=1".to_owned());
        assert_eq!(ways.one_click, address);
        assert_eq!(ways.page, address);
        assert_eq!(ways.mail.unwrap(), "mailto:stop@news.example?subject=stop");
        assert!(found(&headers, "SPAM").is_err());
        assert_eq!(found(&[], "INBOX").unwrap(), Ways::default());
    }

    #[test]
    fn no_click_without_proof() {
        fn all(checked: &str, signature: &str, list: &str, post: &str) -> Option<String> {
            one_click(&[
                (CHECKED, checked),
                (SIGNATURE, signature),
                (LIST, list),
                (POST, post),
            ])
        }
        assert!(all(PASS, SIGNED, WAY, ONE_CLICK).is_some());
        let failed = PASS.replace("dkim=pass", "dkim=fail");
        let elsewhere = PASS.replace("mx.google.com", "mx.google.com.evil.example");
        let other = PASS.replace("AbCd", "XbCd");
        let short = PASS.replace("AbCd/efg", "AbCd");
        let hidden = PASS.replace("dkim=pass", "dkim=fail (dkim=pass)");
        let quoted = "mx.google.com; spf=\"; dkim=pass header.b=AbCd/efg ;\"";
        for checked in [&failed, &elsewhere, &other, &short, &hidden, quoted, ""] {
            assert_eq!(all(checked, SIGNED, WAY, ONE_CLICK), None, "{checked}");
        }
        // The signature has to cover both.
        for name in ["list-unsubscribe:", "List-Unsubscribe-Post"] {
            let signature = SIGNED.replace(name, "x");
            assert_eq!(all(PASS, &signature, WAY, ONE_CLICK), None);
        }
        for way in [
            "<http://news.example/stop>",
            "<https://a:b@news.example/stop>",
            "<https://news.example:22/stop>",
            "<mailto:stop@news.example>",
            "https://news.example/stop",
        ] {
            assert_eq!(all(PASS, SIGNED, way, ONE_CLICK), None, "{way}");
        }
        assert_eq!(all(PASS, SIGNED, WAY, "List-Unsubscribe=Yes"), None);
    }

    #[test]
    fn what_the_sender_wrote_proves_nothing() {
        // Only the topmost result is Gmail's.
        let failed = PASS.replace("dkim=pass", "dkim=fail");
        let rest = [(SIGNATURE, SIGNED), (LIST, WAY), (POST, ONE_CLICK)];
        let with = |more: &[(&'static str, &'static str)]| [more, &rest].concat();
        let failed: &'static str = failed.leak();
        assert_eq!(
            one_click(&with(&[(CHECKED, failed), (CHECKED, PASS)])),
            None
        );
        // A header added to a signed message, and a second signature that looks like the valid one.
        let page = "<https://evil.example>";
        assert_eq!(one_click(&with(&[(CHECKED, PASS), (LIST, page)])), None);
        assert_eq!(
            one_click(&with(&[(CHECKED, PASS), (POST, ONE_CLICK)])),
            None
        );
        let weak: &'static str = SIGNED.replace("list-unsubscribe:", "x:").leak();
        assert_eq!(
            one_click(&with(&[(CHECKED, PASS), (SIGNATURE, weak)])),
            None
        );
        assert!(one_click(&with(&[(CHECKED, PASS)])).is_some());
    }

    /// Answers every request with this, and keeps them.
    fn server(answer: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = String::new();
                while !request.ends_with(ONE_CLICK) {
                    let mut piece = [0; 4096];
                    match stream.read(&mut piece) {
                        Ok(length) if length > 0 => {
                            request += &String::from_utf8_lossy(&piece[..length]);
                        }
                        _ => break,
                    }
                }
                log.lock().unwrap().push(request);
                let _ = stream.write_all(answer.as_bytes());
                // An answer without an end.
                while answer.contains("chunked") && stream.write_all(b"4\r\nmore\r\n").is_ok() {}
            }
        });
        (origin, seen)
    }

    fn send(address: &str, anywhere: bool) -> bool {
        let unsubscriber = Unsubscriber::new(Connection::default(), anywhere);
        let (send, answer) = channel();
        unsubscriber.send(address.into(), move |done| send.send(done).unwrap());
        answer.recv_timeout(Duration::from_secs(40)).unwrap()
    }

    #[test]
    fn sends_what_the_rfc_says_and_nothing_about_the_user() {
        let (origin, seen) = server("HTTP/1.1 202 OK\r\nContent-Length: 0\r\n\r\n");
        assert!(send(&format!("{origin}/stop?u=1"), true));
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        let (head, body) = requests[0].split_once("\r\n\r\n").unwrap();
        assert_eq!(body, ONE_CLICK);
        let head = head.to_lowercase();
        assert!(head.starts_with("post /stop?u=1 http/1.1"));
        assert!(head.contains("content-type: application/x-www-form-urlencoded"));
        for secret in ["cookie", "authorization", "referer", "origin:"] {
            assert!(!head.contains(secret), "{secret}");
        }
    }

    #[test]
    fn follows_no_redirect_and_reads_no_long_answer() {
        let (other, others) = server("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        let moved =
            format!("HTTP/1.1 302 Found\r\nLocation: {other}/router\r\nContent-Length: 0\r\n\r\n");
        let (origin, _) = server(moved.leak());
        assert!(!send(&origin, true));
        assert!(others.lock().unwrap().is_empty());
        let (origin, _) = server("HTTP/1.1 500 No\r\nContent-Length: 0\r\n\r\n");
        assert!(!send(&origin, true));
        let (origin, _) = server("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
        let start = Instant::now();
        assert!(send(&origin, true));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stays_out_of_the_users_network() {
        let (origin, seen) = server("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        assert!(!send(&origin, false));
        assert!(!send(&origin.replace("http:", "https:"), false));
        // The same with only the check of the address in the way.
        let config = Agent::config_builder().build();
        let outside = Outside { anywhere: false };
        let agent = Agent::with_parts(config, DefaultConnector::default(), outside);
        assert!(agent.post(&origin).send(ONE_CLICK).is_err());
        assert!(seen.lock().unwrap().is_empty());
    }

    #[test]
    fn takes_anything_apart() {
        crate::hostile::each(|text| {
            addresses(text);
            without_comments(text);
            tags(text);
            host(text);
        });
    }
}
