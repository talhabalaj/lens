//! Google login for a desktop app: the system browser, a loopback redirect, and PKCE.

use std::{
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use url::Url;

use crate::{Error, Result};

/// Reading mail, and marking it read. Google has no narrower permission for the latter.
pub const USE_MAIL: &str = "https://www.googleapis.com/auth/gmail.modify";
/// Lets the app wait for Gmail's "something changed" messages, which arrive through a
/// Pub/Sub subscription in the user's own Cloud project. Everything else works without it.
const RECEIVE_PUSHES: &str = "https://www.googleapis.com/auth/pubsub";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

/// The app's own identity at Google, from the file downloaded in the Cloud console.
#[derive(Clone, Deserialize)]
pub struct Client {
    pub client_id: String,
    pub client_secret: String,
    /// The Cloud project, which also has the Pub/Sub topic.
    #[serde(default)]
    pub project_id: String,
}

impl Client {
    pub fn load(path: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct File {
            installed: Client,
        }
        let text = std::fs::read_to_string(path)
            .map_err(|error| Error::Other(format!("Can't read {}: {error}", path.display())))?;
        serde_json::from_str::<File>(&text)
            .map(|file| file.installed)
            .map_err(|error| Error::Other(format!("Can't read {}: {error}", path.display())))
    }
}

fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| Error::Other(error.to_string()))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// A login that is waiting for the browser to come back.
pub struct Login {
    listener: TcpListener,
    state: String,
    pub verifier: String,
    pub redirect: String,
    pub url: String,
}

impl Login {
    pub fn start(client: &Client, auth_url: &str) -> Result<Self> {
        let failed = |error: std::io::Error| Error::Other(format!("Can't start login: {error}"));
        let listener = TcpListener::bind("127.0.0.1:0").map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let redirect = format!("http://{}", listener.local_addr().map_err(failed)?);
        let (state, verifier) = (random()?, random()?);
        let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        let url = Url::parse_with_params(
            auth_url,
            [
                ("client_id", client.client_id.as_str()),
                ("redirect_uri", &redirect),
                ("response_type", "code"),
                ("scope", &format!("{USE_MAIL} {RECEIVE_PUSHES}")),
                ("state", &state),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                // Together these make Google return a refresh token every time.
                ("access_type", "offline"),
                ("prompt", "consent"),
            ],
        )
        .map_err(|error| Error::Other(error.to_string()))?;
        Ok(Self {
            listener,
            state,
            verifier,
            redirect,
            url: url.into(),
        })
    }

    /// Waits for the browser and returns the authorization code. `None` if cancelled.
    pub fn wait(&self, cancelled: impl Fn() -> bool) -> Result<Option<String>> {
        let deadline = Instant::now() + LOGIN_TIMEOUT;
        while Instant::now() < deadline {
            if cancelled() {
                return Ok(None);
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = self.answer(stream) {
                        return answer.map(Some);
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        Err(Error::Other("Sign-in timed out".into()))
    }

    /// `None` for anything that is not Google's redirect for this login, so that another
    /// program poking at the port can neither finish the login nor abort it.
    fn answer(&self, mut stream: TcpStream) -> Option<Result<String>> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        while !request.windows(2).any(|pair| pair == b"\r\n") && request.len() < 16_384 {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => request.extend_from_slice(&buffer[..read]),
            }
        }
        let request = String::from_utf8_lossy(&request);
        let path = request.strip_prefix("GET ")?.split(' ').next()?;
        let url = Url::parse(&self.redirect).ok()?.join(path).ok()?;
        let get = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        let result = if get("state").as_deref() != Some(&self.state) {
            None
        } else if let Some(code) = get("code") {
            Some(Ok(code))
        } else {
            Some(Err(Error::Other(match get("error").as_deref() {
                Some("access_denied") => "Sign-in was cancelled in the browser".into(),
                other => format!("Google refused the sign-in: {}", other.unwrap_or("unknown")),
            })))
        };
        let (status, text) = match &result {
            None => ("404 Not Found", "Nothing here."),
            Some(Ok(_)) => ("200 OK", "Signed in. You can close this tab."),
            Some(Err(_)) => ("200 OK", "Sign-in did not finish. You can close this tab."),
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>Lens</title>\
             <style>:root{{color-scheme:light dark}}body{{font:17px system-ui;margin:20vh auto;\
             text-align:center}}</style><p>{text}"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        result
    }
}
