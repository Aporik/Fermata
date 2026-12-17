//! Records live streams for `record` jobs, whether automation is on or not.
//!
//! One supervisor thread watches each waiting job's stream on the cadence of [`plan`], through
//! the InnerTube pacer that the monitor shares, and starts a recording thread once a probe says
//! live. A recording thread holds yt-dlp's updates back, records the stream and its chat,
//! finalizes the parts into versions, ends the job, and queues the item's `promote` job, which
//! P21b runs. Quitting stops every recording and leaves its parts for the next launch, whose
//! supervisor resumes them.

mod plan;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fermata_core::MediaKind;
use fermata_core::archive::{ItemId, Provider};
use fermata_core::diagnostics::{
    Event, LiveVerdict, Mode as LogMode, PartStop, Poll, PollOutcome, Recording, RecordingEnd,
    RecordingEvent, Source,
};
use fermata_core::live::jobs::{self as live_jobs, Ending};
use fermata_core::live::{self, Airing, Capture, Control, Probe, Probed, Prober, Status, Unknown};
use fermata_core::monitor::Mode;
use fermata_core::queue::{self, Job, Purpose};
use fermata_core::youtube::Backoff;
use fermata_core::youtube::account::{Account as SaveAccount, Session};
use fermata_core::youtube::catalog::members::SignedIn;
use fermata_core::youtube::chat::live::{Collector, Store, Target as ChatTarget};
use fermata_core::youtube::download::Quality;
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel as Events;
use tauri::{AppHandle, Manager, State};

use crate::account::Account;
use crate::background::Background;
use crate::diagnostics;
use crate::media::{Library, Opened, lock};
use crate::tools::YtDlp;
use plan::{After, Plan, Watch};

/// How long the supervisor waits after a Workspace error, or for a disconnected Archive.
const RETRY: SignedDuration = SignedDuration::from_mins(1);
/// The longest single wait, so time asleep, which a wait may not count, delays nothing long.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// One item's recording, as the window shows it.
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordingDto {
    item: ItemId,
    state: RecordingStateDto,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RecordingStateDto {
    /// Waits for the stream to go live. `next` is the next probe (RFC 3339), or null while only
    /// a Live tab can tell. `said` is what the last probe said.
    Waiting {
        next: Option<String>,
        said: Option<LiveVerdict>,
    },
    Recording {
        /// When the recording started (RFC 3339).
        started: String,
        /// Seconds after the stream's actual start, when known.
        #[specta(type = Option<i32>)]
        delay: Option<i64>,
        /// The part receiving now. Each part after the first is a reconnect.
        part: u32,
        /// Bytes of the parts that ended.
        // Export a non-null JS number. Keep the actual byte count as u64 for large media.
        #[specta(type = u32)]
        bytes: u64,
        /// Broadcast seconds that no part holds.
        gaps: Vec<GapDto>,
        signed_in: bool,
    },
    /// The parts become versions.
    Finalizing,
    /// The recording ended, and the item waits for its `promote` job.
    Ended {
        ended: RecordingEnd,
        versions: u32,
        /// Parts that could not become versions, kept in the item's `recording/` folder.
        unfinalized: u32,
    },
    /// The stream ended, or its wait ran out, before a probe found it live.
    Missed {
        detail: String,
    },
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GapDto {
    from: f64,
    to: f64,
}

/// The `record` jobs of the open Archive. Lives for the whole run.
#[derive(Default)]
pub struct Recorder {
    state: Mutex<Shared>,
    changed: Condvar,
    stopping: AtomicBool,
    listeners: Mutex<Vec<Events<RecordingDto>>>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default)]
struct Shared {
    library: Option<Arc<Library>>,
    /// Changes with every change, so the waiting supervisor looks again.
    generation: u64,
    watches: HashMap<ItemId, Watch>,
    active: HashMap<ItemId, Active>,
    /// Items whose recording the person asked to end.
    finish: HashSet<ItemId>,
    /// The last state of each open job.
    states: HashMap<ItemId, RecordingStateDto>,
}

struct Active {
    control: Arc<Control>,
    thread: JoinHandle<()>,
}

/// What every recording uses.
struct Context {
    background: Arc<Background>,
    yt_dlp: Arc<YtDlp>,
    account: Arc<dyn SaveAccount + Send>,
    /// Whether someone is signed in.
    signed_in: Arc<dyn Fn() -> bool + Send + Sync>,
    prober: Prober,
    anonymous: Arc<Mutex<Backoff>>,
    tools: PathBuf,
}

/// The account, with the signed-in context's backoff.
struct LiveAccount {
    account: Arc<Account>,
    signed_in: Arc<SignedIn>,
}

impl SaveAccount for LiveAccount {
    fn session(&self) -> Option<Session> {
        self.account.owner.session()
    }

    fn expired(&self, id: u64) -> bool {
        self.account.owner.expired(id)
    }

    fn backoff(&self) -> &Mutex<Backoff> {
        self.signed_in.backoff()
    }
}

impl Recorder {
    /// Starts the supervisor for `library`, the Archive this run opened.
    pub fn start(
        self: &Arc<Self>,
        app: &AppHandle,
        background: &Arc<Background>,
        library: Arc<Library>,
    ) {
        let account = app.state::<Arc<Account>>().inner().clone();
        let signed_in = app.state::<Arc<SignedIn>>().inner().clone();
        let live_account: Arc<dyn SaveAccount + Send> = Arc::new(LiveAccount {
            account: account.clone(),
            signed_in,
        });
        let (pacer, anonymous) = background.innertube();
        let context = Arc::new(Context {
            background: background.clone(),
            yt_dlp: app.state::<Arc<YtDlp>>().inner().clone(),
            prober: Prober::new(pacer, anonymous.clone(), live_account.clone()),
            account: live_account,
            signed_in: Arc::new(move || queue::Account::signed_in(&*account)),
            anonymous,
            tools: crate::tools::bundled_folder(),
        });
        self.change(|state| state.library = Some(library));
        let recorder = self.clone();
        *lock(&self.supervisor) = Some(thread::spawn(move || recorder.supervise(&context)));
    }

    /// Stops every recording and the supervisor, and waits for them. The parts stay for the
    /// next launch, and so do the jobs.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        let active: Vec<Active> = {
            let mut state = lock(&self.state);
            state.generation += 1;
            self.changed.notify_all();
            state.active.drain().map(|(_, active)| active).collect()
        };
        for active in &active {
            active.control.stop();
        }
        if let Some(supervisor) = lock(&self.supervisor).take() {
            let _ = supervisor.join();
        }
        for active in active {
            let _ = active.thread.join();
        }
    }

    /// Ends the item's recording, which keeps what it received, or its wait for the stream.
    fn finish(&self, item: ItemId) {
        let mut state = lock(&self.state);
        match state.active.get(&item) {
            Some(active) => active.control.finish(),
            None => {
                state.finish.insert(item);
            }
        }
        state.generation += 1;
        self.changed.notify_all();
    }

    /// Makes the supervisor look again, as after a new job.
    pub fn wake(&self) {
        self.change(|_| {});
    }

    fn change(&self, update: impl FnOnce(&mut Shared)) {
        let mut state = lock(&self.state);
        update(&mut state);
        state.generation += 1;
        self.changed.notify_all();
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// Waits until `until` or until something changes after `seen`.
    fn wait(&self, seen: u64, until: Option<Timestamp>) {
        let mut state = lock(&self.state);
        while state.generation == seen && !self.is_stopping() {
            let timeout = match until {
                None => LONGEST_WAIT,
                Some(until) => match Timestamp::now().duration_until(until) {
                    left if left.is_positive() => Duration::try_from(left)
                        .unwrap_or_default()
                        .min(LONGEST_WAIT),
                    _ => return,
                },
            };
            state = self
                .changed
                .wait_timeout(state, timeout)
                .expect("mutex poisoned")
                .0;
        }
    }

    fn emit(&self, item: ItemId, state: RecordingStateDto) {
        let open = matches!(
            state,
            RecordingStateDto::Waiting { .. }
                | RecordingStateDto::Recording { .. }
                | RecordingStateDto::Finalizing
        );
        {
            let mut shared = lock(&self.state);
            if open {
                shared.states.insert(item, state.clone());
            } else {
                shared.states.remove(&item);
                shared.watches.remove(&item);
            }
        }
        let event = RecordingDto { item, state };
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Updates the state of a running recording.
    fn update(&self, item: ItemId, change: impl FnOnce(&mut RecordingStateDto)) {
        let state = {
            let mut shared = lock(&self.state);
            let Some(state) = shared.states.get_mut(&item) else {
                return;
            };
            change(state);
            state.clone()
        };
        self.emit(item, state);
    }

    fn supervise(self: &Arc<Self>, context: &Arc<Context>) {
        while !self.is_stopping() {
            let (library, generation) = {
                let state = lock(&self.state);
                (state.library.clone(), state.generation)
            };
            let Some(library) = library else {
                self.wait(generation, None);
                continue;
            };
            if !library.connected() {
                self.wait(generation, Some(Timestamp::now() + RETRY));
                continue;
            }
            self.reap();
            let wake = self.step(&library, context).unwrap_or_else(|error| {
                eprintln!("live: {error}");
                Some(Timestamp::now() + RETRY)
            });
            self.wait(generation, wake);
        }
    }

    /// Forgets recordings whose threads ended.
    fn reap(&self) {
        let ended: Vec<Active> = {
            let mut state = lock(&self.state);
            let done: Vec<ItemId> = state
                .active
                .iter()
                .filter(|(_, active)| active.thread.is_finished())
                .map(|(item, _)| *item)
                .collect();
            done.iter()
                .filter_map(|item| state.active.remove(item))
                .collect()
        };
        for active in ended {
            let _ = active.thread.join();
        }
    }

    /// Looks at every open `record` job once, and probes the first one that is due. Returns
    /// when to look again.
    fn step(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
    ) -> queue::Result<Option<Timestamp>> {
        let now = Timestamp::now();
        let jobs = live_jobs::open(&lock(&library.workspace))?;
        let mut wake: Option<Timestamp> = None;
        for job in jobs {
            let item = job.item;
            if self.is_stopping() {
                return Ok(None);
            }
            let (active, finish) = {
                let mut state = lock(&self.state);
                (state.active.contains_key(&item), state.finish.remove(&item))
            };
            if active {
                continue;
            }
            let parts = has_parts(library, item);
            if finish {
                self.conclude(library, context, &job, "finished", parts);
                continue;
            }
            let job = live_jobs::watched(&mut lock(&library.workspace), job, now)?;
            let broadcast = lock(&library.workspace)
                .discovery(item)?
                .and_then(|discovery| discovery.broadcast);
            let watch = {
                let mut state = lock(&self.state);
                let watch = state.watches.entry(item).or_default();
                if parts && watch.found.is_none() {
                    watch.found = Some(now);
                }
                watch.clone()
            };
            match plan::plan(&job, broadcast.as_ref(), parts, &watch, now) {
                Plan::Probe(at) if at <= now => {
                    self.probe(library, context, &job, &watch, parts);
                    // Probing took a pacer slot, so everything is looked at again.
                    return Ok(Some(Timestamp::now()));
                }
                Plan::Probe(at) => {
                    wake = Some(wake.map_or(at, |wake| wake.min(at)));
                    self.waiting(item, Some(at), watch.verdict);
                }
                Plan::Wait => self.waiting(item, None, watch.verdict),
                Plan::Finish => self.conclude(library, context, &job, "ended", parts),
                Plan::Miss(detail) => self.conclude(library, context, &job, detail, parts),
            }
        }
        Ok(wake)
    }

    fn waiting(&self, item: ItemId, next: Option<Timestamp>, said: Option<LiveVerdict>) {
        let state = RecordingStateDto::Waiting {
            next: next.map(|at| at.to_string()),
            said,
        };
        if lock(&self.state).states.get(&item) != Some(&state) {
            self.emit(item, state);
        }
    }

    /// Probes a waiting job's stream once, and starts its recording when it is live.
    fn probe(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
        job: &Job,
        watch: &Watch,
        parts: bool,
    ) {
        let item = job.item;
        let Some((video, channel)) = names(library, item) else {
            self.conclude(library, context, job, "not a YouTube video", parts);
            return;
        };
        let due = Timestamp::now();
        let stopped = || self.is_stopping();
        let Some(probed) = context.prober.probe(&video, watch.signed_in, &stopped) else {
            return;
        };
        log_probe(context, &probed, item, channel, due);
        let verdict = LiveVerdict::from(&probed.status);
        if watch.verdict != Some(verdict) {
            record(item, RecordingEvent::Probe { verdict });
        }
        let signed_in = plan::signs_in(&probed.status, watch.signed_in, (context.signed_in)());
        if let Some(watch) = lock(&self.state).watches.get_mut(&item) {
            watch.last = Some(probed.start);
            watch.verdict = Some(verdict);
            watch.signed_in = signed_in;
        }
        match plan::after(&probed.status, watch.verdict, parts) {
            After::Record(airing) => self.begin(library, context, job, video, airing, signed_in),
            After::Finish => self.conclude(library, context, job, "ended", parts),
            After::Miss(detail) => self.conclude(library, context, job, detail, parts),
            After::Again => {}
        }
    }

    /// Starts recording a stream that a probe just found live.
    fn begin(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
        job: &Job,
        video: String,
        airing: Airing,
        signed_in: bool,
    ) {
        let item = job.item;
        let folder = match lock(&library.archive).item_folder(item) {
            Ok(folder) => folder.join(live::part::FOLDER),
            Err(error) => {
                eprintln!("live: {error}");
                return;
            }
        };
        match live_jobs::running(&mut lock(&library.workspace), item) {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(error) => {
                eprintln!("live: {error}");
                return;
            }
        }
        match live::provisional(&**library, item) {
            Ok(true) => record(item, RecordingEvent::Provisional),
            Ok(false) => {}
            Err(error) => eprintln!("live: {error}"),
        }
        let now = Timestamp::now();
        let delay = airing
            .start
            .map(|start| start.duration_until(now).as_secs());
        record(
            item,
            RecordingEvent::Start {
                dvr: airing.dvr,
                seconds: delay,
                signed_in,
            },
        );
        self.emit(
            item,
            RecordingStateDto::Recording {
                started: now.to_string(),
                delay,
                part: 0,
                bytes: 0,
                gaps: Vec::new(),
                signed_in,
            },
        );
        let target = live::Target {
            item,
            video,
            folder,
            signed_in,
            airing,
        };
        let control = Arc::new(Control::default());
        let thread = {
            let (recorder, library, context, control) = (
                self.clone(),
                library.clone(),
                context.clone(),
                control.clone(),
            );
            let job = job.clone();
            thread::spawn(move || recorder.run(&library, &context, &job, &target, &control))
        };
        let mut state = lock(&self.state);
        // A recording that starts as the app quits stops at once, and the next launch resumes it.
        if self.is_stopping() {
            drop(state);
            control.stop();
            let _ = thread.join();
            return;
        }
        state.active.insert(item, Active { control, thread });
    }

    /// Records one stream until it ends, then concludes its job. A stop for quitting leaves the
    /// parts and the job for the next launch.
    fn run(
        &self,
        library: &Arc<Library>,
        context: &Context,
        job: &Job,
        target: &live::Target,
        control: &Control,
    ) {
        let item = target.item;
        let hold = context.yt_dlp.hold();
        let resolved = context.yt_dlp.resolve();
        let account = target.signed_in.then(|| context.account.clone());
        let temp = library.temp.join("live").join(item.to_string());
        let capture = resolved.as_ref().and_then(|resolved| {
            live::capture::YtDlp::new(
                resolved.path.clone(),
                &context.tools,
                job.quality,
                temp.clone(),
                account,
            )
        });
        let Some(capture) = capture else {
            drop(hold);
            let parts = has_parts(library, item);
            self.conclude(library, context, job, "yt-dlp or ffmpeg is missing", parts);
            return;
        };
        let chat = start_chat(library, context, target);
        let ended = {
            let mut observe = |event: live::Event<'_>| self.observed(context, item, target, &event);
            live::record(
                target,
                &capture as &dyn Capture,
                &context.prober as &dyn Probe,
                control,
                &live::Config::default(),
                &mut observe,
            )
        };
        drop(capture);
        let _ = std::fs::remove_dir_all(&temp);
        if let Some(chat) = chat {
            let _report = match ended {
                Ok(live::Ended::Stopped) => chat.stop(),
                _ => chat.finish(),
            };
        }
        drop(resolved);
        drop(hold);
        let detail = match ended {
            Ok(live::Ended::Stopped) => return,
            Ok(ended) => {
                let ended = RecordingEnd::from(ended);
                let parts = live::part::list(&target.folder).map_or(0, |parts| parts.len());
                record(
                    item,
                    RecordingEvent::End {
                        ended,
                        parts: u32::try_from(parts).unwrap_or(u32::MAX),
                    },
                );
                ended.name()
            }
            Err(error) => {
                eprintln!("live: {error}");
                "failed"
            }
        };
        self.conclude(library, context, job, detail, true);
    }

    /// Reports what a running recording did.
    fn observed(
        &self,
        context: &Context,
        item: ItemId,
        target: &live::Target,
        event: &live::Event<'_>,
    ) {
        match event {
            live::Event::Started { part, index } => {
                record(
                    item,
                    RecordingEvent::Part {
                        part: *part,
                        index: *index,
                    },
                );
                self.update(item, |state| {
                    if let RecordingStateDto::Recording { part: current, .. } = state {
                        *current = *part;
                    }
                });
            }
            live::Event::Broadcast { .. } => {}
            live::Event::Ended { part, bytes, end } => {
                let broadcast = live::part::list(&target.folder)
                    .ok()
                    .and_then(|parts| parts.into_iter().find(|p| p.number == *part))
                    .and_then(|part| part.record.broadcast_at());
                record(
                    item,
                    RecordingEvent::PartEnd {
                        part: *part,
                        bytes: *bytes,
                        how: PartStop::from(*end),
                        broadcast,
                    },
                );
                self.update(item, |state| {
                    if let RecordingStateDto::Recording { bytes: total, .. } = state {
                        *total += bytes;
                    }
                });
            }
            live::Event::Gap { from, to } => {
                record(
                    item,
                    RecordingEvent::Gap {
                        from: *from,
                        to: *to,
                    },
                );
                self.update(item, |state| {
                    if let RecordingStateDto::Recording { gaps, .. } = state {
                        gaps.push(GapDto {
                            from: *from,
                            to: *to,
                        });
                    }
                });
            }
            live::Event::Probed(probed) => {
                let library = lock(&self.state).library.clone();
                if let Some((_, channel)) = library.and_then(|library| names(&library, item)) {
                    log_probe(context, probed, item, channel, probed.start);
                }
            }
        }
    }

    /// Finalizes whatever parts the item holds, ends its job, and hands it to its `promote`
    /// job. A job whose stream was never recorded ends as missed, or as cancelled when the
    /// person ended it.
    fn conclude(
        &self,
        library: &Arc<Library>,
        context: &Context,
        job: &Job,
        detail: &str,
        parts: bool,
    ) {
        let item = job.item;
        let (mut versions, mut unfinalized) = (0, 0);
        if parts {
            self.emit(item, RecordingStateDto::Finalizing);
            let kind = match job.quality {
                Quality::Audio => MediaKind::Audio,
                _ => MediaKind::Video,
            };
            match live::finalize(&**library, &context.tools, item, kind) {
                Ok(finalized) => {
                    for part in finalized {
                        match part.outcome {
                            Ok(_) => versions += 1,
                            Err(error) => {
                                eprintln!("live: part {} of {item}: {error}", part.part);
                                unfinalized += 1;
                            }
                        }
                    }
                }
                Err(error) => {
                    eprintln!("live: {error}");
                    unfinalized += 1;
                }
            }
            record(
                item,
                RecordingEvent::Finalized {
                    versions,
                    unfinalized,
                },
            );
        }
        let recorded = versions + unfinalized > 0;
        let ending = match detail {
            _ if recorded => Ending::Recorded {
                detail: detail.to_owned(),
                unfinalized: unfinalized > 0,
            },
            "finished" => Ending::Cancelled,
            _ => Ending::Missed {
                detail: detail.to_owned(),
            },
        };
        let ended = live_jobs::end(
            &mut lock(&library.workspace),
            item,
            ending.clone(),
            Timestamp::now(),
        );
        match ended {
            Ok((_, promote)) => {
                if let Some(promote) = promote {
                    diagnostics::queued(&promote);
                    record(item, RecordingEvent::HandOff { job: promote.id });
                }
            }
            Err(error) => eprintln!("live: {error}"),
        }
        if matches!(ending, Ending::Missed { .. }) {
            record(item, RecordingEvent::Missed);
        }
        let state = match ending {
            Ending::Recorded { .. } => RecordingStateDto::Ended {
                ended: ended_as(detail),
                versions,
                unfinalized,
            },
            Ending::Missed { detail } => RecordingStateDto::Missed { detail },
            Ending::Cancelled => RecordingStateDto::Cancelled,
        };
        self.emit(item, state);
        // A finished recording frees yt-dlp, so the queue's next save may run now.
        context.background.wake();
    }
}

/// The way a recording ended, from the detail that its job keeps.
fn ended_as(detail: &str) -> RecordingEnd {
    [
        RecordingEnd::Ended,
        RecordingEnd::PostLive,
        RecordingEnd::Private,
        RecordingEnd::Deleted,
        RecordingEnd::Finished,
        RecordingEnd::Stopped,
    ]
    .into_iter()
    .find(|ended| ended.name() == detail)
    .unwrap_or(RecordingEnd::Ended)
}

/// Whether parts of an earlier run wait in the item's folder.
fn has_parts(library: &Library, item: ItemId) -> bool {
    let folder = lock(&library.archive).item_folder(item);
    folder.is_ok_and(|folder| {
        live::part::list(&folder.join(live::part::FOLDER)).is_ok_and(|parts| !parts.is_empty())
    })
}

/// The item's YouTube video ID, and its channel with that channel's YouTube ID.
fn names(
    library: &Library,
    item: ItemId,
) -> Option<(String, (fermata_core::archive::ChannelId, String))> {
    let archive = lock(&library.archive);
    let catalog = archive.catalog();
    let entry = catalog.items.get(&item)?;
    let video = entry
        .record
        .source()
        .filter(|source| source.provider == Provider::Youtube)?
        .id
        .clone();
    let youtube = catalog
        .channels
        .get(&entry.owner)
        .and_then(|channel| {
            channel
                .record
                .sources()
                .iter()
                .find(|source| source.provider == Provider::Youtube)
        })
        .map(|source| source.id.clone())
        .unwrap_or_default();
    Some((video, (entry.owner, youtube)))
}

/// Starts collecting the stream's chat beside its recording.
fn start_chat(
    library: &Arc<Library>,
    context: &Context,
    target: &live::Target,
) -> Option<Collector> {
    let (_, (channel, youtube)) = names(library, target.item)?;
    let background = context.background.clone();
    let chat = ChatTarget {
        item: target.item,
        video: target.video.clone(),
        start: target.airing.start.unwrap_or_else(Timestamp::now),
        signed_in: target.signed_in,
    };
    let store: Arc<dyn Store> = library.clone();
    let started = Collector::start(chat, store, context.account.clone(), move |polled| {
        diagnostics::emit(polled.event(channel, youtube.clone(), log_mode(background.mode())));
    });
    match started {
        Ok(collector) => Some(collector),
        Err(error) => {
            eprintln!("live: chat of {}: {error}", target.item);
            None
        }
    }
}

fn log_mode(mode: Mode) -> LogMode {
    match mode {
        Mode::Foreground => LogMode::Foreground,
        Mode::Tray => LogMode::Tray,
    }
}

fn record(item: ItemId, event: RecordingEvent) {
    diagnostics::emit(Event::Recording(Recording { item, event }));
}

/// Logs a probe as a `live_probe` poll, which counts in the InnerTube budget. A probe that sent
/// nothing, as while its context backs off, is no request.
fn log_probe(
    context: &Context,
    probed: &Probed,
    item: ItemId,
    (channel, youtube): (fermata_core::archive::ChannelId, String),
    due: Timestamp,
) {
    let sent = probed.http.is_some() || probed.status == Status::Unknown(Unknown::Network);
    if !sent {
        return;
    }
    let outcome = match &probed.status {
        Status::Unknown(Unknown::Limited) => PollOutcome::Throttled,
        Status::Unknown(Unknown::Network) => PollOutcome::Network,
        Status::Unknown(Unknown::Unreadable) => PollOutcome::Parse,
        Status::Gone { .. } => PollOutcome::Absent,
        _ => PollOutcome::Ok,
    };
    let backoff = if probed.signed_in {
        context.account.backoff()
    } else {
        &*context.anonymous
    };
    diagnostics::emit(Event::Poll(Poll {
        channel,
        youtube,
        source: Source::LiveProbe,
        mode: log_mode(context.background.mode()),
        due,
        start: probed.start,
        duration_ms: u64::try_from(probed.took.as_millis()).unwrap_or(u64::MAX),
        requests: 1,
        status: probed.http,
        outcome,
        listed: usize::from(outcome == PollOutcome::Ok),
        new: Vec::new(),
        backoff_until: lock(backoff).until(probed.start),
        item: Some(item),
    }));
}

/// Queues a recording of an item that a Live tab lists as live or upcoming, keeping a waiting
/// or running one. Its states arrive on every live subscriber.
pub fn enqueue(
    library: &Library,
    recorder: &Recorder,
    item: ItemId,
    quality: Quality,
) -> Result<(), String> {
    let job = queue::enqueue(
        &mut lock(&library.workspace),
        item,
        Purpose::Record,
        quality,
        queue::Origin::User,
        Timestamp::now(),
    )
    .map_err(|error| error.to_string())?;
    if job.state == queue::State::Waiting {
        diagnostics::queued(&job);
    }
    recorder.wake();
    Ok(())
}

/// Ends the item's recording, keeping what it received, or its wait for the stream. Returns
/// whether it had one.
pub fn cancel(library: &Library, recorder: &Recorder, item: ItemId) -> Result<bool, String> {
    let job = lock(&library.workspace)
        .job(item, Purpose::Record)
        .map_err(|error| error.to_string())?;
    match job {
        Some(job) if job.state.is_open() => {
            recorder.finish(item);
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// The state of every open recording and of every stream that a recording waits for.
#[tauri::command]
#[specta::specta]
pub async fn live_recordings(
    opened: State<'_, Opened>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<Vec<RecordingDto>, String> {
    let library = opened.inner().clone()?;
    let recorder = recorder.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let jobs = live_jobs::open(&lock(&library.workspace)).map_err(|error| error.to_string())?;
        let state = lock(&recorder.state);
        Ok(jobs
            .iter()
            .map(|job| RecordingDto {
                item: job.item,
                state: state
                    .states
                    .get(&job.item)
                    .cloned()
                    .unwrap_or(RecordingStateDto::Waiting {
                        next: None,
                        said: None,
                    }),
            })
            .collect())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_live_events(
    on_event: Events<RecordingDto>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<(), String> {
    lock(&recorder.listeners).push(on_event);
    Ok(())
}
