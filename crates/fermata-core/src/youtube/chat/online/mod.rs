//! Reads the chat of a video that plays online, signed out, and holds it in memory only.
//!
//! A request goes out only when the page asks for chat that is not held yet, so they stop once
//! the page stops asking. [`LiveChat`] follows a broadcast, or waits with its viewers before it
//! starts, in the full view that a recording collects. [`ReplayChat`] reads the full replay around
//! the player's position. Both number their lines as a saved chat's index does, so the page and the
//! translator read them the same way.

mod held;
mod live;
mod replay;
#[cfg(test)]
mod tests;

use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub use held::Lines;
pub use live::LiveChat;
pub use replay::ReplayChat;

use super::playback::ChatMessage;
use super::{Error, Failure, Pace, Request, Transport, changed, classify, page};
use crate::import::Cancel;

/// Sends the requests of one video's chat.
struct Sender {
    transport: Arc<dyn Transport>,
    pace: Pace,
    cancel: Cancel,
}

impl Sender {
    /// The pace is shorter than a saved chat's, since someone waits for the answer.
    fn new(transport: Arc<dyn Transport>, cancel: Cancel) -> Self {
        let pace = Pace::new(
            Duration::from_secs(1),
            Duration::from_millis(500),
            Pace::RETRY,
        );
        Self {
            transport,
            pace,
            cancel,
        }
    }

    fn send(&self, request: &Request) -> Result<String, Error> {
        if !self.pace.wait(&self.cancel) {
            return Err(left());
        }
        self.transport
            .send(request)
            .map_err(|error| classify(request, &error, self.transport.signed_in()))
    }
}

fn left() -> Error {
    Error::failed(Failure::Network, "the page left the chat")
}

/// The chat of one video.
pub enum OnlineChat {
    Live(LiveChat),
    Replay(ReplayChat),
}

impl OnlineChat {
    /// Finds the chat that `video` has now. `None` when it has none that a signed-out viewer sees,
    /// as for a members-only one. Once `cancel` says that the page left, nothing more is sent.
    pub fn open(
        transport: Arc<dyn Transport>,
        cancel: Cancel,
        video: &str,
    ) -> Result<Option<Self>, Error> {
        Self::open_with(Sender::new(transport, cancel), video)
    }

    fn open_with(sender: Sender, video: &str) -> Result<Option<Self>, Error> {
        let html = sender.send(&Request::Watch {
            video: video.to_owned(),
        })?;
        match page::watch(&html).map_err(changed)?.chat {
            page::Chat::Live => Ok(LiveChat::open(sender, video)?.map(Self::Live)),
            page::Chat::Replay(token) => {
                Ok(Some(Self::Replay(ReplayChat::open(sender, video, &token)?)))
            }
            page::Chat::None | page::Chat::Off | page::Chat::SignInRequired => Ok(None),
        }
    }

    /// What numbers its lines now.
    pub fn index(&self) -> u32 {
        lock(self.held()).index()
    }

    /// Those of `lines`, numbered by `index`, that are held now.
    pub fn read(&self, index: u32, lines: Range<u32>) -> Vec<ChatMessage> {
        let held = lock(self.held());
        if held.index() == index {
            held.lines(lines.start, lines.end, false).messages
        } else {
            Vec::new()
        }
    }

    /// The first line after broadcast millisecond `at`, while lines are numbered by `index`.
    pub fn position(&self, index: u32, at: i32) -> Option<u32> {
        let held = lock(self.held());
        (held.index() == index).then(|| held.position(at))
    }

    fn held(&self) -> &Mutex<held::Held> {
        match self {
            Self::Live(chat) => &chat.held,
            Self::Replay(chat) => &chat.held,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
