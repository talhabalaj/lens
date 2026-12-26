//! A small stand-in for Gmail and Google's login, on localhost. All mail in it is made up.

use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

use base64::{Engine as _, prelude::*};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use url::Url;

pub const REFRESH: &str = "refresh-1";

#[derive(Default)]
pub struct State {
    pub account: String,
    /// Oldest first.
    pub messages: Vec<Value>,
    pub history: Vec<Value>,
    /// History before this is forgotten.
    pub oldest_history: usize,
    pub login_valid: bool,
    pub scope: String,
    /// Refuse this many API calls with a rate limit first.
    pub rate_limited: usize,
    /// The same, for conversations only.
    pub threads_limited: usize,
    /// Only the current one works; changing it makes clients refresh.
    pub access: String,
    /// Refuse this many searches with a rate limit first.
    pub searches_limited: usize,
    pub calls: HashMap<String, usize>,
    /// What clients searched for.
    pub searches: Vec<String>,
    /// Refuse to list mail, without a rate limit.
    pub lists_fail: bool,
    /// Refuse to name the labels.
    pub labels_fail: bool,
    /// Pretends that the network is this slow.
    pub line: Option<Line>,
    /// Bytes sent to the client.
    pub sent: usize,
    pub watched: bool,
    /// Pushes that wait for the client.
    pub pushes: usize,
    /// Refuse this many times to report changes.
    pub no_watch: usize,
    /// Drop every connection.
    pub offline: bool,
    /// Answers about conversations are this old when they arrive.
    pub slow_threads: Option<Duration>,
    /// Answers from the path that ends like this are this old when they arrive.
    pub slow_path: Option<(&'static str, Duration)>,
    /// Asking for this message fails this many times.
    pub broken: (String, usize),
    /// Fail to save drafts with this in them.
    pub broken_draft: Option<String>,
    /// Do as many changes as this without answering.
    pub silent: usize,
    /// The labels the user made: id and name.
    pub labels: Vec<(String, String)>,
    /// What was asked for, such as `/threads/a/modify {..}`.
    pub changes: Vec<String>,
    /// Refuse to change mail, like for a login without permission.
    pub read_only: bool,
    /// How often a message was sent whole. Each time its files have other ids, like at Gmail.
    pub round: usize,
    /// Ids of files from before this round are forgotten.
    pub oldest_round: usize,
    /// Refuse to push, like for a login without permission.
    pub no_push: bool,
    /// The drafts: their ids, and the messages in them.
    pub drafts: Vec<(String, String)>,
    /// What happens to the next requests to send, instead of what should.
    pub mishaps: VecDeque<Mishap>,
    /// Do this many requests to save a draft without answering.
    pub drafts_silent: usize,
    /// The next draft that is saved goes out from a phone at once, and nobody hears that it was
    /// saved. With `true` the phone gives it another `Message-ID`.
    pub phone_sends: Option<bool>,
    /// Every message that went out, as it was given to Gmail.
    pub outgoing: Vec<Vec<u8>>,
    /// The settings of the addresses to send from.
    pub senders: Vec<Value>,
    /// Counts what was made here, for ids.
    made: usize,
    raw: HashMap<String, Vec<u8>>,
    challenge: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mishap {
    /// Sent, but the answer gets lost.
    Unanswered,
    /// Neither sent nor answered.
    Lost,
    /// Sent, but the server says that something went wrong.
    Confused,
    /// Not answered, and sent this much later.
    Late(Duration),
    /// The draft is gone, but nothing was sent as far as anyone can see.
    Vanished,
    Refused(u16, &'static str),
}

#[derive(Clone, Copy)]
pub struct Line {
    pub round_trip: Duration,
    pub bytes_per_second: usize,
}

#[derive(Clone)]
pub struct Fake {
    pub origin: String,
    state: Arc<Mutex<State>>,
    pushed: Arc<Condvar>,
    /// All downloads share one line.
    wire: Arc<Mutex<()>>,
}

impl Fake {
    pub fn start(port: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let fake = Self {
            origin: format!("http://{}", listener.local_addr().unwrap()),
            state: Arc::new(Mutex::new(State {
                account: "me@personal.example".into(),
                login_valid: true,
                scope: "https://www.googleapis.com/auth/gmail.modify".into(),
                access: "access-1".into(),
                labels: vec![("Label_1".into(), "Receipts".into())],
                ..Default::default()
            })),
            pushed: Default::default(),
            wire: Default::default(),
        };
        let server = fake.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = server.clone();
                std::thread::spawn(move || server.serve(stream));
            }
        });
        fake
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// New mail, announced like Gmail does.
    pub fn deliver(&self, message: Value) {
        let mut state = self.state();
        state.add(message);
        if state.watched {
            state.pushes += 1;
            self.pushed.notify_all();
        }
    }

    /// Waits for a push for up to a second; Google waits longer.
    fn pull(&self) -> Value {
        let state = self.state();
        let (mut state, _) = self
            .pushed
            .wait_timeout_while(state, Duration::from_secs(1), |state| state.pushes == 0)
            .unwrap();
        let received: Vec<_> = (0..state.pushes)
            .map(|ix| json!({ "ackId": ix.to_string(), "message": {} }))
            .collect();
        state.pushes = 0;
        match received.is_empty() {
            true => json!({}),
            false => json!({ "receivedMessages": received }),
        }
    }

    fn batch(&self, body: &str, token: &str) -> String {
        let mut answer = String::new();
        for part in body.split("--mail-client-batch\r\n").skip(1) {
            let id = part.split_once("Content-ID: <").unwrap().1;
            let id = id.split_once('>').unwrap().0;
            let path = part.split_once("GET ").unwrap().1.lines().next().unwrap();
            let url = Url::parse(&self.origin).unwrap().join(path).unwrap();
            let query = pairs(url.query().unwrap_or_default());
            let (status, content) = self.answer(url.path(), &query, &HashMap::new(), token);
            answer += &format!(
                "--batch_fake\r\nContent-Type: application/http\r\nContent-ID: <response-{id}>\r\n\r\n\
                 HTTP/1.1 {status} Status\r\nContent-Type: application/json\r\n\r\n{content}\r\n"
            );
        }
        answer + "--batch_fake--\r\n"
    }

    fn send(&self, stream: &mut TcpStream, head: &str, body: &[u8]) -> Option<()> {
        let line = self.state().line;
        self.state().sent += body.len();
        let head = format!("{head}Content-Length: {}\r\n\r\n", body.len());
        let Some(line) = line else {
            stream.write_all(head.as_bytes()).ok()?;
            return stream.write_all(body).ok();
        };
        std::thread::sleep(line.round_trip);
        stream.write_all(head.as_bytes()).ok()?;
        for piece in body.chunks(1400) {
            let _wire = self.wire.lock().unwrap();
            std::thread::sleep(Duration::from_secs_f64(
                piece.len() as f64 / line.bytes_per_second as f64,
            ));
            stream.write_all(piece).ok()?;
        }
        Some(())
    }

    fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut stream = stream;
        loop {
            let mut first = String::new();
            if reader.read_line(&mut first).ok()? == 0 {
                return None;
            }
            let (mut length, mut token, mut gzip) = (None, String::new(), false);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).ok()?;
                let line = line.trim();
                if line.is_empty() {
                    break;
                }
                let (name, value) = line.split_once(':')?;
                match name.to_lowercase().as_str() {
                    "content-length" => length = Some(value.trim().parse().ok()?),
                    "authorization" => token = value.trim().trim_start_matches("Bearer ").into(),
                    // Google only compresses for clients that name gzip here.
                    "user-agent" => gzip = value.contains("gzip"),
                    _ => {}
                }
            }
            let mut body = vec![0; length.unwrap_or(0)];
            reader.read_exact(&mut body).ok()?;
            if self.state().offline {
                return None;
            }
            let url = Url::parse(&self.origin)
                .ok()?
                .join(first.split(' ').nth(1)?)
                .ok()?;
            let query = pairs(url.query().unwrap_or_default());
            if url.path() == "/auth" {
                // Stands in for the person clicking "Allow".
                self.state().challenge.clone_from(&query["code_challenge"]);
                let back = format!(
                    "{}/?state={}&code=good-code",
                    query["redirect_uri"], query["state"]
                );
                write!(
                    stream,
                    "HTTP/1.1 302 Found\r\nLocation: {back}\r\nContent-Length: 0\r\n\r\n"
                )
                .ok()?;
                continue;
            }
            let text = String::from_utf8_lossy(&body);
            let authorized = token == self.state().access;
            let mut kind = "application/json";
            let (status, answer) = match url.path() {
                "/batch" if authorized => {
                    *self.state().calls.entry("/batch".into()).or_default() += 1;
                    kind = "multipart/mixed; boundary=batch_fake";
                    let answer = self.batch(&text, &token);
                    let slow = self.state().slow_threads;
                    if let Some(slow) = slow.filter(|_| text.contains("/threads/")) {
                        *self.state().calls.entry("slow".into()).or_default() += 1;
                        std::thread::sleep(slow);
                    }
                    (200, answer)
                }
                path if first.starts_with("POST /me")
                    && !path.ends_with("/watch")
                    && path != "/me/drafts/send"
                    && authorized =>
                {
                    // Google insists on a length, also for nothing.
                    let (status, answer) = match length {
                        None => (411, json!({ "error": { "message": "lengthRequired" } })),
                        Some(_) => self.state().change(path, &text),
                    };
                    let mut state = self.state();
                    if state.silent > 0 {
                        state.silent -= 1;
                        return None;
                    }
                    (status, answer.to_string())
                }
                path if authorized
                    && (path.starts_with("/upload/")
                        || path == "/me/drafts/send"
                        || first.starts_with("DELETE ")) =>
                {
                    let id = path.rsplit('/').next().unwrap_or_default();
                    let (status, answer) = match first.split(' ').next() {
                        _ if path == "/me/drafts/send" => self.send_draft(&text)?,
                        Some("DELETE") => self.state().delete_draft(id),
                        verb => {
                            let id = (verb == Some("PUT")).then_some(id);
                            let answer = self.state().save_draft(id, &body);
                            let mut state = self.state();
                            if let Some(renames) = state.phone_sends.take() {
                                let draft = answer.1["id"].as_str().unwrap();
                                state.send_draft(draft);
                                if renames {
                                    state.rename_last();
                                }
                                return None;
                            }
                            if state.drafts_silent > 0 {
                                state.drafts_silent -= 1;
                                return None;
                            }
                            answer
                        }
                    };
                    (status, answer.to_string())
                }
                path if path.ends_with(":pull") && authorized && !self.state().no_push => {
                    (200, self.pull().to_string())
                }
                path => {
                    let (status, answer) = self.answer(path, &query, &pairs(&text), &token);
                    let slow = self.state().slow_path;
                    if let Some((_, slow)) = slow.filter(|(end, _)| path.ends_with(end)) {
                        *self.state().calls.entry("slow".into()).or_default() += 1;
                        std::thread::sleep(slow);
                    }
                    let answer = match status {
                        204 => String::new(),
                        _ => answer.to_string(),
                    };
                    (status, answer)
                }
            };
            let mut head = format!("HTTP/1.1 {status} Status\r\nContent-Type: {kind}\r\n");
            let mut answer = answer.into_bytes();
            if gzip && !answer.is_empty() {
                let mut packer = GzEncoder::new(vec![], Compression::default());
                packer.write_all(&answer).ok()?;
                answer = packer.finish().ok()?;
                head += "Content-Encoding: gzip\r\n";
            }
            self.send(&mut stream, &head, &answer)?;
        }
    }

    /// `None` for no answer at all.
    fn send_draft(&self, body: &str) -> Option<(u16, Value)> {
        let body: Value = serde_json::from_str(body).unwrap();
        let id = body["id"].as_str().unwrap().to_owned();
        let mishap = self.state().mishaps.pop_front();
        match mishap {
            None => Some(self.state().send_draft(&id)),
            Some(Mishap::Unanswered) => {
                self.state().send_draft(&id);
                None
            }
            Some(Mishap::Lost) => None,
            Some(Mishap::Confused) => {
                self.state().send_draft(&id);
                Some(error(503, "backendError"))
            }
            Some(Mishap::Late(wait)) => {
                let fake = self.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(wait);
                    fake.state().send_draft(&id);
                });
                None
            }
            Some(Mishap::Vanished) => {
                self.state().delete_draft(&id);
                None
            }
            Some(Mishap::Refused(status, why)) => Some(error(status, why)),
        }
    }

    fn answer(
        &self,
        path: &str,
        query: &HashMap<String, String>,
        form: &HashMap<String, String>,
        token: &str,
    ) -> (u16, Value) {
        let mut state = self.state();
        *state.calls.entry(path.to_owned()).or_default() += 1;
        match path {
            "/token" => {
                let known = match form["grant_type"].as_str() {
                    "refresh_token" => form["refresh_token"] == REFRESH && state.login_valid,
                    _ => {
                        let proof =
                            BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]));
                        form["code"] == "good-code" && proof == state.challenge
                    }
                };
                if !known {
                    return (400, json!({ "error": "invalid_grant" }));
                }
                let answer = json!({
                    "access_token": state.access, "refresh_token": REFRESH,
                    "expires_in": 3599, "scope": state.scope,
                });
                return (200, answer);
            }
            "/revoke" => {
                state.login_valid = false;
                return (200, json!({}));
            }
            _ => {}
        }
        if token != state.access {
            return error(401, "authError");
        }
        if state.rate_limited > 0 {
            state.rate_limited -= 1;
            return error(403, "rateLimitExceeded");
        }
        if state.broken.1 > 0 && path.ends_with(&format!("/messages/{}", state.broken.0)) {
            state.broken.1 -= 1;
            return error(500, "backendError");
        }
        if path.contains("/threads/") && state.threads_limited > 0 {
            state.threads_limited -= 1;
            return error(403, "rateLimitExceeded");
        }
        if path.ends_with(":pull") {
            return error(403, "forbidden");
        }
        if path.ends_with(":acknowledge") {
            return (200, json!({}));
        }
        let number = |name: &str| query.get(name).and_then(|n| n.parse::<usize>().ok());
        match path.strip_prefix("/me").unwrap_or(path) {
            "/watch" if state.no_watch > 0 => {
                state.no_watch -= 1;
                error(500, "backendError")
            }
            "/watch" => {
                state.watched = true;
                (200, json!({ "historyId": "1", "expiration": "1" }))
            }
            "/profile" => (
                200,
                json!({ "emailAddress": state.account, "historyId": state.history.len().to_string() }),
            ),
            "/labels" if state.labels_fail => error(500, "backendError"),
            "/labels" => (200, {
                let user = state.labels.iter();
                let user = user.map(|(id, name)| json!({ "id": id, "name": name, "type": "user" }));
                let inbox = json!({ "id": "INBOX", "name": "INBOX", "type": "system" });
                json!({ "labels": std::iter::once(inbox).chain(user).collect::<Vec<_>>() })
            }),
            "/settings/sendAs" => (200, json!({ "sendAs": state.senders })),
            "/drafts" => {
                let wanted = query.get("q").and_then(|q| q.strip_prefix("rfc822msgid:"));
                let found = state.drafts.iter().filter(|(_, message)| {
                    let message = state.messages.iter().find(|it| it["id"] == **message);
                    let id = message.map_or_default(|it| header(it, "Message-ID"));
                    wanted.is_none_or(|wanted| id == format!("<{wanted}>"))
                });
                let found: Vec<_> = found.map(|draft| state.draft(draft)).collect();
                (200, json!({ "drafts": found }))
            }
            path if path.starts_with("/drafts/") => {
                let id = path.trim_start_matches("/drafts/");
                let Some(draft) = state.drafts.iter().find(|draft| draft.0 == id) else {
                    return error(404, "notFound");
                };
                match query["format"].as_str() {
                    "minimal" => (200, state.draft(draft)),
                    _ => {
                        let mut message = state.messages.iter().find(|it| it["id"] == *draft.1);
                        let mut message = message.take().unwrap().clone();
                        hide_files(&mut message, 0);
                        (200, json!({ "id": id, "message": message }))
                    }
                }
            }
            "/messages" => {
                let q = query.get("q").map_or("", |q| q.as_str());
                if state.lists_fail {
                    return error(400, "failedPrecondition");
                }
                let lists = ["in:inbox", "-in:chats", "before:"];
                if !q.is_empty() && !lists.iter().any(|start| q.starts_with(start)) {
                    state.searches.push(query["q"].clone());
                    if state.searches_limited > 0 {
                        state.searches_limited -= 1;
                        return error(403, "rateLimitExceeded");
                    }
                    return search(&state.messages, &query["q"], number("maxResults").unwrap());
                }
                // Pages of 100 at most, to exercise paging.
                let limit = number("maxResults").unwrap().min(100);
                let from = number("pageToken").unwrap_or(0);
                let (q, before) = match q.split_once("before:") {
                    Some((q, seconds)) => (q.trim(), seconds.parse::<i64>().unwrap() * 1000),
                    None => (q, i64::MAX),
                };
                let label = query.get("labelIds");
                let date = |message: &Value| -> i64 {
                    message["internalDate"].as_str().unwrap().parse().unwrap()
                };
                // Gmail leaves these out unless it is told not to.
                let out =
                    |message: &Value| has_label(message, "SPAM") || has_label(message, "TRASH");
                let mut inbox: Vec<_> = state
                    .messages
                    .iter()
                    .filter(|message| date(message) < before)
                    .filter(|message| query.contains_key("includeSpamTrash") || !out(message))
                    .filter(|message| label.is_none_or(|label| has_label(message, label)))
                    .filter(|message| {
                        !q.starts_with("in:inbox")
                            || has_label(message, "INBOX") && in_tab(message, q)
                    })
                    .collect();
                inbox.reverse();
                inbox.sort_by_key(|message| -date(message));
                let inbox: Vec<_> = inbox
                    .into_iter()
                    .map(|message| json!({ "id": message["id"] }))
                    .collect();
                let page: Vec<_> = inbox.iter().skip(from).take(limit).collect();
                if page.is_empty() {
                    // Gmail does this when none of the requested fields has a value.
                    return (204, Value::Null);
                }
                let mut answer = json!({ "messages": page });
                if from + limit < inbox.len() {
                    answer["nextPageToken"] = (from + limit).to_string().into();
                }
                (200, answer)
            }
            "/history" => {
                let since = number("startHistoryId").unwrap();
                if since < state.oldest_history {
                    return error(404, "notFound");
                }
                (
                    200,
                    json!({ "history": state.history[since..], "historyId": state.history.len().to_string() }),
                )
            }
            path if path.starts_with("/threads/") => {
                let id = path.trim_start_matches("/threads/");
                let messages = state.messages.iter();
                let found: Vec<_> = messages
                    .filter(|message| message["threadId"] == id)
                    .map(|message| without_content(message, query))
                    .collect();
                match found.is_empty() {
                    true => error(404, "notFound"),
                    false => (200, json!({ "messages": found })),
                }
            }
            path if path.contains("/attachments/") => {
                let (message, id) = path.split_once("/attachments/").unwrap();
                let message = message.trim_start_matches("/messages/");
                let (part, round) = id.split_once('_').unwrap();
                let mut messages = state.messages.iter();
                let found = messages.find(|it| it["id"] == message);
                let found = found.and_then(|it| {
                    let parts = it["payload"]["parts"].as_array()?;
                    parts.iter().find(|it| it["partId"] == part)
                });
                match found {
                    Some(part) if round.parse::<usize>().unwrap() >= state.oldest_round => {
                        (200, json!({ "data": part["body"]["file"] }))
                    }
                    _ => error(404, "notFound"),
                }
            }
            path => match path.strip_prefix("/messages/").and_then(|id| {
                state
                    .messages
                    .iter()
                    .find(|message| message["id"] == id)
                    .cloned()
            }) {
                Some(mut message) => {
                    if query
                        .get("format")
                        .is_some_and(|format| format == "metadata")
                    {
                        message = without_content(&message, query);
                    } else if query.contains_key("fields") {
                        message["payload"]["headers"] = json!([]);
                        state.round += 1;
                        hide_files(&mut message, state.round);
                    }
                    (200, message)
                }
                None => error(404, "notFound"),
            },
        }
    }
}

fn error(status: u16, reason: &str) -> (u16, Value) {
    let errors = json!([{ "reason": reason }]);
    let error = json!({ "message": reason, "errors": errors });
    (status, json!({ "error": error }))
}

pub fn header(message: &Value, name: &str) -> String {
    let headers = message["payload"]["headers"]
        .as_array()
        .into_iter()
        .flatten();
    let is_it = |it: &&Value| it["name"].as_str().unwrap().eq_ignore_ascii_case(name);
    let found = headers.clone().find(is_it);
    found.map_or(String::new(), |it| it["value"].as_str().unwrap().into())
}

/// Finds plain words in the subject, the sender and the start of the text, in all places.
fn search(messages: &[Value], words: &str, limit: usize) -> (u16, Value) {
    let matches = |message: &&Value| {
        if let Some(id) = words.strip_prefix("rfc822msgid:") {
            return header(message, "Message-ID") == format!("<{id}>");
        }
        if let Some(after) = words.strip_prefix("in:sent after:") {
            let after: i64 = after.parse().unwrap();
            let date: i64 = message["internalDate"].as_str().unwrap().parse().unwrap();
            let labels = message["labelIds"].as_array().unwrap();
            return labels.contains(&"SENT".into()) && date / 1000 >= after;
        }
        let text = message["snippet"].to_string() + &message["payload"]["headers"].to_string();
        let text = text.to_lowercase();
        words
            .to_lowercase()
            .split(' ')
            .all(|word| text.contains(word))
    };
    let mut found: Vec<_> = messages.iter().filter(matches).collect();
    found.sort_by_key(|message| {
        let date: i64 = message["internalDate"].as_str().unwrap().parse().unwrap();
        -date
    });
    let page: Vec<_> = found
        .iter()
        .take(limit)
        .map(|message| json!({ "id": message["id"], "threadId": message["threadId"] }))
        .collect();
    let mut answer = json!({ "messages": page });
    if found.len() > limit {
        answer["nextPageToken"] = "more".into();
    }
    (200, answer)
}

/// What Gmail sends for `format=metadata`.
fn without_content(message: &Value, query: &HashMap<String, String>) -> Value {
    let mut message = message.clone();
    message["payload"]["parts"] = json!([]);
    let headers = message["payload"]["headers"].as_array_mut().unwrap();
    let wanted = query.get("metadataHeaders").map_or("", String::as_str);
    headers.retain(|header| {
        let name = header["name"].as_str().unwrap();
        wanted.split(' ').any(|it| it.eq_ignore_ascii_case(name))
    });
    message
}

/// What is there several times is put together with spaces.
fn pairs(text: &str) -> HashMap<String, String> {
    let mut found: HashMap<String, String> = HashMap::new();
    for (name, value) in url::form_urlencoded::parse(text.as_bytes()) {
        let all = found.entry(name.into()).or_default();
        if !all.is_empty() {
            all.push(' ');
        }
        *all += &value;
    }
    found
}

/// Has a message say how to unsubscribe, like a list that follows the rules for one click.
pub fn from_list(message: &mut Value, ways: &str, one_click: bool) {
    let headers = message["payload"]["headers"].as_array_mut().unwrap();
    let mut add = |name: &str, value: &str| headers.push(json!({ "name": name, "value": value }));
    add(
        "Authentication-Results",
        "mx.google.com; dkim=pass header.i=@list.example header.s=k1 header.b=\"AbCd/efg\"; spf=pass",
    );
    add(
        "DKIM-Signature",
        "v=1; d=list.example; s=k1; h=From:List-Unsubscribe:List-Unsubscribe-Post; b=AbCd/efghIJK==",
    );
    add("List-Unsubscribe", ways);
    if one_click {
        add("List-Unsubscribe-Post", "List-Unsubscribe=One-Click");
    }
}

/// Gives an id in place of each attached file.
fn hide_files(message: &mut Value, round: usize) {
    for part in message["payload"]["parts"].as_array_mut().unwrap() {
        let id = format!("{}_{round}", part["partId"].as_str().unwrap());
        let body = part["body"].as_object_mut().unwrap();
        if body.remove("file").is_some() {
            body.insert("attachmentId".into(), id.into());
        }
    }
}

/// Attaches a file. With an id, the HTML can show it.
pub fn attach(message: &mut Value, name: &str, kind: &str, id: Option<&str>, bytes: &[u8]) {
    let parts = message["payload"]["parts"].as_array_mut().unwrap();
    let headers = id.map(|id| json!({ "name": "Content-ID", "value": format!("<{id}>") }));
    parts.push(json!({
        "partId": parts.len().to_string(), "mimeType": kind, "filename": name,
        "headers": Vec::from_iter(headers),
        "body": { "size": bytes.len(), "file": BASE64_URL_SAFE.encode(bytes) },
    }));
}

/// Like Gmail, puts mail in its primary tab for reasons that the labels do not show.
fn in_tab(message: &Value, search: &str) -> bool {
    let either = "in:inbox {category:social category:forums} -category:primary";
    if search == either {
        let parts = ["social", "forums"];
        let search = |tab| format!("in:inbox category:{tab} -category:primary");
        return parts.iter().any(|tab| in_tab(message, &search(tab)));
    }
    let search = search.strip_prefix("in:inbox category:").unwrap();
    let tab = search.trim_end_matches(" -category:primary");
    let labeled = |tab: &str| has_label(message, &format!("CATEGORY_{}", tab.to_uppercase()));
    let primary =
        message["primary"] == true || !["updates", "promotions", "social"].into_iter().any(labeled);
    match tab {
        "primary" => primary,
        tab => labeled(tab) && !(primary && search != tab),
    }
}

fn has_label(message: &Value, label: &str) -> bool {
    message["labelIds"]
        .as_array()
        .unwrap()
        .iter()
        .any(|id| id == label)
}

impl State {
    fn draft(&self, (id, message): &(String, String)) -> Value {
        let mut messages = self.messages.iter();
        let thread = messages.find(|it| it["id"] == **message);
        let thread = thread.map(|it| it["threadId"].clone());
        json!({ "id": id, "message": { "id": message, "threadId": thread } })
    }

    fn make_id(&mut self, kind: &str) -> String {
        self.made += 1;
        format!("{kind}{}", self.made)
    }

    /// Takes what is uploaded: a part about the message, and the message.
    pub fn save_draft(&mut self, id: Option<&str>, body: &[u8]) -> (u16, Value) {
        if self.read_only {
            return error(403, "insufficientPermissions");
        }
        let text = String::from_utf8_lossy(body);
        if self
            .broken_draft
            .as_ref()
            .is_some_and(|it| text.contains(it))
        {
            return error(500, "backendError");
        }
        let border = text.lines().next().unwrap().to_owned();
        let start = format!("{border}\r\n");
        let mut parts = text.split(&start).skip(1);
        let about = parts.next().unwrap().split_once("\r\n\r\n").unwrap().1;
        let about: Value = serde_json::from_str(about.trim()).unwrap();
        let raw = parts.next().unwrap().split_once("\r\n\r\n").unwrap().1;
        let raw = raw.split(&format!("\r\n{border}--")).next().unwrap();
        let thread = about["message"]["threadId"].as_str();
        if thread.is_some_and(|id| !self.messages.iter().any(|it| it["threadId"] == id)) {
            return error(404, "notFound");
        }
        self.put_draft(id, thread, raw)
    }

    /// The same for one that is written elsewhere.
    pub fn put_draft(&mut self, id: Option<&str>, thread: Option<&str>, raw: &str) -> (u16, Value) {
        let place = id.map(|id| self.drafts.iter().position(|draft| draft.0 == id));
        if place == Some(None) {
            return error(404, "notFound");
        }
        let message = self.make_id("w");
        let thread = thread.unwrap_or(&message).to_owned();
        self.add(parse(&message, &thread, "DRAFT", raw));
        self.raw.insert(message.clone(), raw.into());
        let draft = match place.flatten() {
            Some(place) => {
                let old = std::mem::replace(&mut self.drafts[place].1, message);
                self.delete(&old);
                self.drafts[place].clone()
            }
            None => {
                let draft = (self.make_id("d"), message);
                self.drafts.push(draft.clone());
                draft
            }
        };
        (200, self.draft(&draft))
    }

    pub fn delete_draft(&mut self, id: &str) -> (u16, Value) {
        let Some(place) = self.drafts.iter().position(|draft| draft.0 == id) else {
            return error(404, "notFound");
        };
        let (_, message) = self.drafts.remove(place);
        self.delete(&message);
        (200, json!({}))
    }

    /// Like at Gmail, the draft is gone after this, so the same request cannot send it again.
    pub fn send_draft(&mut self, id: &str) -> (u16, Value) {
        let Some(place) = self.drafts.iter().position(|draft| draft.0 == id) else {
            return error(404, "notFound");
        };
        let (_, message) = self.drafts.remove(place);
        let draft = self.messages.iter().find(|it| it["id"] == message);
        let thread = draft.unwrap()["threadId"].as_str().unwrap().to_owned();
        self.delete(&message);
        let raw = self.raw.remove(&message).unwrap();
        let sent = self.make_id("w");
        // Nobody else sees who got a hidden copy.
        let text = String::from_utf8(raw.clone()).unwrap();
        self.add(parse(&sent, &thread, "SENT", &text));
        self.outgoing.push(raw);
        (
            200,
            json!({ "id": sent, "threadId": thread, "labelIds": ["SENT"] }),
        )
    }

    fn rename_last(&mut self) {
        let message = self.messages.last_mut().unwrap();
        let headers = message["payload"]["headers"].as_array_mut().unwrap();
        let is_id = |it: &&mut Value| {
            let name = it["name"].as_str().unwrap();
            name.eq_ignore_ascii_case("Message-ID")
        };
        headers.iter_mut().find(is_id).unwrap()["value"] = "<other@phone.example>".into();
    }

    pub fn add(&mut self, message: Value) {
        self.history
            .push(json!({ "messagesAdded": [{ "message": { "id": message["id"] } }] }));
        self.messages.push(message);
    }

    pub fn delete(&mut self, id: &str) {
        self.messages.retain(|message| message["id"] != id);
        self.history
            .push(json!({ "messagesDeleted": [{ "message": { "id": id } }] }));
    }

    /// Everything that posts to the mailbox. Like Gmail, does what is asked again without a fuss.
    fn change(&mut self, path: &str, body: &str) -> (u16, Value) {
        if self.read_only {
            return error(403, "insufficientPermissions");
        }
        if self.rate_limited > 0 {
            self.rate_limited -= 1;
            return error(403, "rateLimitExceeded");
        }
        let path = path.strip_prefix("/me").unwrap();
        self.changes
            .push(format!("{path} {body}").trim_end().into());
        let body: Value = serde_json::from_str(body).unwrap_or_default();
        let list = |name: &str| -> Vec<String> {
            let list = body[name].as_array().cloned().unwrap_or_default();
            let list = list.iter().map(|id| id.as_str().unwrap().to_owned());
            list.collect()
        };
        if path == "/labels" {
            let name = body["name"].as_str().unwrap().to_owned();
            if self.labels.iter().any(|(_, other)| *other == name) {
                return error(409, "aborted");
            }
            if name == "Inbox" {
                return error(400, "invalidArgument");
            }
            let id = format!("Label_{}", self.labels.len() + 1);
            self.labels.push((id.clone(), name.clone()));
            return (200, json!({ "id": id, "name": name }));
        }
        let mut path = path.trim_start_matches('/').split('/');
        let (kind, id, verb) = (path.next(), path.next().unwrap(), path.next());
        let (ids, verb) = match verb {
            None => (list("ids"), "modify"),
            Some(verb) => {
                let field = if kind == Some("threads") {
                    "threadId"
                } else {
                    "id"
                };
                let found = self.messages.iter().filter(|message| message[field] == id);
                let ids: Vec<_> = found
                    .map(|message| message["id"].as_str().unwrap().to_owned())
                    .collect();
                if ids.is_empty() {
                    return error(404, "notFound");
                }
                (ids, verb)
            }
        };
        let (add, remove) = match verb {
            "trash" => (vec!["TRASH".into()], vec!["INBOX".into()]),
            "untrash" => (vec![], vec!["TRASH".into()]),
            _ => (list("addLabelIds"), list("removeLabelIds")),
        };
        for label in add.iter().chain(&remove).filter(|id| id.contains('_')) {
            if !self.labels.iter().any(|(id, _)| id == label) {
                return error(400, "invalidArgument");
            }
        }
        for id in ids {
            let mut labels = self.labels_of(&id);
            labels.retain(|label| !remove.contains(label));
            let new = add.iter().filter(|label| !labels.contains(label));
            let new: Vec<_> = new.cloned().collect();
            labels.extend(new);
            if labels != self.labels_of(&id) {
                let labels: Vec<_> = labels.iter().map(String::as_str).collect();
                self.relabel(&id, &labels);
            }
        }
        (200, json!({}))
    }

    pub fn labels_of(&self, id: &str) -> Vec<String> {
        let mut messages = self.messages.iter();
        let message = messages.find(|message| message["id"] == id);
        let labels = message.map(|message| message["labelIds"].as_array().unwrap());
        let labels = labels.into_iter().flatten();
        labels.map(|id| id.as_str().unwrap().to_owned()).collect()
    }

    pub fn relabel(&mut self, id: &str, labels: &[&str]) {
        let message = self
            .messages
            .iter_mut()
            .find(|message| message["id"] == id)
            .unwrap();
        let before = std::mem::replace(&mut message["labelIds"], json!(labels));
        let after = message["labelIds"].clone();
        let missing_in = |all: &Value, other: &Value| -> Vec<Value> {
            let other = other.as_array().unwrap();
            let all = all.as_array().unwrap().iter();
            all.filter(|label| !other.contains(label))
                .cloned()
                .collect()
        };
        let change = |labels| json!([{ "message": { "id": id }, "labelIds": labels }]);
        self.history.push(json!({
            "labelsRemoved": change(missing_in(&before, &after)),
            "labelsAdded": change(missing_in(&after, &before)),
        }));
    }
}

/// Reads a message the way that Gmail does, as far as Lens writes them.
pub fn parse(id: &str, thread: &str, label: &str, raw: &str) -> Value {
    fn split(raw: &str) -> (Vec<(String, String)>, &str) {
        let (head, body) = raw.split_once("\r\n\r\n").expect("a message has headers");
        let head = head.replace("\r\n ", " ");
        let headers = head.split("\r\n").map(|line| {
            let (name, value) = line.split_once(": ").expect("a header has a name");
            (name.to_owned(), words(value))
        });
        (headers.collect(), body)
    }
    /// The form of RFC 2047.
    fn words(value: &str) -> String {
        let value = value.replace("?= =?utf-8?B?", "?==?utf-8?B?");
        let mut parts = value.split("=?utf-8?B?");
        let mut text = parts.next().unwrap().to_owned();
        for part in parts {
            let (code, rest) = part.split_once("?=").unwrap();
            text += &String::from_utf8(BASE64_STANDARD.decode(code).unwrap()).unwrap();
            text += rest;
        }
        text
    }
    fn part(raw: &str, id: &str) -> Value {
        let (headers, body) = split(raw);
        let of = |name: &str| {
            let mut headers = headers.iter();
            headers
                .find(|it| it.0 == name)
                .map_or_default(|it| it.1.clone())
        };
        let bytes = match of("Content-Transfer-Encoding").as_str() {
            "base64" => BASE64_STANDARD.decode(body.replace("\r\n", "")).unwrap(),
            _ => {
                let body = body
                    .replace("=\r\n", "")
                    .replace('%', "%25")
                    .replace('=', "%");
                percent(&body)
            }
        };
        let place = of("Content-Disposition");
        let name = match place.split_once("filename*=UTF-8''") {
            Some((_, name)) => String::from_utf8(percent(name)).unwrap(),
            None => place.split('"').nth(1).unwrap_or_default().into(),
        };
        let field = if name.is_empty() { "data" } else { "file" };
        let kind = of("Content-Type").split(';').next().unwrap().to_owned();
        json!({
            "partId": id, "mimeType": kind, "filename": name,
            "body": { "size": bytes.len(), field: BASE64_URL_SAFE.encode(bytes) },
        })
    }
    fn percent(text: &str) -> Vec<u8> {
        let mut bytes = vec![];
        let mut rest = text.as_bytes();
        while let Some((&first, after)) = rest.split_first() {
            if first == b'%' {
                let code = std::str::from_utf8(&after[..2]).unwrap();
                bytes.push(u8::from_str_radix(code, 16).unwrap());
                rest = &after[2..];
            } else {
                bytes.push(first);
                rest = after;
            }
        }
        bytes
    }
    let (headers, body) = split(raw);
    let kind = headers.iter().find(|it| it.0 == "Content-Type").unwrap();
    let mut parts = vec![];
    if let Some((_, border)) = kind.1.split_once("boundary=") {
        let border = border.trim_matches('"');
        let body = body.split(&format!("--{border}--")).next().unwrap();
        for (ix, piece) in body.split(&format!("--{border}\r\n")).skip(1).enumerate() {
            parts.push(part(piece.strip_suffix("\r\n").unwrap(), &ix.to_string()));
        }
    } else {
        parts.push(part(raw, "0"));
    }
    let headers: Vec<_> = headers
        .iter()
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    json!({
        "id": id, "threadId": thread, "labelIds": [label],
        "internalDate": now.as_millis().to_string(), "snippet": "",
        "payload": {
            "mimeType": "multipart/mixed", "filename": "", "headers": headers, "body": {},
            "parts": parts,
        },
    })
}

/// `date` is in milliseconds since 1970.
pub fn message(
    id: &str,
    date: i64,
    from: &str,
    subject: &str,
    labels: &[&str],
    html: Option<&str>,
    text: &str,
) -> Value {
    let part = |id: &str, kind: &str, content: &str| json!({ "partId": id, "mimeType": kind, "filename": "", "body": { "data": BASE64_URL_SAFE.encode(content) } });
    let mut parts = vec![part("0", "text/plain", text)];
    parts.extend(html.map(|html| part("1", "text/html", html)));
    parts.push(json!({
        "partId": parts.len().to_string(), "mimeType": "text/html", "filename": "report.html",
        "body": { "size": 1_258_291, "data": BASE64_URL_SAFE.encode("ATTACHMENT") },
    }));
    json!({
        "id": id, "threadId": id, "labelIds": labels, "internalDate": date.to_string(),
        "snippet": text.replace('&', "&amp;").replace('\'', "&#39;").replace('\n', " "),
        "payload": {
            "mimeType": "multipart/mixed", "filename": "",
            "headers": [{ "name": "From", "value": from }, { "name": "subject", "value": subject },
                { "name": "To", "value": "Me <me@personal.example>, \"Shah, Bo\" <bo@x.example>" }],
            "body": {}, "parts": parts,
        },
    })
}
