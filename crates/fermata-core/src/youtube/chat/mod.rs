//! Fetches a broadcast's full chat replay, not the filtered Top chat that yt-dlp's `live_chat`
//! follows.
//!
//! The watch page opens the replay in its Top chat view. [`fetch`] switches to the "Live chat
//! replay" view through the view menu of the first replay response, or of the popout chat page
//! when that response has none, as for members-only streams. It never stores Top chat, and fails
//! when neither menu offers the full view.
//!
//! A fetch writes through a [`Sink`], which a [`Checkpoint`] after each page lets continue from
//! the next page when the fetch stops partway.
//!
//! [`Http`] sends signed out. [`Http::signed_in`] signs every request as the account, and
//! [`Backed`] holds those requests back while the signed-in context backs off.
//!
//! [`live`] collects the chat of a stream while it runs, and reduces it to what a replay lacks.
//! [`playback`] reads a saved chat for the player, a window at a time. [`online`] reads the chat of a
//! video that plays online, and saves nothing.

mod http;
pub mod live;
pub mod online;
pub(crate) mod page;
pub mod playback;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::HashSet;
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::Value;

pub use http::Http;

use crate::import::Cancel;
use crate::youtube::Backoff;
use crate::youtube::account::Session;

/// The JSON object that a page's script assigns to `name`, such as `ytInitialPlayerResponse`.
pub(crate) fn assigned(html: &str, name: &str) -> Option<serde_json::Value> {
    page::assigned(html, name)
}

/// Whether a player's `playabilityStatus` refuses this viewer a members-only or age-restricted
/// video.
pub(crate) fn needs_sign_in(status: &serde_json::Value) -> bool {
    page::needs_sign_in(status)
}

/// Whether a watch page lists the full chat replay.
pub(crate) fn lists_replay(html: &str) -> bool {
    page::watch(html).is_ok_and(|watch| matches!(watch.chat, page::Chat::Replay(_)))
}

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
    /// The popout chat page of a live stream, with its Top chat and the view menu.
    LivePopout { video: String },
    /// One response of `get_live_chat`.
    Live { continuation: String },
}

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// YouTube answered with this HTTP status.
    #[error("HTTP {0}")]
    Status(u16),
    #[error(transparent)]
    Network(Box<dyn std::error::Error + Send + Sync>),
    /// The context backs off, so nothing was sent.
    #[error("the context is backing off")]
    HeldBack,
    /// The session's cookies cannot sign requests, so nothing was sent.
    #[error("the session cannot sign requests")]
    Unsigned,
}

/// Sends chat requests for one account context. A signed-out and a signed-in transport share no
/// [`Pace`].
pub trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> Result<String, TransportError>;

    /// Whether requests carry the account's session.
    fn signed_in(&self) -> bool;
}

/// Makes the transport that sends signed in as a session.
pub(crate) type SignedChat = Box<dyn Fn(&Session) -> Box<dyn Transport> + Send + Sync>;

/// Sends through `transport` unless `backoff` lasts, and backs it off after HTTP 429.
pub struct Backed<'a> {
    pub transport: &'a dyn Transport,
    pub backoff: &'a Mutex<Backoff>,
}

impl Transport for Backed<'_> {
    fn send(&self, request: &Request) -> Result<String, TransportError> {
        let started = Timestamp::now();
        if lock(self.backoff).until(started).is_some() {
            return Err(TransportError::HeldBack);
        }
        let result = self.transport.send(request);
        match &result {
            Ok(_) => lock(self.backoff).succeeded(started),
            Err(TransportError::Status(429)) => {
                lock(self.backoff).throttled(Timestamp::now());
            }
            Err(_) => {}
        }
        result
    }

    fn signed_in(&self) -> bool {
        self.transport.signed_in()
    }
}

/// Why a replay could not be fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The video has no chat replay now. It may still be processing after the stream.
    NoReplay,
    /// YouTube turned the video's chat off.
    Off,
    /// The video is members-only or age-restricted, and the request's account cannot watch it.
    SignInRequired,
    /// A signed-in request came back signed out, or with HTTP 401.
    Expired,
    /// YouTube refused a replay token with a 4xx status. Retrying the same token cannot work,
    /// so a retry starts again from the watch page.
    Rejected,
    /// HTTP 429, or the context was already backing off. Further requests would make it worse.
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
            Self::Off => "YouTube turned this video's chat off",
            Self::SignInRequired => "the chat replay needs a signed-in account that can watch it",
            Self::Expired => "the YouTube account is signed out",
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
    /// The checkpoint a fetch resumed from no longer leads on, so the fetch must start over.
    #[error("the saved chat replay position is stale: {0}")]
    Stale(String),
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Summary {
    pub pages: u32,
    /// Lines written, one for each action that YouTube served.
    pub actions: u64,
    /// Chat items added by those actions. One action can add several.
    pub messages: u64,
    pub bytes: u64,
    /// The newest `videoOffsetTimeMsec` written, the player position the replay reached.
    pub reached_ms: u64,
}

/// Where a fetch continues after the pages it has written.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Checkpoint {
    /// The token of the next page.
    pub next: String,
    /// The title of the view the fetch opened, which a resumed page's menu must still select.
    pub view: String,
    /// What the pages before `next` wrote.
    pub summary: Summary,
}

/// Where a fetch writes its lines.
pub trait Sink {
    fn write_line(&mut self, line: &[u8]) -> io::Result<()>;

    /// Every line before `checkpoint.next` is written. A fetch that stops before its next
    /// checkpoint resumes from this one, once the lines written after it are dropped.
    fn checkpoint(&mut self, checkpoint: &Checkpoint) -> io::Result<()>;
}

/// Writes lines and keeps no checkpoints.
impl<W: Write> Sink for W {
    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        self.write_all(line)
    }

    fn checkpoint(&mut self, _: &Checkpoint) -> io::Result<()> {
        Ok(())
    }
}

/// Spaces the requests of every fetch that shares one account context. A request waits until
/// at least [`Pace::GAP`] plus up to [`Pace::JITTER`] after the one before it. A request that
/// failed on the network waits [`Pace::RETRY`], then three times as long, before each retry.
pub struct Pace {
    gap: Duration,
    jitter: Duration,
    retry: Duration,
    next: Mutex<Option<Instant>>,
}

impl Default for Pace {
    fn default() -> Self {
        Self::new(Self::GAP, Self::JITTER, Self::RETRY)
    }
}

impl Pace {
    pub const GAP: Duration = Duration::from_secs(2);
    pub const JITTER: Duration = Duration::from_secs(1);
    pub const RETRY: Duration = Duration::from_secs(10);
    /// Retries of one request after a network or server error.
    const RETRIES: u32 = 2;
    /// How often a wait checks for cancellation.
    const POLL: Duration = Duration::from_millis(100);

    pub(crate) fn new(gap: Duration, jitter: Duration, retry: Duration) -> Self {
        Self {
            gap,
            jitter,
            retry,
            next: Mutex::default(),
        }
    }

    /// Waits before retry `attempt`, counted from 1. Returns `false` when cancelled first.
    fn back_off(&self, attempt: u32, cancel: &Cancel) -> bool {
        let until = Instant::now() + self.retry * 3u32.pow(attempt - 1);
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            nap(left);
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
            nap(left);
        }
    }
}

/// Sleeps for `left`, or until the next check for cancellation.
fn nap(left: Duration) {
    #[expect(
        clippy::disallowed_methods,
        reason = "pacing waits for a time, not a condition"
    )]
    thread::sleep(left.min(Pace::POLL));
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
///
/// With `resume`, the fetch skips the watch page and the view menu, and goes on from the page
/// that `resume.next` names, after the lines that `resume` counts. A resumed page that YouTube
/// refuses with a 4xx, that it serves unreadable, or whose menu selects another view fails as
/// [`Error::Stale`], and the caller starts over without `resume`.
pub fn fetch(
    transport: &dyn Transport,
    pace: &Pace,
    video: &str,
    resume: Option<&Checkpoint>,
    cancel: &Cancel,
    out: &mut impl Sink,
    mut progress: impl FnMut(&Summary),
) -> Result<Option<Summary>, Error> {
    let send = |request: Request| -> Result<Option<String>, Error> {
        let mut attempt = 0;
        loop {
            if !pace.wait(cancel) {
                return Ok(None);
            }
            let error = match transport.send(&request) {
                Ok(body) => return Ok(Some(body)),
                Err(error) => classify(&request, &error, transport.signed_in()),
            };
            attempt += 1;
            let retry = matches!(
                error,
                Error::Failed {
                    failure: Failure::Network,
                    ..
                }
            ) && attempt <= Pace::RETRIES;
            if !retry {
                return Err(error);
            }
            if !pace.back_off(attempt, cancel) {
                return Ok(None);
            }
        }
    };
    let (mut page, view, mut summary) = match resume {
        Some(resume) => {
            let request = Request::Replay {
                continuation: resume.next.clone(),
                offset_ms: resume.summary.reached_ms,
            };
            let body = match send(request) {
                Ok(Some(body)) => body,
                Ok(None) => return Ok(None),
                Err(Error::Failed {
                    failure: Failure::Rejected,
                    detail,
                }) => return Err(Error::Stale(detail)),
                Err(error) => return Err(error),
            };
            let page = next_page(&body, transport.signed_in(), Error::Stale)?;
            if !page.views.is_empty() && !page::shows(&page.views, &resume.view) {
                return Err(Error::Stale("the page selects another view".into()));
            }
            (page, resume.view.clone(), resume.summary)
        }
        None => {
            let Some((page, view)) = open(&send, video, pace, cancel, transport.signed_in())?
            else {
                return Ok(None);
            };
            (page, view, Summary::default())
        }
    };
    // A resumed page that leads back to itself is a loop too.
    let mut seen: HashSet<String> = resume
        .map(|resume| resume.next.clone())
        .into_iter()
        .collect();
    loop {
        for action in &page.actions {
            let mut line = serde_json::to_vec(action).expect("a JSON value serializes");
            line.push(b'\n');
            out.write_line(&line).map_err(Error::Write)?;
            summary.actions += 1;
            summary.messages += messages(action);
            summary.bytes += line.len() as u64;
            summary.reached_ms = offset_ms(action)
                .and_then(|offset| u64::try_from(offset).ok())
                .map_or(summary.reached_ms, |offset| offset.max(summary.reached_ms));
        }
        summary.pages += 1;
        let Some(next) = page.next else {
            progress(&summary);
            return Ok(Some(summary));
        };
        if !seen.insert(next.clone()) {
            return Err(Error::failed(
                Failure::Changed,
                "a replay page leads back to an earlier one",
            ));
        }
        let checkpoint = Checkpoint {
            next,
            view: view.clone(),
            summary,
        };
        out.checkpoint(&checkpoint).map_err(Error::Write)?;
        progress(&summary);
        let request = Request::Replay {
            continuation: checkpoint.next,
            offset_ms: summary.reached_ms,
        };
        let Some(body) = send(request)? else {
            return Ok(None);
        };
        page = next_page(&body, transport.signed_in(), changed)?;
    }
}

/// Reads a replay page that a continuation served. One sent signed in that came back signed out
/// fails as expired, which keeps the fetch's progress for a refreshed session.
fn next_page(
    body: &str,
    signed_in: bool,
    unreadable: fn(String) -> Error,
) -> Result<page::Page, Error> {
    match page::replay_as(body, signed_in) {
        Ok(Some(page)) => Ok(page),
        Ok(None) => Err(Error::failed(
            Failure::Expired,
            "a replay page came back signed out",
        )),
        Err(reason) => Err(unreadable(reason)),
    }
}

/// Reads the watch page and opens the full replay view. Returns its first page and the view's
/// title, or `None` when cancelled.
fn open(
    send: &impl Fn(Request) -> Result<Option<String>, Error>,
    video: &str,
    pace: &Pace,
    cancel: &Cancel,
    signed_in: bool,
) -> Result<Option<(page::Page, String)>, Error> {
    // YouTube sometimes serves a watch page without its data, so it gets the network retries.
    let mut attempt = 0;
    let watch = loop {
        let Some(html) = send(Request::Watch {
            video: video.to_owned(),
        })?
        else {
            return Ok(None);
        };
        match page::watch(&html) {
            Ok(watch) => break watch,
            Err(_) if attempt < Pace::RETRIES => {
                attempt += 1;
                if !pace.back_off(attempt, cancel) {
                    return Ok(None);
                }
            }
            Err(reason) => return Err(changed(reason)),
        }
    };
    if watch.logged_out && signed_in {
        return Err(Error::failed(
            Failure::Expired,
            "the watch page came back signed out",
        ));
    }
    let continuation = match watch.chat {
        page::Chat::Replay(continuation) => continuation,
        page::Chat::None | page::Chat::Live => {
            return Err(Error::failed(
                Failure::NoReplay,
                "the watch page has no chat replay",
            ));
        }
        page::Chat::Off => {
            return Err(Error::failed(
                Failure::Off,
                "the watch page shows a message in place of chat",
            ));
        }
        page::Chat::SignInRequired => {
            return Err(Error::failed(
                Failure::SignInRequired,
                "the watch page does not play the video for this viewer",
            ));
        }
    };
    open_full_view(send, &continuation)
}

/// Opens the full replay view from the watch page's Top chat continuation, and returns its first
/// page with the view's title. Returns `None` when cancelled.
fn open_full_view(
    send: &impl Fn(Request) -> Result<Option<String>, Error>,
    watch: &str,
) -> Result<Option<(page::Page, String)>, Error> {
    let Some(top) = send(Request::Replay {
        continuation: watch.to_owned(),
        offset_ms: 0,
    })?
    else {
        return Ok(None);
    };
    // A members-only stream answers without a menu, but its popout page has one.
    let top = page::replay(&top).ok().filter(|top| !top.views.is_empty());
    if let Some(top) = top {
        let Some(full) = page::other_view(&top.views) else {
            return Err(Error::failed(
                Failure::Changed,
                "the replay's view menu has no full replay view",
            ));
        };
        let (title, continuation) = (full.title.clone(), full.continuation.clone());
        let Some(body) = send(Request::Replay {
            continuation,
            offset_ms: 0,
        })?
        else {
            return Ok(None);
        };
        let first = page::replay(&body).map_err(changed)?;
        return opened(first, title).map(Some);
    }
    let Some(popout) = send(Request::Popout {
        continuation: watch.to_owned(),
    })?
    else {
        return Ok(None);
    };
    let popout = page::popout(&popout).map_err(changed)?;
    let Some(full) = page::other_view(&popout.views) else {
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
    opened(first, full.title.clone()).map(Some)
}

/// Accepts a page whose menu selects the view named `title`.
fn opened(page: page::Page, title: String) -> Result<(page::Page, String), Error> {
    if page::shows(&page.views, &title) {
        Ok((page, title))
    } else {
        Err(Error::failed(
            Failure::Changed,
            "the full replay view did not open",
        ))
    }
}

fn classify(request: &Request, error: &TransportError, signed_in: bool) -> Error {
    let failure = match error {
        TransportError::Status(429) | TransportError::HeldBack => Failure::Limited,
        TransportError::Status(401) if signed_in => Failure::Expired,
        TransportError::Unsigned => Failure::Expired,
        TransportError::Status(400..=499) => Failure::Rejected,
        TransportError::Status(_) | TransportError::Network(_) => Failure::Network,
    };
    let what = match request {
        Request::Watch { .. } => "watch page",
        Request::Replay { .. } => "replay page",
        Request::Popout { .. } => "popout page",
        Request::LivePopout { .. } => "live chat page",
        Request::Live { .. } => "live chat",
    };
    Error::failed(failure, format!("{what}: {error}"))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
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

/// A line's place on its clock, the player position that a replay gives it.
fn offset_ms(line: &Value) -> Option<i64> {
    line.pointer("/replayChatItemAction/videoOffsetTimeMsec")?
        .as_str()?
        .parse()
        .ok()
}

/// When the message that an action adds was sent, in microseconds since the Unix epoch.
fn timestamp_usec(action: &Value) -> Option<i64> {
    let item = action.pointer("/addChatItemAction/item")?.as_object()?;
    (item.values().next()?.get("timestampUsec")?.as_str()?)
        .parse()
        .ok()
}

/// A place on the broadcast clock as the player counts it.
fn clock_ms(ms: i64) -> i32 {
    #[expect(clippy::cast_possible_truncation, reason = "clamped to i32")]
    let ms = ms.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    ms
}
