//! The replay of a broadcast that ended, read a page at a time around the player's position.

use std::sync::Mutex;

use serde_json::Value;

use super::held::{Held, Lines};
use super::{Sender, lock};
use crate::youtube::chat::live::merge::offset_ms;
use crate::youtube::chat::playback::{ChatMessage, replayed};
use crate::youtube::chat::{Error, Failure, Request, changed, open_full_view, page};

/// The first line of a run that starts within the replay, which leaves numbers for older ones.
const WITHIN: u32 = 1 << 30;

pub struct ReplayChat {
    sender: Sender,
    /// Held while a request runs.
    cursor: Mutex<Cursor>,
    pub(super) held: Mutex<Held>,
}

struct Cursor {
    /// Serves what follows the held run. `None` once it reaches the end.
    next: Option<String>,
    seek: Option<String>,
}

impl ReplayChat {
    /// Opens the full view from the watch page's `token`, at the start of the broadcast.
    pub(super) fn open(sender: Sender, token: &str) -> Result<Self, Error> {
        let send = |request: Request| sender.send(&request).map(Some);
        let (first, _) = open_full_view(&send, token)?.expect("no request stops halfway");
        let mut held = Held::new(0, 0);
        held.append(messages(&first.actions));
        Ok(Self {
            sender,
            cursor: Mutex::new(Cursor {
                next: first.next,
                seek: first.seek,
            }),
            held: Mutex::new(held),
        })
    }

    /// `before` lines at or before broadcast millisecond `at`, and `after` lines after it, of what
    /// one page around it brings.
    pub fn window(&self, at: i32, before: u32, after: u32) -> Result<Lines, Error> {
        let mut cursor = lock(&self.cursor);
        let covered = {
            let held = lock(&self.held);
            held.start() <= at && (at <= held.end() || cursor.next.is_none())
        };
        if !covered {
            let page = self.around(&cursor, at)?;
            let mut held = Held::new(if at > 0 { WITHIN } else { 0 }, at);
            held.append(messages(&page.actions));
            *lock(&self.held) = held;
            cursor.next = page.next;
            cursor.seek = page.seek.or(cursor.seek.take());
        }
        let held = lock(&self.held);
        let position = held.position(at);
        Ok(held.lines(
            position.saturating_sub(before),
            position.saturating_add(after),
            cursor.next.is_some(),
        ))
    }

    /// Lines `from` up to `to`, after reading one page on when they start past what is held, or
    /// one back when they end before it.
    pub fn lines(&self, from: u32, to: u32) -> Result<Lines, Error> {
        let mut cursor = lock(&self.cursor);
        let (first, end, start) = {
            let held = lock(&self.held);
            (held.from(), held.to(), held.start())
        };
        if from >= end
            && let Some(token) = &cursor.next
        {
            let page = self.page(token, lock(&self.held).end())?;
            lock(&self.held).append(messages(&page.actions));
            // A page that leads back to itself ends the replay.
            cursor.next = page.next.filter(|next| Some(next) != cursor.next.as_ref());
        } else if first > 0 && to <= first && start > i32::MIN {
            let page = self.around(&cursor, start)?;
            lock(&self.held).prepend(messages(&page.actions));
        }
        Ok(lock(&self.held).lines(from, to, cursor.next.is_some()))
    }

    /// The page around broadcast millisecond `at`, about half of it before.
    fn around(&self, cursor: &Cursor, at: i32) -> Result<page::Page, Error> {
        let seek = (cursor.seek.as_deref())
            .ok_or_else(|| Error::failed(Failure::Changed, "the replay cannot seek"))?;
        self.page(seek, at)
    }

    fn page(&self, token: &str, at: i32) -> Result<page::Page, Error> {
        let body = self.sender.send(&Request::Replay {
            continuation: token.to_owned(),
            offset_ms: u64::try_from(at).unwrap_or(0),
        })?;
        page::replay(&body).map_err(changed)
    }
}

/// What a page adds, ordered by time.
fn messages(actions: &[Value]) -> Vec<ChatMessage> {
    let mut messages: Vec<_> = (actions.iter())
        .filter_map(|action| {
            let at = offset_ms(action)?;
            #[expect(clippy::cast_possible_truncation, reason = "clamped to i32")]
            let at = at.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            Some(replayed(action, 0, at))
        })
        .flatten()
        .collect();
    messages.sort_by_key(|message| message.at);
    messages
}
