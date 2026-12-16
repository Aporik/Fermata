//! The signed-in YouTube session, and the cookies a save gets when an item needs it.

pub mod check;
mod cookies;

pub use check::{Channel, Verdict, channels, check};
pub use cookies::{Cookie, CookieFileError, Jar, MAX_FILE};

/// The cookies of one session, stamped with that session's number.
pub struct Session {
    pub id: u64,
    pub jar: Jar,
    /// yt-dlp's `data_sync_id` of the channel the account acts as.
    pub data_sync_id: Option<String>,
}

/// The app's one account, as saves see it.
pub trait Account: Sync {
    /// The current session's cookies, or `None` when no one is signed in. May wait while the
    /// session refreshes.
    fn session(&self) -> Option<Session>;

    /// yt-dlp said that session `id`'s cookies are no longer valid. Returns whether the account
    /// is still signed in afterwards, so a save may try once more with a fresh session.
    fn expired(&self, id: u64) -> bool;
}

/// No account: saves never get cookies.
pub struct SignedOut;

impl Account for SignedOut {
    fn session(&self) -> Option<Session> {
        None
    }

    fn expired(&self, _: u64) -> bool {
        false
    }
}
