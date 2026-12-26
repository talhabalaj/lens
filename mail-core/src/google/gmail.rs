//! The few Gmail REST calls that the app needs, with token refresh and retries.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use ureq::Agent;

use crate::{
    Error, Hold as _, Result,
    changes::Delivery,
    compose::{self, Draft, DraftFile, Headers, Kind, Sender},
    message::{Content, Message, Resource, Source, decode_bytes, sources},
    oauth::{Client, Login, USE_MAIL},
    quota::{self, Meter},
};

const ATTEMPTS: u32 = 6;
/// A dead network should be reported, not waited out.
const NETWORK_ATTEMPTS: u32 = 2;
/// Gmail takes in mail up to 50 MB, which includes the third that attachments grow by on the way.
const MAX_RESPONSE: u64 = 64 * 1024 * 1024;

/// Made once in the user's Cloud project, with the Pub/Sub API enabled:
///
/// ```text
/// gcloud pubsub topics create gmail-inbox
/// gcloud pubsub topics add-iam-policy-binding gmail-inbox --role=roles/pubsub.publisher \
///     --member=serviceAccount:gmail-api-push@system.gserviceaccount.com
/// gcloud pubsub subscriptions create quillbox-mac --topic=gmail-inbox \
///     --ack-deadline=10 --message-retention-duration=10m --expiration-period=never
/// ```
const TOPIC: &str = "gmail-inbox";
const SUBSCRIPTION: &str = "quillbox-mac";

#[derive(Clone)]
pub struct Endpoints {
    pub auth: String,
    pub token: String,
    pub revoke: String,
    pub api: String,
    /// Takes whole messages.
    pub upload: String,
    /// Takes many API calls in one request.
    pub batch: String,
    pub pubsub: String,
}

impl Endpoints {
    pub fn google() -> Self {
        Self {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            api: "https://gmail.googleapis.com/gmail/v1/users/me".into(),
            upload: "https://gmail.googleapis.com/upload/gmail/v1/users/me".into(),
            batch: "https://gmail.googleapis.com/batch/gmail/v1".into(),
            pubsub: "https://pubsub.googleapis.com/v1".into(),
        }
    }

    /// A fake Gmail, for tests.
    pub fn at(origin: &str) -> Self {
        Self {
            auth: format!("{origin}/auth"),
            token: format!("{origin}/token"),
            revoke: format!("{origin}/revoke"),
            api: format!("{origin}/me"),
            upload: format!("{origin}/upload/me"),
            batch: format!("{origin}/batch"),
            pubsub: format!("{origin}/pubsub"),
        }
    }
}

/// Limits silence, not the total time: on a slow line a download may take minutes.
pub fn agent() -> Agent {
    Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(45)))
        .timeout_per_write(Some(Duration::from_secs(45)))
        // A new connection costs several round trips, so keep them between syncs.
        .max_idle_age(Duration::from_secs(240))
        // Google only compresses for clients that say so here too.
        .user_agent("lens-mail (gzip)")
        .http_status_as_error(false)
        .build()
        .into()
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

fn token_request(agent: &Agent, url: &str, form: &[(&str, &str)]) -> Result<TokenAnswer> {
    let mut response = agent
        .post(url)
        .send_form(form.iter().copied())
        .map_err(|error| Error::Network(error.to_string()))?;
    let status = response.status().as_u16();
    let answer = response
        .body_mut()
        .read_json::<TokenAnswer>()
        .map_err(|error| Error::Gmail {
            status,
            message: error.to_string(),
        })?;
    match answer.error.as_deref() {
        None => Ok(answer),
        Some("invalid_grant") => Err(Error::SignedOut),
        Some(error) => Err(Error::Gmail {
            status,
            message: answer.error_description.clone().unwrap_or(error.into()),
        }),
    }
}

/// Trades the browser's code for a refresh token.
pub fn finish_login(
    agent: &Agent,
    endpoints: &Endpoints,
    client: &Client,
    login: &Login,
    code: &str,
) -> Result<String> {
    let answer = token_request(
        agent,
        &endpoints.token,
        &[
            ("client_id", &client.client_id),
            ("client_secret", &client.client_secret),
            ("code", code),
            ("code_verifier", &login.verifier),
            ("grant_type", "authorization_code"),
            ("redirect_uri", &login.redirect),
        ],
    )?;
    // Google lets people untick a permission and still finish signing in.
    if !answer
        .scope
        .is_some_and(|scopes| scopes.split(' ').any(|scope| scope == USE_MAIL))
    {
        return Err(Error::Other(
            "Lens needs permission to use your email. Sign in again and leave it ticked.".into(),
        ));
    }
    answer
        .refresh_token
        .ok_or_else(|| Error::Other("Google did not return a lasting login".into()))
}

pub fn revoke(agent: &Agent, endpoints: &Endpoints, refresh_token: &str) {
    let _ = agent
        .post(&endpoints.revoke)
        .send_form([("token", refresh_token)]);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub email_address: String,
    pub history_id: String,
}

#[derive(Deserialize)]
pub struct MessageRef {
    pub id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    #[serde(default)]
    pub messages: Vec<MessageRef>,
    pub next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    #[serde(default)]
    pub history: Vec<History>,
    pub next_page_token: Option<String>,
    pub history_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    #[serde(default)]
    pub messages_added: Vec<Change>,
    #[serde(default)]
    pub messages_deleted: Vec<Change>,
    #[serde(default)]
    pub labels_added: Vec<Change>,
    #[serde(default)]
    pub labels_removed: Vec<Change>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub message: MessageRef,
    /// The labels that were added or removed.
    #[serde(default)]
    pub label_ids: Vec<String>,
}

#[derive(Deserialize)]
pub struct Label {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

/// A draft and the message in it. Each change makes another message, but the draft stays the same.
#[derive(Deserialize)]
pub struct GmailDraft {
    pub id: String,
    pub message: Sent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    pub id: String,
    #[serde(default)]
    pub thread_id: String,
}

struct Access {
    token: String,
    until: Instant,
}

/// What to ask for to show a message in the list.
const SUMMARY: &str = "format=metadata&metadataHeaders=From&metadataHeaders=Subject\
     &metadataHeaders=To&metadataHeaders=Cc&metadataHeaders=Bcc&metadataHeaders=Reply-To\
     &metadataHeaders=Message-ID&metadataHeaders=References&metadataHeaders=In-Reply-To\
     &metadataHeaders=X-Google-Original-Message-ID";
const SUMMARY_FIELDS: &str = "id,threadId,labelIds,snippet,internalDate,payload/headers";

/// A signed-in connection. Shared between the threads that download messages.
pub struct Gmail {
    agent: Agent,
    endpoints: Endpoints,
    client: Client,
    refresh_token: String,
    access: Arc<Mutex<Option<Access>>>,
    /// The first wait after an error; doubles each time.
    backoff: Duration,
    /// Shared by everyone with this login.
    moment: Arc<AtomicUsize>,
    /// What everyone with this login asked for lately.
    pub(crate) meter: Arc<Meter>,
    /// The most tries for one request.
    patience: u32,
}

impl Gmail {
    pub fn new(
        agent: Agent,
        endpoints: Endpoints,
        client: Client,
        refresh_token: String,
        backoff: Duration,
    ) -> Self {
        Self {
            agent,
            endpoints,
            client,
            refresh_token,
            access: Default::default(),
            backoff,
            moment: Arc::default(),
            // A minute, unless this is a test.
            meter: Arc::new(Meter::new(backoff * 60)),
            patience: ATTEMPTS,
        }
    }

    /// The same login, for someone who waits for an answer and may soon want another one.
    pub fn impatient(&self) -> Self {
        Self {
            agent: self.agent.clone(),
            endpoints: self.endpoints.clone(),
            client: self.client.clone(),
            refresh_token: self.refresh_token.clone(),
            access: self.access.clone(),
            backoff: self.backoff,
            moment: self.moment.clone(),
            meter: self.meter.clone(),
            patience: 2,
        }
    }

    fn access_token(&self) -> Result<String> {
        // Held during the request, so that parallel downloads refresh only once.
        let mut access = self.access.hold();
        if let Some(access) = access
            .as_ref()
            .filter(|access| access.until > Instant::now())
        {
            return Ok(access.token.clone());
        }
        let answer = token_request(
            &self.agent,
            &self.endpoints.token,
            &[
                ("client_id", &self.client.client_id),
                ("client_secret", &self.client.client_secret),
                ("refresh_token", &self.refresh_token),
                ("grant_type", "refresh_token"),
            ],
        )?;
        let token = answer.access_token.ok_or(Error::SignedOut)?;
        let lifetime = answer.expires_in.unwrap_or(3600).saturating_sub(60);
        *access = Some(Access {
            token: token.clone(),
            until: Instant::now() + Duration::from_secs(lifetime),
        });
        Ok(token)
    }

    /// Repeats a request while that may help.
    fn retry<T>(&self, mut request: impl FnMut() -> Result<T>) -> Result<T> {
        let mut refreshed = false;
        let mut attempt = 0;
        loop {
            let error = match request() {
                Err(Error::Gmail { status: 401, .. }) if !refreshed => {
                    refreshed = true;
                    *self.access.hold() = None;
                    continue;
                }
                Err(error) => error,
                done => return done,
            };
            attempt += 1;
            if attempt >= attempts(&error).min(self.patience) {
                return Err(error);
            }
            std::thread::sleep(self.backoff * 2u32.pow(attempt - 1));
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        self.retry(|| {
            let token = self.access_token()?;
            let format = query.iter().find(|(name, _)| *name == "format");
            let format = format.map_or(String::new(), |(_, value)| format!("format={value}"));
            self.meter.note(quota::cost(path, &format));
            let response = self
                .agent
                .get(format!("{}{path}", self.endpoints.api))
                .query_pairs(query.iter().copied())
                .header("Authorization", format!("Bearer {token}"))
                .call();
            json(&read(response)?)
        })
    }

    fn post<T: DeserializeOwned>(&self, url: &str, body: &Value) -> Result<T> {
        let token = self.access_token()?;
        let response = self
            .agent
            .post(url)
            .header("Authorization", format!("Bearer {token}"))
            .send_json(body);
        json(&read(response)?)
    }

    /// Gets many messages or threads in one round trip, leaving out those that no longer exist.
    fn batch<T: DeserializeOwned>(
        &self,
        kind: &str,
        ids: &[String],
        query: &str,
    ) -> Result<Vec<T>> {
        let mut found = vec![];
        let mut left = ids.to_vec();
        self.retry(|| {
            let mut refused = None;
            for (id, answer) in self.try_batch(kind, &left, query)? {
                match answer {
                    Err(Error::Gmail { status: 404, .. }) => {}
                    Ok(resource) => found.push(resource),
                    // Usually a rate limit, which hits only part of a batch.
                    Err(error) => {
                        refused = Some(error);
                        continue;
                    }
                }
                left.retain(|other| *other != id);
            }
            match refused {
                Some(error) => Err(error),
                None if left.is_empty() => Ok(()),
                None => Err(Error::Network("Gmail skipped part of a batch".into())),
            }
        })?;
        Ok(found)
    }

    fn try_batch<T: DeserializeOwned>(
        &self,
        kind: &str,
        ids: &[String],
        query: &str,
    ) -> Result<Vec<(String, Result<T>)>> {
        const BOUNDARY: &str = "mail-client-batch";
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let api = url::Url::parse(&self.endpoints.api)
            .map_err(|error| Error::Other(error.to_string()))?;
        let mut body = String::new();
        for (ix, id) in ids.iter().enumerate() {
            body += &format!(
                "--{BOUNDARY}\r\nContent-Type: application/http\r\nContent-ID: <{ix}>\r\n\r\n\
                 GET {}/{kind}/{id}?{query}\r\n\r\n",
                api.path()
            );
        }
        body += &format!("--{BOUNDARY}--\r\n");
        let token = self.access_token()?;
        let cost = quota::cost(&format!("{kind}/id"), query);
        self.meter.note(quota::units(cost, ids.len()));
        let response = self
            .agent
            .post(&self.endpoints.batch)
            .header("Authorization", format!("Bearer {token}"))
            .content_type(format!("multipart/mixed; boundary={BOUNDARY}"))
            .send(body);
        let answer = read(response)?;
        if answer.status != 200 {
            return Err(answer.error());
        }
        let parts = split_batch(&answer).ok_or_else(|| Error::Gmail {
            status: 200,
            message: "unexpected batch answer".into(),
        })?;
        Ok(parts
            .into_iter()
            .filter_map(|(ix, answer)| Some((ids.get(ix)?.clone(), json(&answer))))
            .collect())
    }

    pub fn profile(&self) -> Result<Profile> {
        self.get("/profile", &[])
    }

    pub fn labels(&self) -> Result<Vec<Label>> {
        #[derive(Deserialize)]
        struct Labels {
            #[serde(default)]
            labels: Vec<Label>,
        }
        Ok(self.get::<Labels>("/labels", &[])?.labels)
    }

    /// The mail in one of Gmail's inbox tabs, newest first. Asked for by search, because the
    /// labels do not tell: Gmail shows some mail labeled as updates in the primary tab.
    pub fn tab(&self, tab: &str, limit: usize, page: Option<&str>) -> Result<MessagePage> {
        let limit = limit.min(500).to_string();
        // Mail that is also in the primary tab counts for that one only.
        let search = match tab {
            "primary" => "in:inbox category:primary".into(),
            tab => format!("in:inbox category:{tab} -category:primary"),
        };
        let mut query = vec![
            ("q", search.as_str()),
            ("maxResults", limit.as_str()),
            ("fields", "messages/id,nextPageToken"),
        ];
        query.extend(page.map(|page| ("pageToken", page)));
        self.get("/messages", &query)
    }

    /// The messages in one place, newest first, 500 at a time. A label finds them faster than a
    /// search, and the search can also say from when on.
    pub fn list(
        &self,
        label: Option<&str>,
        search: &str,
        page: Option<&str>,
    ) -> Result<MessagePage> {
        let mut query = vec![
            ("maxResults", "500"),
            ("fields", "messages/id,nextPageToken"),
        ];
        query.extend(label.map(|label| ("labelIds", label)));
        if matches!(label, Some("SPAM" | "TRASH")) {
            query.push(("includeSpamTrash", "true"));
        }
        if !search.is_empty() {
            query.push(("q", search));
        }
        query.extend(page.map(|page| ("pageToken", page)));
        self.get("/messages", &query)
    }

    /// The newest messages that match, each with its conversation, and whether there are more.
    pub fn search(&self, query: &str, limit: usize) -> Result<(Vec<(String, String)>, bool)> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Match {
            id: String,
            thread_id: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            #[serde(default)]
            messages: Vec<Match>,
            next_page_token: Option<String>,
        }
        let limit = limit.to_string();
        let page: Page = self.get(
            "/messages",
            &[
                ("q", query),
                ("maxResults", &limit),
                ("fields", "messages(id,threadId),nextPageToken"),
            ],
        )?;
        let matches = page.messages.into_iter();
        Ok((
            matches.map(|it| (it.id, it.thread_id)).collect(),
            page.next_page_token.is_some(),
        ))
    }

    /// What the list shows, without the messages themselves.
    pub fn summaries(&self, ids: &[String]) -> Result<Vec<Message>> {
        let query = format!("{SUMMARY}&fields={SUMMARY_FIELDS}");
        let found: Vec<Resource> = self.batch("messages", ids, &query)?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    /// The same for every message in these threads, also the sent and the archived ones.
    pub fn threads(&self, ids: &[String]) -> Result<Vec<Message>> {
        #[derive(Deserialize)]
        struct Thread {
            #[serde(default)]
            messages: Vec<Resource>,
        }
        let query = format!("{SUMMARY}&fields=messages({SUMMARY_FIELDS})");
        let found: Vec<Thread> = self.batch("threads", ids, &query)?;
        let messages = found.into_iter().flat_map(|thread| thread.messages);
        Ok(messages.map(Into::into).collect())
    }

    /// Only these headers of one message, and its labels.
    pub(crate) fn headers(&self, message: &str, names: &[&str]) -> Result<Resource> {
        let mut query = vec![
            ("format", "metadata"),
            ("fields", "id,labelIds,payload/headers"),
        ];
        query.extend(names.iter().map(|name| ("metadataHeaders", *name)));
        self.get(&format!("/messages/{message}"), &query)
    }

    /// The text of messages. Leaves out the top headers, which are often larger than the
    /// text and hardly compress.
    pub fn contents(&self, ids: &[String]) -> Result<Vec<Content>> {
        let found: Vec<Resource> = self.batch(
            "messages",
            ids,
            "format=full&fields=id,payload(partId,mimeType,filename,body,parts)",
        )?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    /// How to get the files of a message, by the part they are.
    pub(crate) fn sources(&self, message: &str) -> Result<HashMap<String, Source>> {
        let query = [
            ("format", "full"),
            ("fields", "id,payload(partId,body,parts)"),
        ];
        let found: Resource = self.get(&format!("/messages/{message}"), &query)?;
        Ok(sources(found))
    }

    pub(crate) fn attachment(&self, message: &str, id: &str) -> Result<Vec<u8>> {
        #[derive(Deserialize)]
        struct Attachment {
            #[serde(default)]
            data: String,
        }
        let path = format!("/messages/{message}/attachments/{id}");
        let found: Attachment = self.get(&path, &[("fields", "data")])?;
        decode_bytes(&found.data).ok_or_else(|| Error::Other("Gmail sent a broken file".into()))
    }

    /// `None` if `since` is too old for Gmail to remember, which takes about a week.
    pub fn history(&self, since: &str, page: Option<&str>) -> Result<Option<HistoryPage>> {
        let mut query = vec![
            ("startHistoryId", since),
            ("maxResults", "500"),
            (
                "fields",
                "historyId,nextPageToken,history(messagesAdded/message/id,\
                 messagesDeleted/message/id,labelsAdded(message/id,labelIds),\
                 labelsRemoved(message/id,labelIds))",
            ),
        ];
        query.extend(page.map(|page| ("pageToken", page)));
        missing_as_none(self.get("/history", &query))
    }

    /// Makes one change. Sending it again changes nothing more.
    pub fn change(&self, delivery: &Delivery) -> Result<()> {
        let trash = |list: &[String]| list == ["TRASH"];
        let verb = match (trash(&delivery.add), trash(&delivery.remove)) {
            (true, _) => "trash",
            (_, true) => "untrash",
            _ => "modify",
        };
        let mut body = json!({ "addLabelIds": delivery.add, "removeLabelIds": delivery.remove });
        let labels = (verb == "modify").then_some(&body);
        match &*delivery.messages {
            [id] => self.send(&format!("/messages/{id}/{verb}"), labels)?,
            // Gmail lets both of its labels for this be set like any other, which is one request.
            ids => {
                body["ids"] = json!(ids);
                if verb == "trash" {
                    // The other request does this by itself.
                    body["removeLabelIds"] = json!(["INBOX"]);
                }
                self.send("/messages/batchModify", Some(&body))?;
            }
        }
        self.next_moment();
        Ok(())
    }

    /// Goes up with every change, to notice an answer that may be from before one.
    pub fn moment(&self) -> usize {
        self.moment.load(Ordering::SeqCst)
    }

    /// What was asked before this may be older than what is saved from now on.
    pub fn next_moment(&self) {
        self.moment.fetch_add(1, Ordering::SeqCst);
    }

    /// Posts something whose answer does not matter.
    fn send(&self, path: &str, body: Option<&Value>) -> Result<()> {
        let url = format!("{}{path}", self.endpoints.api);
        self.retry(|| {
            let token = self.access_token()?;
            self.meter.note(quota::cost(path, ""));
            let request = self
                .agent
                .post(&url)
                .header("Authorization", format!("Bearer {token}"));
            let response = match body {
                Some(body) => request.send_json(body),
                None => request.send_empty(),
            };
            match read(response)? {
                answer if (200..300).contains(&answer.status) => Ok(()),
                answer => Err(answer.error()),
            }
        })
    }

    /// Makes a request once, or twice if the login has to be renewed: then Gmail did not do it.
    /// Everything else is for the caller to think about.
    fn once<T>(&self, mut request: impl FnMut(&str) -> Result<T>) -> Result<T> {
        match request(&self.access_token()?) {
            Err(Error::Gmail { status: 401, .. }) => {
                *self.access.hold() = None;
                request(&self.access_token()?)
            }
            result => result,
        }
    }

    /// Makes or replaces a draft. Not repeated here, because that could make two of them.
    pub fn save_draft(
        &self,
        id: Option<&str>,
        thread: Option<&str>,
        message: &[u8],
    ) -> Result<GmailDraft> {
        // The message has its lines cut short, so it cannot contain this.
        let border = format!("lens={}", compose::random());
        let about = match thread {
            Some(thread) => json!({ "message": { "threadId": thread } }),
            None => json!({ "message": {} }),
        };
        let mut body = format!(
            "--{border}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{about}\r\n\
             --{border}\r\nContent-Type: message/rfc822\r\n\r\n"
        )
        .into_bytes();
        body.extend(message);
        body.extend(format!("\r\n--{border}--\r\n").into_bytes());
        let kind = format!("multipart/related; boundary=\"{border}\"");
        let upload = &self.endpoints.upload;
        self.once(|token| {
            let request = match id {
                Some(id) => self.agent.put(format!("{upload}/drafts/{id}")),
                None => self.agent.post(format!("{upload}/drafts")),
            };
            let request = request
                .query("uploadType", "multipart")
                .header("Authorization", format!("Bearer {token}"))
                .content_type(&kind);
            json(&read(request.send(&body[..]))?)
        })
    }

    /// Sends a draft, and deletes it by that. Never repeated here: an error may mean that it was
    /// sent.
    pub fn send_draft(&self, id: &str) -> Result<Sent> {
        let url = format!("{}/drafts/send", self.endpoints.api);
        self.once(|token| {
            self.meter.note(quota::cost("/drafts/send", ""));
            let request = self.agent.post(&url);
            let request = request.header("Authorization", format!("Bearer {token}"));
            json(&read(request.send_json(json!({ "id": id })))?)
        })
    }

    pub fn delete_draft(&self, id: &str) -> Result<()> {
        let url = format!("{}/drafts/{id}", self.endpoints.api);
        self.retry(|| {
            let token = self.access_token()?;
            let request = self.agent.delete(&url);
            let request = request.header("Authorization", format!("Bearer {token}"));
            match read(request.call())? {
                answer if (200..300).contains(&answer.status) || answer.status == 404 => Ok(()),
                answer => Err(answer.error()),
            }
        })
    }

    /// `None` if there is no such draft any more.
    pub fn draft(&self, id: &str) -> Result<Option<GmailDraft>> {
        let query = [("format", "minimal"), ("fields", "id,message(id,threadId)")];
        missing_as_none(self.get(&format!("/drafts/{id}"), &query))
    }

    /// The drafts in Gmail, and whether these are all.
    pub fn drafts(&self) -> Result<(Vec<GmailDraft>, bool)> {
        self.list_drafts(&[("maxResults", "100")])
    }

    fn list_drafts(&self, query: &[(&str, &str)]) -> Result<(Vec<GmailDraft>, bool)> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            #[serde(default)]
            drafts: Vec<GmailDraft>,
            next_page_token: Option<String>,
        }
        let page: Page = self.get("/drafts", query)?;
        Ok((page.drafts, page.next_page_token.is_none()))
    }

    /// The draft whose message has this `Message-ID`.
    pub fn find_draft(&self, message_id: &str) -> Result<Option<GmailDraft>> {
        let query = format!("rfc822msgid:{message_id}");
        Ok(self.list_drafts(&[("q", &query)])?.0.into_iter().next())
    }

    /// A draft that was written elsewhere: what it says, what it answers, whether it has more to
    /// it than text, and its `Message-ID`.
    pub fn whole_draft(&self, id: &str) -> Result<Option<(Draft, Headers, bool, String)>> {
        #[derive(Deserialize)]
        struct Whole {
            message: Resource,
        }
        let found = self.get(&format!("/drafts/{id}"), &[("format", "full")]);
        let Some(Whole { message }) = missing_as_none(found)? else {
            return Ok(None);
        };
        let header = |name: &str| message.header(name).to_owned();
        let headers = Headers {
            id: header("In-Reply-To"),
            references: header("References"),
            reply_to: String::new(),
        };
        let mut draft = Draft {
            kind: match headers.id.is_empty() {
                true => Kind::New,
                false => Kind::Reply,
            },
            to: header("To"),
            cc: header("Cc"),
            bcc: header("Bcc"),
            subject: header("Subject"),
            from: crate::message::parse_people(message.header("From"))
                .pop()
                .map(|person| person.address),
            ..Draft::default()
        };
        let message_id = header("Message-ID").trim_matches(['<', '>']).to_owned();
        let source = message.id.clone();
        draft.edited = message.internal_date();
        let content = Content::from(message);
        let formatted = content.html.as_deref().is_some_and(compose::has_formatting);
        draft.body = match (content.text, content.html) {
            (Some(text), _) if !text.trim().is_empty() => compose::clean(&text),
            (_, Some(html)) => compose::readable(&html, false),
            _ => String::new(),
        };
        draft.files = content
            .files
            .into_iter()
            .map(|file| DraftFile {
                id: 0,
                name: file.name,
                kind: file.kind,
                bytes: file.bytes,
                source: Some((source.clone(), file.part)),
            })
            .collect();
        Ok(Some((draft, headers, formatted, message_id)))
    }

    /// The addresses that mail can be sent from.
    pub fn senders(&self) -> Result<Vec<Sender>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SendAs {
            send_as_email: String,
            #[serde(default)]
            display_name: String,
            #[serde(default)]
            signature: String,
            #[serde(default)]
            is_default: bool,
            #[serde(default)]
            is_primary: bool,
            #[serde(default)]
            verification_status: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            #[serde(default)]
            send_as: Vec<SendAs>,
        }
        let page: Page = self.get("/settings/sendAs", &[])?;
        let usable = page.send_as.into_iter();
        let usable = usable.filter(|it| it.is_primary || it.verification_status != "pending");
        Ok(usable
            .map(|it| Sender {
                address: it.send_as_email,
                name: it.display_name,
                signature: compose::readable(&it.signature, true),
                usual: it.is_default,
            })
            .collect())
    }

    pub fn create_label(&self, name: &str) -> Result<Label> {
        let url = format!("{}/labels", self.endpoints.api);
        self.retry(|| self.post(&url, &json!({ "name": name })))
    }

    /// Asks Gmail to report inbox changes to the project's topic, for the next seven days.
    pub fn watch(&self) -> Result<()> {
        let topic = format!("projects/{}/topics/{TOPIC}", self.client.project_id);
        let body = json!({
            "topicName": topic, "labelIds": ["INBOX"], "labelFilterBehavior": "include",
        });
        let url = format!("{}/watch", self.endpoints.api);
        self.retry(|| self.post::<Value>(&url, &body))?;
        Ok(())
    }

    /// Waits until Gmail reports a change. `false` if Google ended the wait without one,
    /// which it does every 20 seconds or so.
    pub fn wait_for_change(&self) -> Result<bool> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Pulled {
            #[serde(default)]
            received_messages: Vec<Received>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Received {
            ack_id: String,
        }
        let subscription = format!(
            "{}/projects/{}/subscriptions/{SUBSCRIPTION}",
            self.endpoints.pubsub, self.client.project_id
        );
        let url = format!("{subscription}:pull");
        let body = json!({ "maxMessages": 100 });
        let pulled: Pulled = self.retry(|| self.post(&url, &body))?;
        let ids: Vec<_> = pulled
            .received_messages
            .into_iter()
            .map(|message| message.ack_id)
            .collect();
        if ids.is_empty() {
            return Ok(false);
        }
        // The messages only say "look again", so losing this just means looking twice.
        let _ = self.post::<Value>(
            &format!("{subscription}:acknowledge"),
            &json!({ "ackIds": ids }),
        );
        Ok(true)
    }
}

struct Answer {
    status: u16,
    content_type: String,
    body: Vec<u8>,
}

impl Answer {
    fn error(&self) -> Error {
        Error::Gmail {
            status: self.status,
            message: error_message(&self.body),
        }
    }
}

fn read(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Answer> {
    let network = |error: ureq::Error| Error::Network(error.to_string());
    let mut response = response.map_err(network)?;
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE)
        .read_to_vec()
        .map_err(network)?;
    Ok(Answer {
        status: response.status().as_u16(),
        content_type,
        body,
    })
}

fn json<T: DeserializeOwned>(answer: &Answer) -> Result<T> {
    let body = match answer.status {
        200 => answer.body.as_slice(),
        // Nothing to say, such as for an empty tab.
        204 => b"{}",
        _ => return Err(answer.error()),
    };
    serde_json::from_slice(body).map_err(|error| Error::Gmail {
        status: 200,
        message: error.to_string(),
    })
}

/// Takes a batch answer apart: HTTP responses in a multipart body, numbered by `Content-ID`.
fn split_batch(answer: &Answer) -> Option<Vec<(usize, Answer)>> {
    let boundary = answer
        .content_type
        .split(';')
        .find_map(|item| item.trim().strip_prefix("boundary="))?
        .trim_matches('"');
    let body = std::str::from_utf8(&answer.body).ok()?;
    let mut parts = vec![];
    // The first piece is what comes before the first part, the last what follows the end.
    for part in body.split(&format!("--{boundary}")).skip(1) {
        if part.starts_with("--") {
            break;
        }
        let (outer, inner) = part.split_once("\r\n\r\n")?;
        let (head, content) = inner.split_once("\r\n\r\n")?;
        let ix = outer
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-id"))?
            .1
            .trim()
            .trim_start_matches("<response-")
            .trim_end_matches('>')
            .parse()
            .ok()?;
        let answer = Answer {
            status: head.split(' ').nth(1)?.parse().ok()?,
            content_type: String::new(),
            body: content.trim().into(),
        };
        parts.push((ix, answer));
    }
    Some(parts)
}

fn missing_as_none<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Err(Error::Gmail { status: 404, .. }) => Ok(None),
        other => other.map(Some),
    }
}

impl Error {
    /// Too many requests, which passes.
    pub(crate) fn is_rate_limit(&self) -> bool {
        match self {
            Self::Gmail { status: 429, .. } => true,
            // Gmail also reports its rate limits as 403.
            Self::Gmail {
                status: 403,
                message,
            } => message.to_lowercase().contains("ratelimitexceeded"),
            _ => false,
        }
    }
}

/// How often to try a request that ended like this.
fn attempts(error: &Error) -> u32 {
    match error {
        error if error.is_rate_limit() => ATTEMPTS,
        Error::Gmail {
            status: 500..=599, ..
        } => ATTEMPTS,
        Error::Network(_) => NETWORK_ATTEMPTS,
        _ => 1,
    }
}

/// "reason: message" from Google's error format.
fn error_message(body: &[u8]) -> String {
    #[derive(Deserialize)]
    struct Answer {
        error: Detail,
    }
    #[derive(Deserialize)]
    struct Detail {
        message: String,
        #[serde(default)]
        errors: Vec<Reason>,
    }
    #[derive(Deserialize)]
    struct Reason {
        reason: String,
    }
    match serde_json::from_slice::<Answer>(body) {
        Ok(Answer { error }) => match error.errors.first() {
            Some(first) => format!("{}: {}", first.reason, error.message),
            None => error.message,
        },
        Err(_) => "unexpected answer".into(),
    }
}
