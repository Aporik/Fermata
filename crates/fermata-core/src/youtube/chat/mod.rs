//! Fetches a broadcast's full chat replay, not the filtered Top chat that yt-dlp's `live_chat`
//! follows.
//!
//! The watch page opens the replay in its Top chat view. [`fetch`] switches to the "Live chat
//! replay" view through the view menu of the first replay response, or of the popout chat page
//! when that response has none, as for members-only streams. It never stores Top chat, and fails
//! when neither menu offers the full view.

mod http;
mod page;
#[cfg(test)]
pub(crate) mod tests;

use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

pub use http::Http;

use crate::import::Cancel;

/// Every request that fetching a replay makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// The watch page, which says whether a replay exists and opens it.
    Watch { video: String },
    /// One page of `get_live_chat_replay`. `offset_ms` is the player position it reports.
    Replay {
        continuation: String,
        offset_ms: u64,
    },
    /// The popout chat page, which embeds its first page and the view menu.
    Popout { continuation: String },
}

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// YouTube answered with this HTTP status.
    #[error("HTTP {0}")]
    Status(u16),
    #[error(transparent)]
    Network(Box<dyn std::error::Error + Send + Sync>),
}

/// Sends chat requests for one account context. [`Http`] sends them signed out. A signed-in
/// transport adds the account's cookies and authorization, and shares no [`Pace`] with it.
pub trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> Result<String, TransportError>;
}

/// Why a replay could not be fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The video has no chat replay now. It may still be processing after the stream.
    NoReplay,
    /// YouTube refused a replay token with a 4xx status. Retrying the same token cannot work,
    /// so a retry starts again from the watch page.
    Rejected,
    /// HTTP 429. Further requests would make it worse.
    Limited,
    /// A network or server error that a retry may fix.
    Network,
    /// A response lacked what the replay needs, such as the full replay view.
    Changed,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoReplay => "YouTube has no chat replay for this video",
            Self::Rejected => "YouTube rejected the chat replay request",
            Self::Limited => "YouTube is limiting requests",
            Self::Network => "the chat replay could not be received",
            Self::Changed => "YouTube's chat replay changed",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{failure}: {detail}")]
    Failed { failure: Failure, detail: String },
    #[error(transparent)]
    Write(io::Error),
}

impl Error {
    fn failed(failure: Failure, detail: impl Into<String>) -> Self {
        Self::Failed {
            failure,
            detail: detail.into(),
        }
    }
}

/// What a fetch has written so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub pages: u32,
    /// Lines written, one for each action that YouTube served.
    pub actions: u64,
    /// Chat items added by those actions. One action can add several.
    pub messages: u64,
    pub bytes: u64,
}

/// Spaces the requests of every fetch that shares one account context. A request waits until
/// at least [`Pace::GAP`] plus up to [`Pace::JITTER`] after the one before it.
pub struct Pace {
    gap: Duration,
    jitter: Duration,
    next: Mutex<Option<Instant>>,
}

impl Default for Pace {
    fn default() -> Self {
        Self::new(Self::GAP, Self::JITTER)
    }
}

impl Pace {
    pub const GAP: Duration = Duration::from_secs(2);
    pub const JITTER: Duration = Duration::from_secs(1);
    /// How often a wait checks for cancellation.
    const POLL: Duration = Duration::from_millis(100);

    pub(crate) fn new(gap: Duration, jitter: Duration) -> Self {
        Self {
            gap,
            jitter,
            next: Mutex::default(),
        }
    }

    /// Waits until a request may start, and claims that start. Returns `false` when cancelled
    /// first.
    fn wait(&self, cancel: &Cancel) -> bool {
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            let left = {
                let mut next = self.next.lock().expect("mutex poisoned");
                let now = Instant::now();
                match *next {
                    Some(at) if at > now => at - now,
                    _ => {
                        *next = Some(now + self.gap + self.jitter.mul_f64(random()));
                        return true;
                    }
                }
            };
            #[expect(
                clippy::disallowed_methods,
                reason = "pacing waits for a time, not a condition"
            )]
            thread::sleep(left.min(Self::POLL));
        }
    }
}

/// A number in `[0, 1)`.
fn random() -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "53 bits are enough")]
    let fraction = (RandomState::new().hash_one(Instant::now()) >> 11) as f64 / (1u64 << 53) as f64;
    fraction
}

/// Writes the full replay of `video` to `out`, one served action per line, and reports after
/// each page. Returns `None` when cancelled. `out` then holds part of the replay, as it does
/// after an error, so only a returned [`Summary`] means the replay is complete.
pub fn fetch(
    transport: &dyn Transport,
    pace: &Pace,
    video: &str,
    cancel: &Cancel,
    out: &mut impl Write,
    mut progress: impl FnMut(&Summary),
) -> Result<Option<Summary>, Error> {
    let send = |request: Request| -> Result<Option<String>, Error> {
        if !pace.wait(cancel) {
            return Ok(None);
        }
        transport
            .send(&request)
            .map(Some)
            .map_err(|error| classify(&request, &error))
    };
    let Some(watch) = send(Request::Watch {
        video: video.to_owned(),
    })?
    else {
        return Ok(None);
    };
    let Some(continuation) = page::watch(&watch).map_err(changed)? else {
        return Err(Error::failed(
            Failure::NoReplay,
            "the watch page has no chat replay",
        ));
    };
    let Some(mut page) = open_full_view(&send, &continuation)? else {
        return Ok(None);
    };
    let mut summary = Summary::default();
    loop {
        for action in &page.actions {
            let mut line = serde_json::to_vec(action).expect("a JSON value serializes");
            line.push(b'\n');
            out.write_all(&line).map_err(Error::Write)?;
            summary.actions += 1;
            summary.messages += messages(action);
            summary.bytes += line.len() as u64;
        }
        summary.pages += 1;
        progress(&summary);
        let Some(next) = page.next else {
            return Ok(Some(summary));
        };
        let request = Request::Replay {
            continuation: next,
            offset_ms: page.actions.iter().filter_map(offset_ms).max().unwrap_or(0),
        };
        let Some(body) = send(request)? else {
            return Ok(None);
        };
        page = page::replay(&body).map_err(changed)?;
    }
}

/// Opens the full replay view from the watch page's Top chat continuation, and returns its first
/// page. Returns `None` when cancelled.
fn open_full_view(
    send: &impl Fn(Request) -> Result<Option<String>, Error>,
    watch: &str,
) -> Result<Option<page::Page>, Error> {
    let Some(top) = send(Request::Replay {
        continuation: watch.to_owned(),
        offset_ms: 0,
    })?
    else {
        return Ok(None);
    };
    // A members-only stream answers without a menu, but its popout page has one.
    let full = page::replay(&top)
        .ok()
        .and_then(|top| page::full_view(&top.views).map(|view| view.continuation.clone()));
    if let Some(full) = full {
        let Some(body) = send(Request::Replay {
            continuation: full,
            offset_ms: 0,
        })?
        else {
            return Ok(None);
        };
        let first = page::replay(&body).map_err(changed)?;
        return selected(first).map(Some);
    }
    let Some(popout) = send(Request::Popout {
        continuation: watch.to_owned(),
    })?
    else {
        return Ok(None);
    };
    let popout = page::popout(&popout).map_err(changed)?;
    let Some(full) = page::full_view(&popout.views) else {
        return Err(Error::failed(
            Failure::Changed,
            "neither the replay nor its popout page offers the full replay view",
        ));
    };
    let Some(body) = send(Request::Popout {
        continuation: full.continuation.clone(),
    })?
    else {
        return Ok(None);
    };
    let first = page::popout(&body).map_err(changed)?;
    if first.views.is_empty() {
        return Err(Error::failed(
            Failure::Changed,
            "the popout page lost its view menu",
        ));
    }
    selected(first).map(Some)
}

/// Accepts a page whose menu, when it has one, selects the full view.
fn selected(page: page::Page) -> Result<page::Page, Error> {
    if page.views.is_empty() || page::full_view(&page.views).is_some_and(|view| view.selected) {
        Ok(page)
    } else {
        Err(Error::failed(
            Failure::Changed,
            "the full replay view did not open",
        ))
    }
}

fn classify(request: &Request, error: &TransportError) -> Error {
    let failure = match error {
        TransportError::Status(429) => Failure::Limited,
        TransportError::Status(400..=499) => Failure::Rejected,
        TransportError::Status(_) | TransportError::Network(_) => Failure::Network,
    };
    let what = match request {
        Request::Watch { .. } => "watch page",
        Request::Replay { .. } => "replay page",
        Request::Popout { .. } => "popout page",
    };
    Error::failed(failure, format!("{what}: {error}"))
}

fn changed(reason: String) -> Error {
    Error::failed(Failure::Changed, reason)
}

/// Chat items that one served action adds. A replay action wraps the actions of one moment.
pub fn messages(action: &Value) -> u64 {
    action
        .pointer("/replayChatItemAction/actions")
        .and_then(Value::as_array)
        .map_or(0, |actions| {
            actions
                .iter()
                .filter(|action| action.get("addChatItemAction").is_some())
                .count() as u64
        })
}

fn offset_ms(action: &Value) -> Option<u64> {
    action
        .pointer("/replayChatItemAction/videoOffsetTimeMsec")
        .and_then(Value::as_str)
        .and_then(|offset| offset.parse().ok())
}
