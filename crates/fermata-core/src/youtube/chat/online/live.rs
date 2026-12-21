//! The chat of a broadcast while it runs, read on whenever the page looks for more.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::held::{Held, Lines};
use super::{Sender, lock};
use crate::youtube::chat::live::merge::timestamp_usec;
use crate::youtube::chat::playback::{ChatMessage, added};
use crate::youtube::chat::{Error, Failure, Request, changed, page};

/// The shortest and longest wait between two requests, whatever YouTube asks.
const SHORTEST: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(30);
/// The wait when a response asks for none.
const USUAL: Duration = Duration::from_secs(5);
/// Waits after each failure in a row. The last one repeats.
const RETRIES: [u64; 4] = [5, 15, 30, 60];
/// A token left unused for longer may skip chat, so the view opens again.
const STALE: Duration = Duration::from_secs(60);
/// Looks in a row that find no chat before the broadcast counts as over.
const TRIES: u32 = 3;

pub struct LiveChat {
    sender: Sender,
    video: String,
    /// Held while a request runs.
    cursor: Mutex<Cursor>,
    pub(super) held: Mutex<Held>,
}

struct Cursor {
    /// `None` opens the view again.
    next: Option<String>,
    due: Instant,
    /// When the last response arrived.
    answered: Instant,
    failures: u32,
    /// Looks in a row that found no chat.
    missing: u32,
    /// Microseconds since the Unix epoch of the first message, where the chat's clock starts.
    start: Option<i64>,
}

impl LiveChat {
    /// `None` when the stream shows its chat to no signed-out viewer.
    pub(super) fn open(sender: Sender, video: &str) -> Result<Option<Self>, Error> {
        let now = Instant::now();
        let chat = Self {
            sender,
            video: video.to_owned(),
            cursor: Mutex::new(Cursor {
                next: None,
                due: now,
                answered: now,
                failures: 0,
                missing: 0,
                start: None,
            }),
            held: Mutex::new(Held::new(0, 0)),
        };
        let first = match chat.view() {
            Err(Error::Failed {
                failure: Failure::NoReplay,
                ..
            }) => return Ok(None),
            first => first?,
        };
        chat.accept(&mut lock(&chat.cursor), first, now);
        Ok(Some(chat))
    }

    /// The newest `lines` lines, or those that end at `before`. Starts at 0 when nothing older is
    /// held.
    pub fn last(&self, before: Option<u32>, lines: u32) -> Lines {
        if before.is_none() {
            self.poll(Instant::now());
        }
        let held = lock(&self.held);
        let to = before.unwrap_or(held.to());
        page_of(&held, to.saturating_sub(lines), to)
    }

    /// Up to `lines` lines since `from`, where an earlier page ended. Starts elsewhere when those
    /// are gone.
    pub fn after(&self, from: u32, lines: u32) -> Lines {
        self.poll(Instant::now());
        let held = lock(&self.held);
        if from < held.from() || from > held.to() {
            return page_of(&held, held.to().saturating_sub(lines), held.to());
        }
        held.lines(from, from.saturating_add(lines), false)
    }

    /// Asks YouTube for more once it is due at `now`. A failure leaves what is held and waits
    /// longer.
    pub(super) fn poll(&self, now: Instant) {
        let mut cursor = lock(&self.cursor);
        if now < cursor.due || cursor.missing >= TRIES {
            return;
        }
        if now.duration_since(cursor.answered) > STALE {
            cursor.next = None;
        }
        let response = match &cursor.next {
            None => self.view(),
            Some(token) => self.next(token),
        };
        let failure = match response {
            Ok(response) => return self.accept(&mut cursor, response, now),
            Err(Error::Failed { failure, .. }) => failure,
            Err(_) => Failure::Network,
        };
        if failure == Failure::NoReplay {
            cursor.missing += 1;
        }
        if failure != Failure::Network {
            cursor.next = None;
        }
        let step = (cursor.failures as usize).min(RETRIES.len() - 1);
        cursor.failures += 1;
        cursor.due = now + Duration::from_secs(RETRIES[step]);
    }

    /// Opens the full view from the popout page, and returns its first response.
    fn view(&self) -> Result<page::Live, Error> {
        let popout = self.sender.send(&Request::LivePopout {
            video: self.video.clone(),
        })?;
        let popout = page::live_popout(&popout).map_err(changed)?;
        let full = (popout.as_ref())
            .and_then(|popout| page::other_view(&popout.views))
            .ok_or_else(|| Error::failed(Failure::NoReplay, "the stream shows no chat"))?;
        let first = self.next(&full.continuation)?;
        // A response without a menu cannot say, but one with a menu must select the full view.
        if first.views.is_empty() || page::shows(&first.views, &full.title) {
            Ok(first)
        } else {
            Err(changed("the full live chat did not open".to_owned()))
        }
    }

    fn next(&self, token: &str) -> Result<page::Live, Error> {
        let body = self.sender.send(&Request::Live {
            continuation: token.to_owned(),
        })?;
        page::live(&body).map_err(changed)
    }

    fn accept(&self, cursor: &mut Cursor, response: page::Live, now: Instant) {
        let start = cursor
            .start
            .or_else(|| response.actions.iter().find_map(timestamp_usec));
        cursor.start = start;
        lock(&self.held).append(
            (response.actions.iter()).filter_map(|action| message(action, start.unwrap_or(0))),
        );
        let asked = response.timeout_ms.map_or(USUAL, Duration::from_millis);
        cursor.next = response.next;
        cursor.due = now + asked.clamp(SHORTEST, LONGEST);
        cursor.answered = now;
        cursor.failures = 0;
        cursor.missing = 0;
    }
}

/// What the action adds, at its time since `start`.
fn message(action: &Value, start: i64) -> Option<ChatMessage> {
    let ms = timestamp_usec(action).map_or(0, |usec| (usec - start) / 1_000);
    #[expect(clippy::cast_possible_truncation, reason = "clamped to i32")]
    let at = ms.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    added(action, 0, at)
}

fn page_of(held: &Held, from: u32, to: u32) -> Lines {
    let mut lines = held.lines(from, to, false);
    if lines.from == held.from() {
        lines.from = 0;
    }
    lines
}
