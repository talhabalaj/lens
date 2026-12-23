//! Reads Gmail into a local SQLite database, gets attached files when asked, and tells Gmail what
//! the user changes there: read marks, stars, labels, archive, spam and trash. It also keeps drafts,
//! and sends mail when the user says so. When asked, it tells the sender of a list to stop, and has
//! Claude or Codex suggest a reply. No UI.
//! Only drafts are ever deleted for good.

mod ai;
mod content;
mod engine;
mod google;
mod hold;
#[cfg(test)]
mod hostile;
mod mailbox;
mod pool;
mod session;
mod writing;

// So that a file is `crate::drafts` everywhere, whatever folder it is in.
use ai::{brief, helper};
pub use content::files;
use content::{attachments, html, images, unsubscribe};
use google::{gmail, oauth, quota};
use mailbox::{changes, message, places, search, store, sync};
use writing::{compose, drafts, outbox};

pub use attachments::Attachments;
pub use brief::{Brief, Fact, FactKind};
pub use changes::{Act, Undo};
pub use compose::{
    Draft, DraftFile, Headers, Kind, MOST_BYTES, Original, Sender, TOO_LARGE, beginning, forward,
    from_mailto, new_mail, read_people, reply, send_from, write_person,
};
pub use drafts::DraftNote;
pub use engine::{Config, Engine, Event, NewMail, Status, TokenStore};
pub use helper::{Helper, Leash, Setup, Standing, Stop, Trouble, describe_conversation};
pub use hold::Hold;
pub use html::{places_of_pictures, web_images};
pub use images::{Image, Images};
pub use message::{File, Person, Recipients};
pub use oauth::Client;
pub use outbox::{Leaving, Outgoing, UNDO_SEND};
pub use places::{Listing, Place, Shelf};
pub use search::{Matches, Query, Sample};
pub use store::{Store, Summary};
pub use unsubscribe::{Unsubscriber, Ways, host};

#[derive(Debug)]
pub enum Error {
    /// There is no usable login: never signed in, expired, or revoked.
    SignedOut,
    /// Gmail answered with an error that retrying did not fix.
    Gmail {
        status: u16,
        message: String,
    },
    /// No answer at all, usually because the network is down.
    Network(String),
    Database(rusqlite::Error),
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedOut => write!(f, "Signed out"),
            Self::Gmail { status, message } => write!(f, "Gmail error {status}: {message}"),
            Self::Network(_) => write!(f, "Can't reach Gmail"),
            Self::Database(error) => write!(f, "Database error: {error}"),
            Self::Other(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}
