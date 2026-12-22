//! Downloads files that are attached to messages, when somebody wants one. They come from Gmail
//! and nowhere else, so this tells the sender nothing.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use crate::{Error, Image, Result, gmail::Gmail, images::Kept, message::Source, pool::Pool};

/// The login that works now, if any.
pub(crate) type Connection = Arc<Mutex<Option<Arc<Gmail>>>>;

const AT_ONCE: usize = 4;

/// Its threads end when this is dropped.
pub struct Attachments {
    shared: Arc<Shared>,
    pool: Pool,
}

struct Shared {
    connection: Connection,
    kept: Kept,
    /// How to get the files of the last message, because its pictures all come at once.
    sources: Mutex<Option<(String, Sources)>>,
    /// The last file, because saving often follows looking.
    last: Mutex<Option<Got>>,
}

/// The message, the part of it, and what that holds.
type Got = (String, String, Arc<Vec<u8>>);
type Sources = Arc<HashMap<String, Source>>;

impl Attachments {
    pub(crate) fn new(connection: Connection, kept: Kept) -> Self {
        let shared = Shared {
            connection,
            kept,
            sources: Mutex::default(),
            last: Mutex::default(),
        };
        Self {
            shared: Arc::new(shared),
            pool: Pool::new("mail-file", AT_ONCE),
        }
    }

    /// Answers from another thread.
    pub fn get(
        &self,
        message: String,
        part: String,
        answer: impl FnOnce(Result<Arc<Vec<u8>>>) + Send + 'static,
    ) {
        let shared = self.shared.clone();
        self.pool.run(move || answer(shared.file(&message, &part)));
    }

    /// A picture that the message shows. It stays on this Mac, like the message.
    pub fn picture(
        &self,
        message: String,
        part: String,
        kind: String,
        answer: impl FnOnce(Option<Image>) + Send + 'static,
    ) {
        let shared = self.shared.clone();
        self.pool.run(move || {
            // No address of an image begins like this.
            let name = format!("part {part} of {message}");
            let image = shared.kept.find(&name).or_else(|| {
                let bytes = shared.download(&message, &part).ok()?;
                let image = Image { kind, bytes };
                shared.kept.add(&name, &image);
                Some(image)
            });
            answer(image);
        });
    }

    /// Forgets what is in memory. The pictures go with the images.
    pub fn clear(&self) {
        *self.shared.sources.lock().unwrap() = None;
        *self.shared.last.lock().unwrap() = None;
    }
}

impl Shared {
    fn file(&self, message: &str, part: &str) -> Result<Arc<Vec<u8>>> {
        let is_it = |last: &&Got| last.0 == message && last.1 == part;
        if let Some((_, _, bytes)) = self.last.lock().unwrap().as_ref().filter(is_it) {
            return Ok(bytes.clone());
        }
        let bytes = Arc::new(self.download(message, part)?);
        *self.last.lock().unwrap() = Some((message.into(), part.into(), bytes.clone()));
        Ok(bytes)
    }

    fn download(&self, message: &str, part: &str) -> Result<Vec<u8>> {
        // They become part of an address. Gmail's own ids look like this.
        let is_plain = |id: &str| {
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        };
        if message.is_empty() || !is_plain(message) {
            return Err(gone());
        }
        let gmail = self.connection.lock().unwrap().clone();
        let gmail = gmail.ok_or(Error::SignedOut)?;
        match self.try_download(&gmail, message, part) {
            // The ids do not last.
            Err(Error::Gmail {
                status: 400 | 404, ..
            }) => {
                *self.sources.lock().unwrap() = None;
                self.try_download(&gmail, message, part)
            }
            result => result,
        }
    }

    fn try_download(&self, gmail: &Gmail, message: &str, part: &str) -> Result<Vec<u8>> {
        let sources = {
            // Held during the request, so that all pictures of a message ask only once.
            let mut known = self.sources.lock().unwrap();
            match known.as_ref().filter(|(id, _)| id == message) {
                Some((_, sources)) => sources.clone(),
                None => {
                    let sources = Arc::new(gmail.sources(message)?);
                    *known = Some((message.into(), sources.clone()));
                    sources
                }
            }
        };
        match sources.get(part).ok_or_else(gone)? {
            Source::Here(bytes) => Ok(bytes.clone()),
            Source::Id(id) => gmail.attachment(message, id),
        }
    }
}

fn gone() -> Error {
    Error::Other("This file is no longer in Gmail".into())
}
