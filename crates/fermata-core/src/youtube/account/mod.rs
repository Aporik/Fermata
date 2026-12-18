//! The signed-in YouTube session, and the cookies a save gets when an item needs it.

pub mod check;
mod cookies;

use std::sync::{LazyLock, Mutex};

pub use check::{Channel, Verdict, browse, channels, check, headers};
pub use cookies::{Cookie, CookieFileError, Jar, MAX_FILE};

use crate::youtube::Backoff;

/// The cookies of one session, stamped with that session's number.
pub struct Session {
    pub id: u64,
    pub jar: Jar,
    /// yt-dlp's `data_sync_id` of the channel the account acts as.
    pub data_sync_id: Option<String>,
    /// The brand channel the account acts as, sent as `X-Goog-PageId`. `None` for the Google
    /// account's own channel.
    pub page_id: Option<String>,
}

/// The app's one account, as saves see it.
pub trait Account: Sync {
    /// The current session's cookies, or `None` when no one is signed in. May wait while the
    /// session refreshes.
    fn session(&self) -> Option<Session>;

    /// yt-dlp said that session `id`'s cookies are no longer valid. Returns whether the account
    /// is still signed in afterwards, so a save may try once more with a fresh session.
    fn expired(&self, id: u64) -> bool;

    /// The signed-in context's backoff, which the members listing shares. While it lasts, a save
    /// sends no signed-in chat request.
    fn backoff(&self) -> &Mutex<Backoff>;

    /// Whether a yt-dlp run or chat fetch starts with the session's cookies instead of without
    /// them, as for a save already known to need a sign-in.
    fn starts_signed_in(&self) -> bool {
        false
    }
}

/// What one signed-in InnerTube request got. Holds no cookies.
pub enum Answer {
    /// No session may sign requests, so nothing was sent.
    SignedOut,
    /// The network failed.
    Unreachable,
    /// The HTTP status and body.
    Http(u16, String),
}

/// Sends InnerTube requests as the channel the account acts as.
pub trait Innertube: Send + Sync {
    /// Whether a session may sign requests, without sending one.
    fn signed_in(&self) -> bool;

    /// Sends one `browse` request with `body`.
    fn browse(&self, body: serde_json::Value) -> Answer;
}

/// No account: saves never get cookies, and signed-in requests are never sent.
pub struct SignedOut;

impl Innertube for SignedOut {
    fn signed_in(&self) -> bool {
        false
    }

    fn browse(&self, _: serde_json::Value) -> Answer {
        Answer::SignedOut
    }
}

impl Account for SignedOut {
    fn session(&self) -> Option<Session> {
        None
    }

    fn expired(&self, _: u64) -> bool {
        false
    }

    fn backoff(&self) -> &Mutex<Backoff> {
        // Never throttled, since nothing signed in is ever sent.
        static UNUSED: LazyLock<Mutex<Backoff>> = LazyLock::new(Mutex::default);
        &UNUSED
    }
}
