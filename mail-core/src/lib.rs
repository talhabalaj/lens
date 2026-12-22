//! Reads Gmail into a local SQLite database, gets attached files when asked, and tells Gmail what
//! the user changes there: read marks, stars, labels, archive, spam and trash. When asked, it also
//! tells the sender of a list to stop. No UI. It never deletes mail for good, which `gmail.modify`
//! does not allow anyway, and does not send any, which it would.

mod attachments;
mod changes;
mod engine;
pub mod files;
mod gmail;
mod images;
mod message;
mod oauth;
mod places;
mod pool;
mod quota;
mod search;
mod session;
mod store;
mod sync;
mod unsubscribe;

pub use attachments::Attachments;
pub use changes::{Act, Undo};
pub use engine::{Config, Engine, Event, NewMail, Status, TokenStore};
pub use images::{Image, Images};
pub use message::{File, Person, Recipients, places_of_pictures};
pub use oauth::Client;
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
