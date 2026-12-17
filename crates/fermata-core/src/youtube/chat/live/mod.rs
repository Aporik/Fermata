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
//! keep their own, apart from the monitor's.

mod merge;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Value, json};

pub use merge::{ReduceError, reduce};

use super::{Http, Request, SignedChat, Transport, TransportError, page};
use crate::archive::{
    self, Archive, Attachment, AttachmentKind, ChannelId, ChatMode, ChatSource, ChatView, Gap,
    ItemId,
};
use crate::diagnostics::{Event, Mode, Poll, PollOutcome, Source};
use crate::import::sidecar::Names;
use crate::index::Workspace;
use crate::youtube::Backoff;
use crate::youtube::account::Account;

/// The stream whose chat to collect.
#[derive(Clone, Debug)]
pub struct Target {
    pub item: ItemId,
    pub video: String,
    /// The stream's actual start, `release_timestamp`, from which the broadcast clock counts.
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
pub struct Collector {
    control: Arc<Control>,
    thread: Option<JoinHandle<Report>>,
}

impl Collector {
    /// Starts collecting `target`'s chat into its item, and reports each request to `observe`.
    /// Locks `archive` before `workspace`, briefly, when it lists the chat or records a gap.
    pub fn start(
        target: Target,
        archive: Arc<Mutex<Archive>>,
        workspace: Arc<Mutex<Workspace>>,
        account: Arc<dyn Account + Send>,
        observe: impl FnMut(&Polled) + Send + 'static,
    ) -> archive::Result<Self> {
        let sink = ArchiveSink::open(archive, workspace, target.item)?;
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
            shortest: Duration::from_secs(2),
            longest: Duration::from_secs(30),
            usual: Duration::from_secs(5),
            retries: [5, 15, 30, 60].map(Duration::from_secs),
            no_chat: Duration::from_secs(30),
            clock: Arc::new(Timestamp::now),
        }
    }
}

/// Looks that find no chat before a collection ends.
const NO_CHAT_TRIES: u32 = 3;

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

/// Where a collection keeps its lines and gaps.
pub(crate) trait Sink: Send {
    /// What earlier collections of the item wrote, and the gaps they saved.
    fn existing(&mut self) -> Result<(Vec<u8>, Vec<Gap>), String>;

    /// Appends complete lines durably, and lists the file with `gaps` when it is new.
    fn append(&mut self, lines: &[u8], gaps: &[Gap], at: Timestamp) -> Result<(), String>;

    /// Saves `gaps` once the file is listed.
    fn save(&mut self, gaps: &[Gap], at: Timestamp) -> Result<(), String>;
}

/// The item's realtime chat in the Archive. It is written in the item folder, since it cannot be
/// fetched again, and listed once its first line arrives.
struct ArchiveSink {
    archive: Arc<Mutex<Archive>>,
    workspace: Arc<Mutex<Workspace>>,
    item: ItemId,
    file: String,
    /// Set once the file is listed.
    path: Option<PathBuf>,
    gaps: Vec<Gap>,
}

impl ArchiveSink {
    const NAME: &str = "live_chat.realtime";

    fn open(
        archive: Arc<Mutex<Archive>>,
        workspace: Arc<Mutex<Workspace>>,
        item: ItemId,
    ) -> archive::Result<Self> {
        let (file, path, gaps) = {
            let archive = lock(&archive);
            let folder = archive.item_folder(item)?;
            let record = &archive.catalog().items[&item].record;
            let listed = record.attachments().iter().find_map(|attachment| {
                let chat = attachment.chat.as_ref()?;
                (chat.mode == ChatMode::Realtime).then_some((attachment, chat))
            });
            match listed {
                Some((attachment, chat)) => (
                    attachment.file.clone(),
                    Some(folder.join(&attachment.file)),
                    chat.gaps.clone(),
                ),
                None => {
                    let occupied = archive::folder_names(&folder)?;
                    let taken = (occupied.iter().map(String::as_str))
                        .chain(record.attachments().iter().map(|a| a.file.as_str()));
                    let file = Names::taken(taken).next_named(Self::NAME, "json");
                    (file, None, Vec::new())
                }
            }
        };
        Ok(Self {
            archive,
            workspace,
            item,
            file,
            path,
            gaps,
        })
    }

    fn source(gaps: &[Gap], at: Timestamp) -> ChatSource {
        ChatSource {
            mode: ChatMode::Realtime,
            view: ChatView::Full,
            at,
            gaps: gaps.to_vec(),
        }
    }

    /// Lists the file with its first lines.
    fn list(&mut self, lines: &[u8], gaps: &[Gap], at: Timestamp) -> Result<PathBuf, String> {
        let mut archive = lock(&self.archive);
        let staged = archive
            .stage_attachment(Attachment {
                file: self.file.clone(),
                kind: AttachmentKind::LiveChat,
                chat: Some(Self::source(gaps, at)),
            })
            .map_err(|error| error.to_string())?;
        let path = staged.path();
        write_synced(&mut File::create(path).map_err(at_path(path))?, lines)
            .map_err(at_path(path))?;
        let _: archive::Saved = archive
            .update_item(
                self.item,
                None,
                std::slice::from_ref(&staged),
                &mut lock(&self.workspace),
                |_| {},
            )
            .map_err(|error| error.to_string())?;
        archive
            .item_folder(self.item)
            .map(|folder| folder.join(&self.file))
            .map_err(|error| error.to_string())
    }
}

impl Sink for ArchiveSink {
    fn existing(&mut self) -> Result<(Vec<u8>, Vec<Gap>), String> {
        let Some(path) = &self.path else {
            return Ok((Vec::new(), Vec::new()));
        };
        match fs::read(path) {
            Ok(bytes) => Ok((bytes, self.gaps.clone())),
            Err(error) => Err(at_path(path)(error)),
        }
    }

    fn append(&mut self, lines: &[u8], gaps: &[Gap], at: Timestamp) -> Result<(), String> {
        match &self.path {
            Some(path) => File::options()
                .append(true)
                .open(path)
                .and_then(|mut file| write_synced(&mut file, lines))
                .map_err(at_path(path)),
            None => {
                self.path = Some(self.list(lines, gaps, at)?);
                self.gaps = gaps.to_vec();
                Ok(())
            }
        }
    }

    fn save(&mut self, gaps: &[Gap], at: Timestamp) -> Result<(), String> {
        if self.path.is_none() {
            return Ok(());
        }
        let mut listed = false;
        let _: archive::Saved = lock(&self.archive)
            .update_item(self.item, None, &[], &mut lock(&self.workspace), |item| {
                listed = item.set_chat(&self.file, Self::source(gaps, at));
            })
            .map_err(|error| error.to_string())?;
        if !listed {
            return Err(format!("the item no longer lists {}", self.file));
        }
        self.gaps = gaps.to_vec();
        Ok(())
    }
}

fn write_synced(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_data()
}

fn at_path(path: &std::path::Path) -> impl FnOnce(io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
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
        renewed: false,
        continuation: None,
        seen: HashSet::new(),
        gaps: Vec::new(),
        pending: None,
        last_success: None,
        needs_newline: false,
        failures: 0,
        no_chat: 0,
        actions: 0,
        messages: 0,
    };
    let ended = match run.resume(sink) {
        Ok(()) => run.run(sink, control),
        Err(ended) => ended,
    };
    let now = run.seconds_at((config.clock)());
    if let Some(from) = run.pending {
        add_gap(&mut run.gaps, from, now);
    }
    let ended = match (sink.save(&run.gaps, (config.clock)()), ended) {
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
    /// Whether the account refreshed an expired session since the last response, so another
    /// expiry in a row ends the collection.
    renewed: bool,
    continuation: Option<String>,
    /// Keys of the actions written, so a repeated one is written once.
    seen: HashSet<String>,
    gaps: Vec<Gap>,
    /// The start of a range that may be missing, from the last success before an outage or the
    /// newest line of an earlier run, until a fresh view shows where chat continues.
    pending: Option<f64>,
    /// When the last response arrived, on the broadcast clock.
    last_success: Option<f64>,
    /// An earlier run's last line was cut short, so the next write starts a new line.
    needs_newline: bool,
    failures: u32,
    no_chat: u32,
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
            if let Some(offset) = merge::offset_ms(&line) {
                newest = Some(newest.map_or(offset, |newest| newest.max(offset)));
            }
        }
        #[expect(clippy::cast_precision_loss, reason = "milliseconds of one broadcast")]
        let newest = newest.map(|ms| ms as f64 / 1000.0);
        self.pending = newest;
        self.needs_newline = existing.last().is_some_and(|byte| *byte != b'\n');
        if self.target.signed_in {
            let session = self.account.session().ok_or(Ended::SignedOut)?;
            self.session = Some((session.id, (self.signed)(&session)));
        }
        Ok(())
    }

    fn run(&mut self, sink: &mut dyn Sink, control: &Control) -> Ended {
        loop {
            let command = control.command();
            if command == Command::Stop {
                return Ended::Stopped;
            }
            let fresh = self.continuation.is_none();
            let fetched = match self.continuation.clone() {
                None => self.open(),
                Some(continuation) => self.fetch(Request::Live { continuation }),
            };
            let wait = match fetched {
                Ok((page, received)) => match self.accept(sink, page, received, fresh) {
                    Ok(wait) => wait,
                    Err(error) => return Ended::Storage(error),
                },
                Err(fail) => match self.failed(fail) {
                    Ok(wait) => wait,
                    Err(ended) => return ended,
                },
            };
            if command == Command::Finish {
                return Ended::Finished;
            }
            if control.wait(wait) == Command::Stop {
                return Ended::Stopped;
            }
        }
    }

    /// Opens the full view from the popout page, and returns its first response.
    fn open(&mut self) -> Result<(page::Live, f64), Fail> {
        let (popout, _) = self.fetch(Request::LivePopout {
            video: self.target.video.clone(),
        })?;
        let full = page::other_view(&popout.views).ok_or(Fail::NoChat)?;
        let title = full.title.clone();
        let (first, received) = self.fetch(Request::Live {
            continuation: full.continuation.clone(),
        })?;
        // A response without a menu cannot say, but one with a menu must select the full view.
        if !first.views.is_empty() && !page::shows(&first.views, &title) {
            return Err(Fail::Rejected);
        }
        Ok((first, received))
    }

    /// Sends one request, reads its response, and reports both.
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

    /// Writes a response's new actions and decides where chat continues. Returns the wait before
    /// the next poll.
    fn accept(
        &mut self,
        sink: &mut dyn Sink,
        page: page::Live,
        received: f64,
        fresh: bool,
    ) -> Result<Duration, String> {
        let oldest = (page.actions.iter())
            .filter_map(merge::timestamp_usec)
            .min()
            .map(|usec| self.seconds(usec));
        let mut lines = Vec::new();
        for action in &page.actions {
            if !self.seen.insert(key(action)) {
                continue;
            }
            let offset = merge::timestamp_usec(action).map_or(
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
            serde_json::to_writer(&mut lines, &line).expect("a JSON value serializes");
            lines.push(b'\n');
            self.actions += 1;
            self.messages += u64::from(merge::message_id(action).is_some());
        }
        let mut gaps_changed = false;
        let mut reopen = false;
        if let Some(from) = self.pending {
            if fresh {
                // A fresh view starts at the oldest message it still serves.
                gaps_changed = add_gap(&mut self.gaps, from, oldest.unwrap_or(received));
                self.pending = None;
            } else if oldest.is_some_and(|oldest| oldest <= from) {
                // The token kept every message across the outage.
                self.pending = None;
            } else {
                // The token may have skipped messages, so a fresh view shows the newest ones.
                reopen = true;
            }
        }
        let at = (self.config.clock)();
        // A gap is saved before the lines after it, since a later run finds gaps only from the
        // newest line onward.
        if gaps_changed {
            sink.save(&self.gaps, at)?;
        }
        if !lines.is_empty() {
            if std::mem::take(&mut self.needs_newline) {
                lines.insert(0, b'\n');
            }
            sink.append(&lines, &self.gaps, at)?;
        }
        self.last_success = Some(received);
        self.failures = 0;
        self.no_chat = 0;
        self.renewed = false;
        self.continuation = if reopen { None } else { page.next };
        let asked = page
            .timeout_ms
            .map_or(self.config.usual, Duration::from_millis);
        Ok(asked.clamp(self.config.shortest, self.config.longest))
    }

    /// Decides what follows a failed request. Returns the wait before trying again.
    fn failed(&mut self, fail: Fail) -> Result<Duration, Ended> {
        if let Some(last) = self.last_success {
            self.pending.get_or_insert(last);
        }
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
                let session = self.account.session().ok_or(Ended::SignedOut)?;
                self.session = Some((session.id, (self.signed)(&session)));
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

/// What identifies an action across responses: the ID of the message it adds, or else its
/// whole text.
fn key(action: &Value) -> String {
    match merge::message_id(action) {
        Some(id) => format!("message {id}"),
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
