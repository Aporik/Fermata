//! Collects a stream's chat while it runs, from the popout chat page's full "Live chat" view, not
//! Top chat, and reduces it to what the replay lacks once the replay is saved.
//!
//! [`Collector::start`] runs on its own thread until the caller, which knows when the stream
//! ends, calls [`Collector::finish`] or [`Collector::stop`]. Each response's actions are appended
//! to the item's realtime chat, `live_chat.realtime.json`, in the replay's format: one line per
//! served action, wrapped as a replay action whose `videoOffsetTimeMsec` is on the broadcast
//! clock, with `"isLive": true`. A message that arrives twice, as across a reconnect, is written
//! once. Ranges that the collection may have missed, during an outage or between two runs, are
//! saved as the attachment's `gaps`.
//!
//! Polls follow YouTube's `timeoutMs`, not the InnerTube pacer. A network or server error retries
//! the same token after 5, 15, 30, then every 60 seconds. Another 4xx, a changed response, or a
//! limit opens the chat again from its popout page, the last once the context's backoff ends.
//! Signed-in requests share the signed-in context's backoff, as replay chat does. Signed-out ones
//! keep their own, apart from the monitor's. A signed-in collection follows the account's session
//! whenever it opens the chat and every 5 minutes.
//!
//! Times that this computer's clock gives move onto YouTube's by the least delay seen between a
//! message's sending and its arrival. What the Archive could not save waits in memory, and the
//! collection ends after 5 failed saves in a row.

mod merge;
mod store;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

pub use merge::{ReduceError, reduce};
pub use store::{StartError, Store};

pub(crate) use store::Sink;
use store::{ArchiveSink, Claim};

use super::{
    Http, Request, SignedChat, Transport, TransportError, offset_ms, page, timestamp_usec,
};
use crate::archive::{ChannelId, Gap, ItemId};
use crate::diagnostics::{Event, Mode, Poll, PollOutcome, Source};
use crate::youtube::Backoff;
use crate::youtube::account::Account;

/// The stream whose chat to collect.
#[derive(Clone, Debug)]
pub struct Target {
    pub item: ItemId,
    pub video: String,
    /// The broadcast clock's zero (HLS media sequence 0), measured from the stream's HLS program
    /// date-time when available, else the watch page's `startTimestamp`.
    pub start: Timestamp,
    /// Whether every request carries the account's session, as for a members-only or
    /// age-restricted stream.
    pub signed_in: bool,
}

/// Why a collection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Told to finish once the stream ended, after one more fetch.
    Finished,
    /// Told to stop, as when the app quits or sleeps.
    Stopped,
    /// Three looks found no chat on the stream's popout chat page.
    NoChat,
    /// The stream needs a sign-in, and no session signs requests.
    SignedOut,
    /// The Archive could not keep what arrived.
    Storage(String),
    /// The collector's thread panicked.
    Panicked,
}

/// What one collection did.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub ended: Ended,
    /// Lines written, one for each new action.
    pub actions: u64,
    /// Messages those actions added.
    pub messages: u64,
    /// Every gap the attachment records, including earlier runs'.
    pub gaps: Vec<Gap>,
}

/// One request that a collection sent, for the alpha log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Polled {
    pub item: ItemId,
    pub start: Timestamp,
    pub took: Duration,
    /// `None` when no response arrived.
    pub status: Option<u16>,
    pub outcome: PollOutcome,
    /// Actions the response served.
    pub listed: usize,
    /// The end of the backoff that the request's context is in.
    pub backoff_until: Option<Timestamp>,
}

impl Polled {
    /// The `poll` event of the stream's channel, whose YouTube channel ID is `youtube`.
    pub fn event(&self, channel: ChannelId, youtube: String, mode: Mode) -> Event {
        Event::Poll(Poll {
            channel,
            youtube,
            source: Source::LiveChat,
            mode,
            due: self.start,
            start: self.start,
            duration_ms: u64::try_from(self.took.as_millis()).unwrap_or(u64::MAX),
            requests: 1,
            status: self.status,
            outcome: self.outcome,
            listed: self.listed,
            new: Vec::new(),
            backoff_until: self.backoff_until,
            item: Some(self.item),
        })
    }
}

/// A running collection. Dropping it stops it.
///
/// A request in flight is not interrupted, so stopping can wait for it. The collection locks the
/// Archive while it lists the chat or records a gap, so never stop, finish, or drop it while
/// holding the Archive's lock.
pub struct Collector {
    control: Arc<Control>,
    thread: Option<JoinHandle<Report>>,
}

impl Collector {
    /// Starts collecting `target`'s chat into its item, and reports each request to `observe`.
    /// Locks the Archive before the Workspace, briefly, when it lists the chat or records a gap.
    pub fn start(
        target: Target,
        store: Arc<dyn Store>,
        account: Arc<dyn Account + Send>,
        observe: impl FnMut(&Polled) + Send + 'static,
    ) -> Result<Self, StartError> {
        let sink = ArchiveSink::open(store, target.item)?;
        Ok(Self::spawn(
            target,
            Box::new(sink),
            account,
            Box::new(Http::default()),
            Box::new(|session| Box::new(Http::signed_in(session))),
            Config::default(),
            Box::new(observe),
        ))
    }

    pub(crate) fn spawn(
        target: Target,
        mut sink: Box<dyn Sink>,
        account: Arc<dyn Account + Send>,
        anonymous: Box<dyn Transport>,
        signed: SignedChat,
        config: Config,
        mut observe: Box<dyn FnMut(&Polled) + Send>,
    ) -> Self {
        let control = Arc::new(Control::default());
        let thread = thread::spawn({
            let control = Arc::clone(&control);
            move || {
                collect(
                    &target,
                    sink.as_mut(),
                    &*account,
                    anonymous.as_ref(),
                    &signed,
                    &config,
                    &control,
                    observe.as_mut(),
                )
            }
        });
        Self {
            control,
            thread: Some(thread),
        }
    }

    /// The stream ended: fetches once more, saves, and returns.
    pub fn finish(mut self) -> Report {
        self.control.set(Command::Finish);
        self.join()
    }

    /// Saves what arrived and returns without another request.
    pub fn stop(mut self) -> Report {
        self.control.set(Command::Stop);
        self.join()
    }

    /// Whether the collection ended by itself, as when the stream has no chat. [`Self::stop`]
    /// then returns why.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn join(&mut self) -> Report {
        let thread = self.thread.take().expect("a collector joins once");
        thread.join().unwrap_or_else(|_| Report {
            ended: Ended::Panicked,
            actions: 0,
            messages: 0,
            gaps: Vec::new(),
        })
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.control.set(Command::Stop);
            let _: Report = self.join();
        }
    }
}

/// Timing that tests shorten.
pub(crate) struct Config {
    /// The shortest and longest wait between two polls, whatever YouTube asks.
    pub shortest: Duration,
    pub longest: Duration,
    /// The wait when a response asks for none.
    pub usual: Duration,
    /// Waits before each retry after an error. The last one repeats.
    pub retries: [Duration; 4],
    /// The wait before looking again for chat that a page did not show.
    pub no_chat: Duration,
    pub clock: Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            shortest: SHORTEST,
            longest: LONGEST,
            usual: USUAL,
            retries: RETRIES,
            no_chat: Duration::from_secs(30),
            clock: Arc::new(Timestamp::now),
        }
    }
}

/// Timing of a live chat that YouTube serves, as [`Config`] names it.
pub(super) const SHORTEST: Duration = Duration::from_secs(2);
pub(super) const LONGEST: Duration = Duration::from_secs(30);
pub(super) const USUAL: Duration = Duration::from_secs(5);
pub(super) const RETRIES: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// Looks that find no chat before a collection ends.
pub(super) const NO_CHAT_TRIES: u32 = 3;
/// Saves that fail in a row before a collection ends. What did not reach the Archive waits in
/// memory until then.
const STORAGE_TRIES: u32 = 5;
/// How often a signed-in collection asks the account for its session, which may have changed.
const SESSION_CHECK: SignedDuration = SignedDuration::from_mins(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Command {
    #[default]
    Run,
    Finish,
    Stop,
}

#[derive(Default)]
struct Control {
    command: Mutex<Command>,
    changed: Condvar,
}

impl Control {
    fn command(&self) -> Command {
        *lock(&self.command)
    }

    /// Raises the command. A stop is never lowered to a finish.
    fn set(&self, command: Command) {
        let mut current = lock(&self.command);
        *current = (*current).max(command);
        self.changed.notify_all();
    }

    /// Waits `duration`, or less when told to finish or stop. Returns the command then.
    fn wait(&self, duration: Duration) -> Command {
        let until = Instant::now() + duration;
        let mut command = lock(&self.command);
        while *command == Command::Run {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            command = self
                .changed
                .wait_timeout(command, left)
                .expect("mutex poisoned")
                .0;
        }
        *command
    }
}

/// Why a request got no usable response.
#[derive(Debug)]
enum Fail {
    /// A network or server error. The same token may still work.
    Network,
    /// Another 4xx, or a response that lacked what collection needs.
    Rejected,
    /// HTTP 429, or the context was already backing off.
    Limited,
    /// A signed-in request came back signed out, or the session cannot sign requests.
    Expired,
    /// The popout page shows no chat, or no full view of it.
    NoChat,
}

#[expect(clippy::too_many_arguments, reason = "one collection's whole context")]
fn collect(
    target: &Target,
    sink: &mut dyn Sink,
    account: &dyn Account,
    anonymous: &dyn Transport,
    signed: &SignedChat,
    config: &Config,
    control: &Control,
    observe: &mut dyn FnMut(&Polled),
) -> Report {
    let mut run = Run {
        target,
        config,
        account,
        anonymous,
        signed,
        observe,
        backoff: Mutex::default(),
        session: None,
        session_checked: None,
        renewed: false,
        continuation: None,
        seen: HashSet::new(),
        gaps: Vec::new(),
        pending: None,
        last_success: None,
        started: 0.0,
        ahead: None,
        unwritten: Vec::new(),
        unsaved: false,
        covered: Vec::new(),
        needs_newline: false,
        failures: 0,
        no_chat: 0,
        storage_failures: 0,
        actions: 0,
        messages: 0,
    };
    run.started = run.local((config.clock)());
    let ended = match run.resume(sink) {
        Ok(()) => run.run(sink, control),
        Err(ended) => ended,
    };
    let now = run.local((config.clock)());
    if let Some(from) = run.pending {
        run.unsaved |= add_gap(&mut run.gaps, from, now);
    }
    let ended = match (run.write(sink), ended) {
        (Err(error), Ended::Finished | Ended::Stopped) => Ended::Storage(error),
        (_, ended) => ended,
    };
    Report {
        ended,
        actions: run.actions,
        messages: run.messages,
        gaps: run.gaps,
    }
}

struct Run<'a> {
    target: &'a Target,
    config: &'a Config,
    account: &'a dyn Account,
    anonymous: &'a dyn Transport,
    signed: &'a SignedChat,
    observe: &'a mut dyn FnMut(&Polled),
    /// The anonymous context's backoff, which this collection keeps for itself.
    backoff: Mutex<Backoff>,
    session: Option<(u64, Box<dyn Transport>)>,
    /// When the account last said which session signs requests.
    session_checked: Option<Timestamp>,
    /// Whether the account refreshed an expired session since the last response, so another
    /// expiry in a row ends the collection.
    renewed: bool,
    continuation: Option<String>,
    /// Keys of the actions written, so a repeated one is written once.
    seen: HashSet<String>,
    gaps: Vec<Gap>,
    /// The start of a range that may be missing, from the last success before an outage or the
    /// newest line of an earlier run, until a response shows where chat continues.
    pending: Option<f64>,
    /// When the last response arrived, on the broadcast clock.
    last_success: Option<f64>,
    /// When this run started, on the broadcast clock.
    started: f64,
    /// How far this computer's clock runs ahead of YouTube's, at most: the least time between
    /// sending and receiving any message, which also holds the shortest delivery.
    ahead: Option<f64>,
    /// Lines that did not reach the Archive yet.
    unwritten: Vec<u8>,
    /// Whether `gaps` changed since the Archive last saved them. They are saved before
    /// `unwritten`, since a later run finds gaps only from the newest line onward.
    unsaved: bool,
    /// Ranges that a fresh view served whole, taken out of `gaps` once its lines are written.
    covered: Vec<Gap>,
    /// An earlier run's last line was cut short, so the next write starts a new line.
    needs_newline: bool,
    failures: u32,
    no_chat: u32,
    storage_failures: u32,
    actions: u64,
    messages: u64,
}

impl Run<'_> {
    /// Takes what earlier runs wrote, and signs in when the target needs it.
    fn resume(&mut self, sink: &mut dyn Sink) -> Result<(), Ended> {
        let (existing, gaps) = sink.existing().map_err(Ended::Storage)?;
        self.gaps = gaps;
        let mut newest = None::<i64>;
        for line in existing.split(|byte| *byte == b'\n') {
            let Ok(line) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            for action in inner_actions(&line) {
                self.seen.insert(key(action));
            }
            if let Some(offset) = offset_ms(&line) {
                newest = Some(newest.map_or(offset, |newest| newest.max(offset)));
            }
        }
        #[expect(clippy::cast_precision_loss, reason = "milliseconds of one broadcast")]
        let newest = newest.map(|ms| ms as f64 / 1000.0);
        self.pending = newest;
        self.needs_newline = existing.last().is_some_and(|byte| *byte != b'\n');
        self.check_session()
    }

    /// Takes the account's current session, which may have changed since the last look.
    fn check_session(&mut self) -> Result<(), Ended> {
        if !self.target.signed_in {
            return Ok(());
        }
        let session = self.account.session().ok_or(Ended::SignedOut)?;
        if self
            .session
            .as_ref()
            .is_none_or(|(id, _)| *id != session.id)
        {
            self.session = Some((session.id, (self.signed)(&session)));
        }
        self.session_checked = Some((self.config.clock)());
        Ok(())
    }

    fn run(&mut self, sink: &mut dyn Sink, control: &Control) -> Ended {
        loop {
            let command = control.command();
            if command == Command::Stop {
                return Ended::Stopped;
            }
            let now = (self.config.clock)();
            let due = (self.session_checked)
                .is_some_and(|checked| now.duration_since(checked) >= SESSION_CHECK);
            if (self.continuation.is_none() || due)
                && let Err(ended) = self.check_session()
            {
                return ended;
            }
            let fresh = self.continuation.is_none();
            let fetched = match self.continuation.clone() {
                None => self.open(control).transpose(),
                Some(continuation) => Some(self.fetch(Request::Live { continuation })),
            };
            let wait = match fetched {
                None => return Ended::Stopped,
                Some(Ok((page, received))) => self.accept(page, received, fresh),
                Some(Err(fail)) => match self.failed(fail) {
                    Ok(wait) => wait,
                    Err(ended) => return ended,
                },
            };
            if let Err(error) = self.write(sink) {
                self.storage_failures += 1;
                if self.storage_failures >= STORAGE_TRIES {
                    return Ended::Storage(error);
                }
            } else {
                self.storage_failures = 0;
            }
            if command == Command::Finish {
                return Ended::Finished;
            }
            if control.wait(wait) == Command::Stop {
                return Ended::Stopped;
            }
        }
    }

    /// Opens the full view from the popout page, and returns its first response, or `None` when
    /// told to stop in between.
    fn open(&mut self, control: &Control) -> Result<Option<(page::Live, f64)>, Fail> {
        let (popout, _) = self.fetch(Request::LivePopout {
            video: self.target.video.clone(),
        })?;
        let full = page::other_view(&popout.views).ok_or(Fail::NoChat)?;
        if control.command() == Command::Stop {
            return Ok(None);
        }
        let (first, received) = self.fetch(Request::Live {
            continuation: full.continuation.clone(),
        })?;
        if first.opened(full) {
            Ok(Some((first, received)))
        } else {
            Err(Fail::Rejected)
        }
    }

    /// Sends one request, reads its response, and reports both. Returns when the response
    /// arrived by this computer's clock.
    fn fetch(&mut self, request: Request) -> Result<(page::Live, f64), Fail> {
        let start = (self.config.clock)();
        let timer = Instant::now();
        let signed_in = self.session.is_some();
        let backoff = match &self.session {
            Some(_) => self.account.backoff(),
            None => &self.backoff,
        };
        let transport = match &self.session {
            Some((_, transport)) => transport.as_ref(),
            None => self.anonymous,
        };
        if lock(backoff).until(start).is_some() {
            return Err(Fail::Limited);
        }
        let sent = transport.send(&request);
        match &sent {
            Ok(_) => lock(backoff).succeeded(start),
            Err(TransportError::Status(429)) => {
                lock(backoff).throttled((self.config.clock)());
            }
            Err(_) => {}
        }
        let (status, result) = match sent {
            Err(TransportError::HeldBack) => return Err(Fail::Limited),
            Err(TransportError::Unsigned) => return Err(Fail::Expired),
            Err(TransportError::Network(_)) => (None, Err(Fail::Network)),
            Err(TransportError::Status(status)) => (
                Some(status),
                Err(match status {
                    429 => Fail::Limited,
                    401 if signed_in => Fail::Expired,
                    400..=499 => Fail::Rejected,
                    _ => Fail::Network,
                }),
            ),
            Ok(body) => (
                Some(200),
                match request {
                    Request::LivePopout { .. } => page::live_popout(&body)
                        .map_err(|_| Fail::Rejected)
                        .and_then(|page| page.ok_or(Fail::NoChat)),
                    Request::Live { .. } => page::live(&body).map_err(|_| Fail::Rejected),
                    request => unreachable!("a live collection sent {request:?}"),
                }
                .and_then(|page| {
                    if page.logged_out && signed_in {
                        Err(Fail::Expired)
                    } else {
                        Ok(page)
                    }
                }),
            ),
        };
        let received = (self.config.clock)();
        let outcome = match &result {
            Ok(page) if page.actions.is_empty() => PollOutcome::Empty,
            Ok(_) => PollOutcome::Ok,
            Err(Fail::Limited) => PollOutcome::Throttled,
            Err(Fail::Network | Fail::Expired) => PollOutcome::Network,
            Err(Fail::Rejected) => PollOutcome::Parse,
            Err(Fail::NoChat) => PollOutcome::Absent,
        };
        (self.observe)(&Polled {
            item: self.target.item,
            start,
            took: timer.elapsed(),
            status,
            outcome,
            listed: result.as_ref().map_or(0, |page| page.actions.len()),
            backoff_until: lock(backoff).until(received),
        });
        result.map(|page| (page, self.seconds_at(received)))
    }

    /// Takes a response's new actions and decides where chat continues. Returns the wait before
    /// the next poll.
    fn accept(&mut self, page: page::Live, received: f64, fresh: bool) -> Duration {
        let sent: Vec<f64> = (page.actions.iter())
            .filter_map(timestamp_usec)
            .map(|usec| self.seconds(usec))
            .collect();
        for sent in &sent {
            let ahead = received - sent;
            self.ahead = Some(self.ahead.map_or(ahead, |least| least.min(ahead)));
        }
        let received = received - self.ahead.unwrap_or(0.0);
        let oldest = sent.iter().copied().reduce(f64::min);
        for action in &page.actions {
            if !self.seen.insert(key(action)) {
                continue;
            }
            let offset = timestamp_usec(action).map_or(
                received * 1000.0,
                #[expect(clippy::cast_precision_loss, reason = "microseconds of one broadcast")]
                |usec| (usec - self.target.start.as_microsecond()) as f64 / 1000.0,
            );
            #[expect(
                clippy::cast_possible_truncation,
                reason = "milliseconds of one broadcast"
            )]
            let line = json!({
                "replayChatItemAction": {
                    "actions": [action],
                    "videoOffsetTimeMsec": (offset.round() as i64).to_string(),
                },
                "isLive": true,
            });
            serde_json::to_writer(&mut self.unwritten, &line).expect("a JSON value serializes");
            self.unwritten.push(b'\n');
            self.actions += 1;
            self.messages += u64::from(merge::message_id(action).is_some());
        }
        let mut reopen = false;
        // A fresh view starts at the oldest message it still serves. A token that answers after
        // an outage may have skipped what came before its oldest message, and a fresh view may
        // still serve some of that.
        if let Some(from) = self.pending.take()
            && (fresh || oldest.is_none_or(|oldest| oldest > from))
        {
            self.unsaved |= add_gap(&mut self.gaps, from, oldest.unwrap_or(received));
            reopen = !fresh;
        }
        if fresh && let Some(oldest) = oldest {
            self.covered.push(Gap {
                from: oldest,
                to: received,
            });
        }
        self.last_success = Some(received);
        self.failures = 0;
        self.no_chat = 0;
        self.renewed = false;
        self.continuation = if reopen { None } else { page.next };
        if self.continuation.is_none() {
            // Chat that arrives before a fresh view opens may be missed.
            self.pending = Some(received);
        }
        let asked = page
            .timeout_ms
            .map_or(self.config.usual, Duration::from_millis);
        asked.clamp(self.config.shortest, self.config.longest)
    }

    /// Saves changed gaps, then appends the unwritten lines, then takes out what a fresh view
    /// covered. What fails stays to be saved by the next call.
    fn write(&mut self, sink: &mut dyn Sink) -> Result<(), String> {
        let at = (self.config.clock)();
        if self.unsaved {
            sink.save(&self.gaps, at)?;
            self.unsaved = false;
        }
        if !self.unwritten.is_empty() {
            if std::mem::take(&mut self.needs_newline) {
                self.unwritten.insert(0, b'\n');
            }
            if let Err(error) = sink.append(&self.unwritten, &self.gaps, at) {
                // Part of it may be written, so the retry starts a new line.
                if self.unwritten.first() != Some(&b'\n') {
                    self.unwritten.insert(0, b'\n');
                }
                return Err(error);
            }
            self.unwritten.clear();
        }
        for covered in std::mem::take(&mut self.covered) {
            self.unsaved |= remove_gap(&mut self.gaps, covered);
        }
        if self.unsaved {
            sink.save(&self.gaps, at)?;
            self.unsaved = false;
        }
        Ok(())
    }

    /// Decides what follows a failed request. Returns the wait before trying again.
    fn failed(&mut self, fail: Fail) -> Result<Duration, Ended> {
        self.pending
            .get_or_insert(self.last_success.unwrap_or(self.started));
        let retry = |failures: &mut u32, retries: &[Duration; 4]| {
            *failures += 1;
            retries[(*failures as usize - 1).min(retries.len() - 1)]
        };
        match fail {
            Fail::Network => Ok(retry(&mut self.failures, &self.config.retries)),
            Fail::Rejected => {
                self.continuation = None;
                Ok(retry(&mut self.failures, &self.config.retries))
            }
            Fail::Limited => {
                self.continuation = None;
                let backoff = match &self.session {
                    Some(_) => self.account.backoff(),
                    None => &self.backoff,
                };
                let now = (self.config.clock)();
                let left = lock(backoff).until(now).map_or(Duration::ZERO, |until| {
                    until.duration_since(now).unsigned_abs()
                });
                Ok(left.max(self.config.shortest))
            }
            Fail::NoChat => {
                self.continuation = None;
                self.no_chat += 1;
                if self.no_chat >= NO_CHAT_TRIES {
                    Err(Ended::NoChat)
                } else {
                    Ok(self.config.no_chat)
                }
            }
            Fail::Expired => {
                self.continuation = None;
                let Some((id, _)) = &self.session else {
                    return Err(Ended::SignedOut);
                };
                if self.renewed || !self.account.expired(*id) {
                    return Err(Ended::SignedOut);
                }
                self.renewed = true;
                self.check_session()?;
                Ok(Duration::ZERO)
            }
        }
    }

    fn seconds(&self, usec: i64) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "microseconds of one broadcast")]
        let seconds = (usec - self.target.start.as_microsecond()) as f64 / 1e6;
        seconds
    }

    fn seconds_at(&self, at: Timestamp) -> f64 {
        self.seconds(at.as_microsecond())
    }

    /// `at` by this computer's clock, moved onto YouTube's.
    fn local(&self, at: Timestamp) -> f64 {
        self.seconds_at(at) - self.ahead.unwrap_or(0.0)
    }
}

/// Adds the range from `from` to `to`, merged with any gap it touches. Returns whether the gaps
/// changed.
fn add_gap(gaps: &mut Vec<Gap>, from: f64, to: f64) -> bool {
    if to <= from {
        return false;
    }
    let before = gaps.clone();
    gaps.push(Gap { from, to });
    gaps.sort_by(|a, b| a.from.total_cmp(&b.from));
    let mut merged: Vec<Gap> = Vec::with_capacity(gaps.len());
    for gap in gaps.drain(..) {
        match merged.last_mut() {
            Some(last) if gap.from <= last.to => last.to = last.to.max(gap.to),
            _ => merged.push(gap),
        }
    }
    *gaps = merged;
    *gaps != before
}

/// Takes `covered` out of the gaps. Returns whether the gaps changed.
fn remove_gap(gaps: &mut Vec<Gap>, covered: Gap) -> bool {
    let before = gaps.clone();
    *gaps = (before.iter())
        .flat_map(|gap| {
            [
                Gap {
                    from: gap.from,
                    to: gap.to.min(covered.from),
                },
                Gap {
                    from: gap.from.max(covered.to),
                    to: gap.to,
                },
            ]
        })
        .filter(|gap| gap.to > gap.from)
        .collect();
    *gaps != before
}

/// What identifies an action across responses: the ID of the message it adds, or else its
/// whole text without the tracking that differs between responses.
fn key(action: &Value) -> String {
    if let Some(id) = merge::message_id(action) {
        return format!("message {id}");
    }
    match action.as_object() {
        Some(fields) => {
            let mut fields = fields.clone();
            fields.remove("clickTrackingParams");
            Value::Object(fields).to_string()
        }
        None => action.to_string(),
    }
}

/// The served actions that one line wraps.
fn inner_actions(line: &Value) -> &[Value] {
    line.pointer("/replayChatItemAction/actions")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
