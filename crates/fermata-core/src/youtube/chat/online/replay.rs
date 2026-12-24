//! The replay of a broadcast that ended, read a page at a time around the player's position.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use serde_json::Value;

use super::Sender;
use super::held::{Held, Lines};
use crate::lock;
use crate::youtube::chat::live::RETRIES;
use crate::youtube::chat::playback::{ChatMessage, replayed};
use crate::youtube::chat::{
    Error, Failure, Request, changed, clock_ms, offset_ms, open_full_view, page,
};

pub struct ReplayChat {
    sender: Sender,
    video: String,
    /// Held while a request runs.
    cursor: Mutex<Cursor>,
    pub(super) held: Mutex<Held>,
    /// Counts the windows asked for, of which only the newest is worth a request.
    windows: AtomicU32,
}

struct Cursor {
    /// Serves what follows the held run. `None` once it reaches the end.
    next: Option<String>,
    /// Serves the page around any position. `None` opens the replay again.
    seek: Option<String>,
    failures: usize,
    /// Nothing is sent before, after a failure.
    due: Instant,
}

impl ReplayChat {
    /// Opens the full view from the watch page's `token`, at the start of the broadcast.
    pub(super) fn open(sender: Sender, video: &str, token: &str) -> Result<Self, Error> {
        let first = view(&sender, token)?;
        let mut held = Held::replay(0);
        held.append(messages(&first.actions));
        Ok(Self {
            sender,
            video: video.to_owned(),
            cursor: Mutex::new(Cursor {
                next: first.next,
                seek: first.seek,
                failures: 0,
                due: Instant::now(),
            }),
            held: Mutex::new(held),
            windows: AtomicU32::new(0),
        })
    }

    /// `before` lines at or before broadcast millisecond `at`, and `after` lines after it, of what
    /// one page around it brings. Fails when a newer window was asked for meanwhile.
    pub fn window(&self, at: i32, before: u32, after: u32) -> Result<Lines, Error> {
        let turn = self.windows.fetch_add(1, Ordering::Relaxed) + 1;
        let mut cursor = lock(&self.cursor);
        if turn != self.windows.load(Ordering::Relaxed) {
            return Err(Error::failed(
                Failure::Network,
                "a newer window replaced it",
            ));
        }
        let covered = {
            let held = lock(&self.held);
            (held.begins() || held.start() <= at) && (at <= held.end() || cursor.next.is_none())
        };
        if !covered {
            let page = self.around(&mut cursor, at)?;
            let mut held = Held::replay(at);
            held.append(messages(&page.actions));
            *lock(&self.held) = held;
            cursor.next = page.next;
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
        let (first, end, begins, start_ms, end_ms) = {
            let held = lock(&self.held);
            (
                held.from(),
                held.to(),
                held.begins(),
                held.start(),
                held.end(),
            )
        };
        if from >= end
            && let Some(token) = cursor.next.clone()
        {
            let page = self.page(&mut cursor, &token, end_ms)?;
            lock(&self.held).append(messages(&page.actions));
            // A page that leads back to itself ends the replay.
            cursor.next = page.next.filter(|next| *next != token);
        } else if !begins && to <= first {
            let page = self.around(&mut cursor, start_ms)?;
            lock(&self.held).prepend(messages(&page.actions));
        }
        Ok(lock(&self.held).lines(from, to, cursor.next.is_some()))
    }

    /// Lets a test go on after a failure.
    #[cfg(test)]
    pub(super) fn wait_over(&self) {
        lock(&self.cursor).due = Instant::now();
    }

    /// The page around broadcast millisecond `at`, about half of it before.
    fn around(&self, cursor: &mut Cursor, at: i32) -> Result<page::Page, Error> {
        if cursor.seek.is_none() {
            cursor.seek = Self::attempt(cursor, || self.open_again())?;
        }
        let seek = (cursor.seek.clone())
            .ok_or_else(|| Error::failed(Failure::Changed, "the replay cannot seek"))?;
        let page = self.page(cursor, &seek, at);
        if let Err(Error::Failed {
            failure: Failure::Rejected,
            ..
        }) = &page
        {
            cursor.seek = None;
        }
        page
    }

    /// The token that seeks, from the watch page on.
    fn open_again(&self) -> Result<Option<String>, Error> {
        let html = self.sender.send(&Request::Watch {
            video: self.video.clone(),
        })?;
        match page::watch(&html).map_err(changed)?.chat {
            page::Chat::Replay(token) => Ok(view(&self.sender, &token)?.seek),
            _ => Err(Error::failed(Failure::NoReplay, "the replay is gone")),
        }
    }

    fn page(&self, cursor: &mut Cursor, token: &str, at: i32) -> Result<page::Page, Error> {
        Self::attempt(cursor, || {
            let body = self.sender.send(&Request::Replay {
                continuation: token.to_owned(),
                offset_ms: u64::try_from(at).unwrap_or(0),
            })?;
            page::replay(&body).map_err(changed)
        })
    }

    /// Runs `request` unless one failed just before. The wait grows with each failure in a row.
    fn attempt<T>(
        cursor: &mut Cursor,
        request: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        if Instant::now() < cursor.due {
            return Err(Error::failed(Failure::Network, "waiting to try again"));
        }
        let result = request();
        if result.is_ok() {
            cursor.failures = 0;
        } else {
            cursor.due = Instant::now() + RETRIES[cursor.failures.min(RETRIES.len() - 1)];
            cursor.failures += 1;
        }
        result
    }
}

/// The first page of the full view.
fn view(sender: &Sender, token: &str) -> Result<page::Page, Error> {
    let send = |request: Request| sender.send(&request).map(Some);
    let (first, _) = open_full_view(&send, token)?.expect("no request stops halfway");
    Ok(first)
}

/// What a page adds, ordered by time.
fn messages(actions: &[Value]) -> Vec<ChatMessage> {
    let mut messages: Vec<_> = (actions.iter())
        .filter_map(|action| Some(replayed(action, 0, clock_ms(offset_ms(action)?))))
        .flatten()
        .collect();
    messages.sort_by_key(|message| message.at);
    messages
}
