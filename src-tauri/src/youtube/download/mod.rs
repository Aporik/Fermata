//! Saves of YouTube items and their chat replays through the job queue, with their states sent
//! to every subscriber. A chat replay is a job of its own, which runs beside the save runner.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use fermata_core::MediaKind;
use fermata_core::archive::ItemId;
use fermata_core::diagnostics::{ChatReplay, ChatReplayEvent, Event, RunOutcome};
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::promotion::{self, Activity, Awaiting, Promoter, SaveError, Saver, Stage};
use fermata_core::queue::{self, Context, Job, Origin, Outcome, Purpose, State as JobState};
use fermata_core::rules::{self, Saving};
use fermata_core::youtube::Backoff;
use fermata_core::youtube::account::{Account as SaveAccount, Session};
use fermata_core::youtube::catalog::members::SignedIn;
use fermata_core::youtube::chat;
use fermata_core::youtube::download::{
    ChatStep, DownloadError, Failure as YtDlpFailure, FailureReason, Job as SaveJob, Part, Quality,
    Saved, Status,
};
use jiff::Timestamp;
use tauri::State;
use tauri::ipc::Channel as Events;

use crate::account::Account;
use crate::background::Background;
use crate::diagnostics;
use crate::live::{self, Recorder, StationCheck};
use crate::media::{Library, Opened, blocking, lock};
use crate::tools::YtDlp;

mod dto;
mod ended;
#[cfg(test)]
mod tests;

use dto::job_status;
pub use dto::{DownloadEventDto, DownloadStatusDto, PromotionDto, PromotionStateDto, QualityDto};

/// What one attempt used, for the log.
pub struct Attempt {
    /// The tag of the last yt-dlp it ran.
    pub yt_dlp: Option<String>,
    pub cookies: bool,
    /// The most each part received, summed, which approximates the bytes it wrote.
    pub bytes: u64,
    /// The context it ended in.
    pub context: Context,
}

/// The account and the signed-in context's backoff, noting whether a save took its cookies and
/// whether its last run did.
pub(crate) struct Noted<'a> {
    account: &'a Account,
    signed_in: &'a SignedIn,
    cookies: AtomicBool,
    /// Whether the last run took the cookies, or, before any took them, whether the job starts
    /// signed in. Once one run needed a sign-in, the save's later runs start signed in.
    signed: AtomicBool,
}

impl<'a> Noted<'a> {
    pub(crate) fn new(
        account: &'a Account,
        signed_in: &'a SignedIn,
        starts_signed_in: bool,
    ) -> Self {
        Self {
            account,
            signed_in,
            cookies: AtomicBool::new(false),
            signed: AtomicBool::new(starts_signed_in),
        }
    }

    pub(crate) fn context(&self) -> Context {
        if self.signed.load(Ordering::Relaxed) {
            Context::SignedIn
        } else {
            Context::Anonymous
        }
    }
}

impl SaveAccount for Noted<'_> {
    fn session(&self) -> Option<Session> {
        let session = self.account.owner.session();
        if session.is_some() {
            self.cookies.store(true, Ordering::Relaxed);
        }
        self.signed.store(session.is_some(), Ordering::Relaxed);
        session
    }

    fn expired(&self, id: u64) -> bool {
        self.account.owner.expired(id)
    }

    fn backoff(&self) -> &Mutex<Backoff> {
        self.signed_in.backoff()
    }

    fn starts_signed_in(&self) -> bool {
        self.signed.load(Ordering::Relaxed)
    }
}

/// Queued saves and chat replays, those that run, and the windows that follow them.
pub struct Downloads {
    writing: AtomicBool,
    slot: Mutex<Slot>,
    listeners: Mutex<Vec<Events<Vec<DownloadEventDto>>>>,
    promotion_listeners: Mutex<Vec<Events<PromotionDto>>>,
    /// Ends the recording that a cancelled media save turned into.
    recorder: Arc<Recorder>,
    account: Arc<Account>,
    signed_in: Arc<SignedIn>,
    anonymous: Arc<Mutex<Backoff>>,
}

#[derive(Default)]
struct Slot {
    /// The running save, and the chat replays that run beside it.
    running: Vec<Running>,
    promotion: Option<(ItemId, PromotionStateDto)>,
    /// Running jobs that the person cancelled, by item and whether it is the chat job. The queue
    /// records the cancel once the attempt ends, even if it ended another way.
    cancelled: HashSet<(ItemId, bool)>,
}

struct Running {
    item: ItemId,
    chat: bool,
    cancel: Cancel,
    last: DownloadStatusDto,
}

impl Slot {
    fn running(&mut self, item: ItemId, chat: bool) -> Option<&mut Running> {
        (self.running.iter_mut()).find(|running| running.item == item && running.chat == chat)
    }
}

impl Downloads {
    pub(crate) fn writing(&self) -> bool {
        self.writing.load(Ordering::Relaxed) || self.recorder.writing()
    }

    /// The items whose media, chat replay, or replay after a recording is being saved.
    #[cfg_attr(test, expect(dead_code, reason = "only the tray calls it"))]
    pub(crate) fn saving(&self) -> HashSet<ItemId> {
        let slot = lock(&self.slot);
        let promoted = (slot.promotion.iter())
            .filter(|(_, state)| matches!(state, PromotionStateDto::Saving { .. }))
            .map(|(item, _)| *item);
        (slot.running.iter().map(|running| running.item))
            .chain(promoted)
            .collect()
    }

    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn new(
        recorder: Arc<Recorder>,
        account: Arc<Account>,
        signed_in: Arc<SignedIn>,
        anonymous: Arc<Mutex<Backoff>>,
    ) -> Self {
        Self {
            writing: AtomicBool::default(),
            slot: Mutex::default(),
            listeners: Mutex::default(),
            promotion_listeners: Mutex::default(),
            recorder,
            account,
            signed_in,
            anonymous,
        }
    }

    fn retry_times(&self) -> queue::RetryTimes {
        queue::RetryTimes::new(
            Timestamp::now(),
            self.account.as_ref(),
            &self.anonymous,
            self.signed_in.backoff(),
        )
    }

    fn emit(&self, item: ItemId, chat: bool, status: DownloadStatusDto) {
        self.send(vec![DownloadEventDto { item, chat, status }]);
    }

    fn send(&self, events: Vec<DownloadEventDto>) {
        lock(&self.listeners).retain(|listener| listener.send(events.clone()).is_ok());
    }

    /// Notes the job of `item` that starts running, and whether the person cancelled it first.
    fn start(&self, item: ItemId, chat: bool) -> Cancel {
        let cancel = Cancel::default();
        let mut slot = lock(&self.slot);
        if slot.cancelled.contains(&(item, chat)) {
            cancel.cancel();
        }
        slot.running.push(Running {
            item,
            chat,
            cancel: cancel.clone(),
            last: DownloadStatusDto::Preparing,
        });
        drop(slot);
        self.emit(item, chat, DownloadStatusDto::Preparing);
        cancel
    }

    /// Tells the windows where the promotion of `item` is, after a change to it.
    pub(crate) fn promotion_changed(&self, library: &Library, item: ItemId) {
        // Held while the state is read, so the last event tells the last state.
        let mut listeners = lock(&self.promotion_listeners);
        let state = self.promotion_state(library, item);
        let event = PromotionDto { item, state };
        listeners.retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Tells the windows that the waiting saves of `items` are gone.
    pub(crate) fn dropped(&self, items: Vec<ItemId>) {
        if items.is_empty() {
            return;
        }
        let dropped = |item| DownloadEventDto {
            item,
            chat: false,
            status: DownloadStatusDto::Dropped,
        };
        self.send(items.into_iter().map(dropped).collect());
    }

    fn promotion_state(&self, library: &Library, item: ItemId) -> PromotionStateDto {
        if let Some((running, state)) = &lock(&self.slot).promotion
            && *running == item
        {
            return state.clone();
        }
        let archive = lock(&library.archive);
        let awaited = (archive.catalog().items.get(&item))
            .map(|entry| promotion::awaits(&lock(&library.workspace), &entry.record));
        match awaited.transpose().map(Option::flatten) {
            Ok(Some(Awaiting::Replay)) => PromotionStateDto::Waiting,
            Ok(Some(Awaiting::ReplayFailed { error })) => PromotionStateDto::ReplayFailed { error },
            Ok(None) => PromotionStateDto::Idle,
            Err(error) => {
                eprintln!("promotion: {error}");
                PromotionStateDto::Idle
            }
        }
    }

    fn report(&self, item: ItemId, chat: bool, status: DownloadStatusDto) {
        if let Some(running) = lock(&self.slot).running(item, chat) {
            running.last = status.clone();
        }
        self.emit(item, chat, status);
    }

    fn stop(&self, item: ItemId, chat: bool) {
        lock(&self.slot)
            .running
            .retain(|running| running.item != item || running.chat != chat);
    }

    /// Runs one attempt of `job`, a save, on a thread that quitting cancels and waits for. `None`
    /// when quitting began first. A save that fails as outdated after a newer yt-dlp arrives
    /// tries once more with it. A media save ends once its version is saved: a caption or
    /// thumbnail that it left out retries alone, automatic captions are asked for again later, and
    /// the chat replay that its info.json lists is queued as a chat job in the context the save
    /// ended in. Attachments jobs report no states
    /// and take no person's cancel. Each run starts signed in when the job's context is.
    pub fn run(
        self: &Arc<Self>,
        library: &Arc<Library>,
        yt_dlp: &Arc<YtDlp>,
        job: &Job,
    ) -> Option<(Outcome, Attempt)> {
        let (account, signed_in) = (&self.account, &self.signed_in);
        let item = job.item;
        debug_assert!(job.purpose != Purpose::Chat, "chat runs through `run_chat`");
        let visible = !matches!(job.purpose, Purpose::Attachments | Purpose::Promote);
        let cancel = if visible {
            self.start(item, false)
        } else {
            Cancel::default()
        };
        let (send, ended) = mpsc::channel();
        let downloads = self.clone();
        let running = library.clone();
        let (purpose, quality, batch) = (
            job.purpose,
            job.quality,
            matches!(job.origin, Origin::Batch(_)),
        );
        let starts_signed_in = job.context == Context::SignedIn;
        let promoting = job.clone();
        let token = cancel.clone();
        let tool = yt_dlp.clone();
        let owner = account.clone();
        let context = signed_in.clone();
        let started = library.jobs.spawn(cancel, move || {
            let started = Instant::now();
            let received = RefCell::new([0_u64; 3]);
            let used_tag = RefCell::new(None);
            let noted = Noted::new(&owner, &context, starts_signed_in);
            let save = |job: SaveJob, cancel: &Cancel| {
                let media = matches!(job, SaveJob::Media { .. } | SaveJob::Live { .. });
                if media {
                    running.detection.prefetch(&running);
                }
                let result = running.downloader.run(
                    &running.archive,
                    &running.workspace,
                    &noted,
                    item,
                    job,
                    cancel,
                    |status| {
                        if let Status::Downloading {
                            part,
                            received: got,
                            ..
                        } = status
                        {
                            let slot = &mut received.borrow_mut()[*part as usize];
                            *slot = (*slot).max(*got);
                        }
                        let Some(shown) = DownloadStatusDto::running(status) else {
                            return;
                        };
                        downloads.writing.store(
                            media
                                && matches!(
                                    status,
                                    Status::Processing
                                        | Status::Publishing
                                        | Status::Downloading {
                                            part: Part::Video | Part::Audio,
                                            ..
                                        }
                                ),
                            Ordering::Relaxed,
                        );
                        if purpose == Purpose::Promote {
                            let mut slot = lock(&downloads.slot);
                            if let Some((_, PromotionStateDto::Saving { status: last, .. })) =
                                &mut slot.promotion
                            {
                                *last = shown;
                            }
                            drop(slot);
                            downloads.promotion_changed(&running, item);
                            return;
                        }
                        if visible {
                            downloads.report(item, false, shown);
                        }
                    },
                );
                downloads.writing.store(false, Ordering::Relaxed);
                result
            };
            let with_yt_dlp =
                |job: &dyn Fn(PathBuf) -> SaveJob, cancel: &Cancel| match tool.resolve() {
                    None => Status::Failed(DownloadError::MissingTool("yt-dlp")),
                    Some(used) => {
                        *used_tag.borrow_mut() = tool.tag(&used);
                        match save(job(used.path.clone()), cancel) {
                            status if !outdated(&status) => status,
                            status => match tool.after_outdated(&used, started, cancel) {
                                _ if cancel.is_cancelled() => Status::Cancelled,
                                Some(newer) => {
                                    *used_tag.borrow_mut() = tool.tag(&newer);
                                    save(job(newer.path.clone()), cancel)
                                }
                                None => status,
                            },
                        }
                    }
                };
            let status = match purpose {
                Purpose::Media => {
                    let status = with_yt_dlp(&|yt_dlp| SaveJob::Media { yt_dlp, quality }, &token);
                    if batch
                        && matches!(
                            &status,
                            Status::Failed(DownloadError::YtDlp {
                                failure: YtDlpFailure::Live,
                                ..
                            })
                        )
                    {
                        match downloads.recorder.probe_station(
                            &running,
                            item,
                            noted.context() == Context::SignedIn,
                            &token,
                        ) {
                            StationCheck::Station => {
                                let attempt = Attempt {
                                    yt_dlp: used_tag.take(),
                                    cookies: noted.cookies.load(Ordering::Relaxed),
                                    bytes: received.borrow().iter().sum(),
                                    context: noted.context(),
                                };
                                let outcome = Outcome::Failed {
                                    reason: FailureReason::Station,
                                    detail: "station".to_owned(),
                                };
                                let _ = send.send((Ended::Outcome(outcome), attempt));
                                return;
                            }
                            StationCheck::Cancelled => Status::Cancelled,
                            StationCheck::Other => status,
                        }
                    } else {
                        status
                    }
                }
                Purpose::Attachments => {
                    with_yt_dlp(&|yt_dlp| SaveJob::Attachments { yt_dlp }, &token)
                }
                Purpose::Promote => {
                    let saver = LiveSaver {
                        save: &|stage, quality, cancel| {
                            let job = |yt_dlp| SaveJob::Live {
                                yt_dlp,
                                quality,
                                stage,
                            };
                            with_yt_dlp(&job, cancel)
                        },
                        archive: &running.archive,
                        vod_saved: &|| {
                            let workspace = &mut lock(&running.workspace);
                            let (context, now) = (noted.context(), Timestamp::now());
                            let ask = queue::ask_captions(workspace, &promoting, context, now);
                            if let Some(ask) = ask.transpose() {
                                downloads.queued(ask);
                            }
                        },
                    };
                    let report = |activity: Activity| {
                        lock(&downloads.slot).promotion = Some((item, activity.into()));
                        downloads.promotion_changed(&running, item);
                    };
                    let outcome = promote(&running, &saver, item, &token, &report);
                    let attempt = Attempt {
                        yt_dlp: used_tag.take(),
                        cookies: noted.cookies.load(Ordering::Relaxed),
                        bytes: received.borrow().iter().sum(),
                        context: noted.context(),
                    };
                    let _ = send.send((Ended::Outcome(outcome), attempt));
                    return;
                }
                Purpose::Chat | Purpose::Record => {
                    unreachable!("the save runner claims no chat replays or recordings")
                }
            };
            let attempt = Attempt {
                yt_dlp: used_tag.take(),
                cookies: noted.cookies.load(Ordering::Relaxed),
                bytes: received.borrow().iter().sum(),
                context: noted.context(),
            };
            let _ = send.send((Ended::Saved(status), attempt));
        });
        let ended = started.then(|| ended.recv().ok()).flatten();
        if visible {
            self.stop(item, false);
        } else if purpose == Purpose::Promote {
            lock(&self.slot).promotion = None;
            self.promotion_changed(library, item);
        }
        let (status, attempt) = ended?;
        let status = match status {
            Ended::Saved(status) => status,
            Ended::Outcome(outcome) => return Some((outcome, attempt)),
        };
        let outcome = match status {
            Status::Done { mut saved, .. } => {
                let workspace = &mut lock(&library.workspace);
                // A cancel that arrived as the version was saved still cancels its chat.
                saved.chat &= !lock(&self.slot).cancelled.contains(&(item, false));
                let (context, now) = (attempt.context, Timestamp::now());
                for queued in queue_rest(workspace, job, saved, context, account.as_ref(), now) {
                    self.queued(queued);
                }
                Outcome::Done
            }
            Status::Cancelled => Outcome::Cancelled,
            Status::Failed(error) => failed(&error, signed_in),
            _ => unreachable!("a save ends done, cancelled, or failed"),
        };
        Some((outcome, attempt))
    }

    /// Logs and reports a job that an attempt queued alone.
    fn queued(&self, job: fermata_core::queue::Result<Job>) {
        match job {
            Ok(job) => {
                diagnostics::queued(&job);
                // Attachments jobs report no states.
                if job.purpose == Purpose::Attachments {
                    return;
                }
                if let Some(status) = job_status(&job, &self.retry_times()) {
                    self.emit(job.item, job.purpose == Purpose::Chat, status);
                }
            }
            Err(error) => eprintln!("queue: {error}"),
        }
    }

    /// Runs one attempt of `job`, a chat replay, on a thread that quitting cancels and waits
    /// for, as [`Self::run`] does for a save. It never marks the Archive as being written, so
    /// analysis keeps running. A chat limit backs off the context it was sent in, and a
    /// signed-in one waits for the signed-in backoff. Quitting keeps what the fetch received for
    /// the next attempt.
    pub fn run_chat(
        self: &Arc<Self>,
        library: &Arc<Library>,
        job: &Job,
    ) -> Option<(Outcome, Attempt)> {
        debug_assert!(job.purpose == Purpose::Chat);
        let item = job.item;
        let cancel = self.start(item, true);
        let (send, ended) = mpsc::channel();
        let downloads = self.clone();
        let running = library.clone();
        let starts_signed_in = job.context == Context::SignedIn;
        let token = cancel.clone();
        let (owner, context) = (self.account.clone(), self.signed_in.clone());
        let started = library.jobs.spawn(cancel, move || {
            let started = Instant::now();
            let noted = Noted::new(&owner, &context, starts_signed_in);
            let mut last = chat::Summary::default();
            let log = |event| diagnostics::emit(Event::ChatReplay(ChatReplay { item, event }));
            let status = running.downloader.run(
                &running.archive,
                &running.workspace,
                &noted,
                item,
                SaveJob::Chat,
                &token,
                |status| {
                    match status {
                        Status::Chat(ChatStep::Began { signed_in, resumed }) => {
                            last = resumed.unwrap_or_default();
                            log(match resumed {
                                None => ChatReplayEvent::Start {
                                    signed_in: *signed_in,
                                },
                                Some(resumed) => ChatReplayEvent::Resume {
                                    signed_in: *signed_in,
                                    pages: resumed.pages,
                                    actions: resumed.actions,
                                    reached_ms: resumed.reached_ms,
                                },
                            });
                        }
                        Status::Chat(ChatStep::Restarted { dropped }) => {
                            last = chat::Summary::default();
                            log(ChatReplayEvent::Restart {
                                pages: dropped.pages,
                            });
                        }
                        Status::Chat(ChatStep::Page { summary, .. }) => last = *summary,
                        _ => {}
                    }
                    if let Some(shown) = DownloadStatusDto::running(status) {
                        downloads.report(item, true, shown);
                    }
                },
            );
            let outcome = match &status {
                Status::Done { .. } => RunOutcome::Done,
                Status::Cancelled => RunOutcome::Cancelled,
                _ => RunOutcome::Failed,
            };
            log(ChatReplayEvent::End {
                outcome,
                reason: match &status {
                    Status::Failed(error) => Some(error.reason()),
                    _ => None,
                },
                pages: last.pages,
                actions: last.actions,
                bytes: last.bytes,
                reached_ms: last.reached_ms,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
            let attempt = Attempt {
                yt_dlp: None,
                cookies: noted.cookies.load(Ordering::Relaxed),
                bytes: last.bytes,
                context: noted.context(),
            };
            let _ = send.send((status, attempt));
        });
        let ended = started.then(|| ended.recv().ok()).flatten();
        self.stop(item, true);
        let (status, attempt) = ended?;
        let outcome = match status {
            Status::Done { .. } => Outcome::Done,
            Status::Cancelled => Outcome::Cancelled,
            Status::Failed(error) => failed(&error, &self.signed_in),
            _ => unreachable!("a chat replay ends done, cancelled, or failed"),
        };
        Some((outcome, attempt))
    }

    /// Reports and logs that the media save `save` found its stream live and left it to `record`,
    /// and has the recorder probe the stream now. A cancel that arrived while the save ran ends
    /// both.
    pub fn recording(&self, library: &Library, save: Job, record: &Job) {
        if record.state == JobState::Waiting {
            diagnostics::queued(record);
        }
        let item = record.item;
        // Noted before the save ended. A later cancel finds both jobs itself.
        let cancelled = lock(&self.slot).cancelled.contains(&(item, false));
        let signed_in = save.context == Context::SignedIn;
        self.ended(library, save);
        if !cancelled {
            self.recorder.airs(item, signed_in);
        } else if let Err(error) = live::cancel(&lock(&library.workspace), &self.recorder, item) {
            eprintln!("queue: {error}");
        }
    }

    /// Reports the state that `job` reached, as [`Self::ended_all`] does.
    pub fn ended(&self, library: &Library, job: Job) {
        self.ended_all(library, vec![job]);
    }

    /// Reports the states that `jobs` reached as one message, after applying the cancels that
    /// arrived while they ran. A save that the monitor turned into a recording since then ends
    /// that recording. Recordings report on the live subscribers instead. A chat job that will
    /// not run again drops what its fetch kept.
    pub fn ended_all(&self, library: &Library, jobs: Vec<Job>) {
        let (retries, send) = (|| self.retry_times(), |events| self.send(events));
        ended::tell(library, &self.recorder, &self.slot, jobs, retries, send);
    }
}

/// Queues what `job`, a media save that ended in `context`, leaves to run alone: the attachment it
/// missed, or else a later ask for automatic captions, which the end of that retry plans too, and
/// its chat replay. Returns what it queued.
fn queue_rest(
    workspace: &mut Workspace,
    job: &Job,
    saved: Saved,
    context: Context,
    account: &dyn queue::Account,
    now: Timestamp,
) -> Vec<queue::Result<Job>> {
    let attachments = match saved.missed {
        Some(detail) => {
            let failed = Outcome::Failed {
                reason: FailureReason::MissingAttachments,
                detail,
            };
            let purpose = Purpose::Attachments;
            let retry = queue::retry_alone(workspace, job, purpose, failed, context, account, now);
            Some(retry)
        }
        None => queue::ask_captions(workspace, job, context, now).transpose(),
    };
    let chat = (saved.chat).then(|| queue::after_media(workspace, job, context, now));
    attachments.into_iter().chain(chat).collect()
}

/// How a save attempt's thread ended.
enum Ended {
    Saved(Status),
    Outcome(Outcome),
}

/// Saves a live item's later versions through yt-dlp, at the representative's kind.
struct LiveSaver<'a> {
    save: &'a dyn Fn(Stage, Quality, &Cancel) -> Status,
    archive: &'a Mutex<fermata_core::archive::Archive>,
    /// Told at once, since comparing the VOD can take long and the app can quit meanwhile.
    vod_saved: &'a dyn Fn(),
}

impl Saver for LiveSaver<'_> {
    fn save(&self, item: ItemId, stage: Stage, cancel: &Cancel) -> Result<bool, SaveError> {
        let kind = (lock(self.archive).catalog().items.get(&item))
            .and_then(|entry| entry.record.representative().map(|version| version.kind));
        let quality = match kind {
            Some(MediaKind::Audio) => Quality::Audio,
            _ => Quality::Best,
        };
        match (self.save)(stage, quality, cancel) {
            Status::Done { .. } => {
                if stage == Stage::Vod {
                    (self.vod_saved)();
                }
                Ok(true)
            }
            Status::Cancelled => Ok(false),
            Status::Failed(error) => Err(SaveError {
                reason: error.reason(),
                detail: error.to_string(),
            }),
            _ => unreachable!("a save ends done, cancelled, or failed"),
        }
    }
}

/// Runs a promotion job of `item`. The runner holds promotions while the Archive was opened
/// without the bundled ffmpeg, so the failure here only guards that hold.
fn promote(
    library: &Library,
    saver: &dyn Saver,
    item: ItemId,
    cancel: &Cancel,
    report: &dyn Fn(Activity),
) -> Outcome {
    let Some(comparator) = &library.comparator else {
        return Outcome::Failed {
            reason: FailureReason::MissingTool,
            detail: "ffmpeg or ffprobe is missing".into(),
        };
    };
    let log = |event| diagnostics::emit(Event::Promotion(event));
    Promoter {
        archive: &library.archive,
        workspace: &library.workspace,
        gate: &library.analyzing,
        comparator,
        saver,
        report,
        log: &log,
    }
    .run(item, cancel)
}

/// The outcome of a failed save. A limit on signed-in chat waits for the signed-in backoff.
fn failed(error: &DownloadError, signed_in: &SignedIn) -> Outcome {
    match error {
        DownloadError::Chat {
            failure: chat::Failure::Limited,
            signed_in: true,
            ..
        } => {
            let now = Timestamp::now();
            Outcome::SignedInLimited {
                until: signed_in.until(now).unwrap_or(now),
                reason: error.reason(),
                detail: error.to_string(),
            }
        }
        _ => Outcome::from(error),
    }
}

fn outdated(status: &Status) -> bool {
    matches!(
        status,
        Status::Failed(DownloadError::YtDlp {
            failure: YtDlpFailure::Outdated,
            ..
        })
    )
}

/// Queues a save of an item, whose end queues its chat replay when it has one. Its states arrive on
/// every subscriber, ending with `done`, `cancelled`, or `failed`, and `retrying` between
/// attempts. An item that a Live tab lists as live or upcoming is recorded instead, with its
/// states on the live subscribers, and one whose recording ended is left to its promotion, with
/// its states on the promotion subscribers. Either then ends the states here with `dropped`.
#[tauri::command]
#[specta::specta]
pub async fn save_item(
    item: ItemId,
    quality: QualityDto,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<(), String> {
    let downloads = downloads.inner().clone();
    let background = background.inner().clone();
    let recorder = recorder.inner().clone();
    blocking(opened, move |library| {
        let saving = {
            let archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            let now = Timestamp::now();
            let saving = rules::save(&archive, &mut workspace, item, quality.into(), now)
                .map_err(|error| error.to_string())?;
            if let Saving::Queued(job) = &saving
                && job.purpose == Purpose::Record
            {
                live::asked(&recorder, job);
            }
            saving
        };
        match saving {
            Saving::Queued(job) if job.purpose == Purpose::Record => {
                downloads.emit(item, false, DownloadStatusDto::Dropped);
                background.wake();
            }
            Saving::Queued(job) => downloads.asked(&library, &background, job),
            Saving::Promoted(job) => {
                if let Some(job) = job.filter(|job| job.state == JobState::Waiting) {
                    diagnostics::queued(&job);
                }
                downloads.promotion_changed(&library, item);
                downloads.emit(item, false, DownloadStatusDto::Dropped);
                background.wake();
            }
        }
        Ok(())
    })
    .await
}

/// Queues a save of an item's full chat replay beside its earlier chat files, with the same
/// states as [`save_item`].
#[tauri::command]
#[specta::specta]
pub async fn save_chat(
    item: ItemId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
) -> Result<(), String> {
    let downloads = downloads.inner().clone();
    let background = background.inner().clone();
    blocking(opened, move |library| {
        // A chat job saves no media, so its quality is unused.
        let job = queue::enqueue(
            &mut lock(&library.workspace),
            item,
            Purpose::Chat,
            Quality::Best,
            Origin::User,
            Timestamp::now(),
        )
        .map_err(|error| error.to_string())?;
        downloads.asked(&library, &background, job);
        Ok(())
    })
    .await
}

/// Stops the queued or running media save of an item, before it queues the chat replay. Its
/// unpublished files are removed. A version that was already saved stays. A recording ends,
/// keeping what it received as versions.
#[tauri::command]
#[specta::specta]
pub async fn cancel_save(
    item: ItemId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    let downloads = downloads.inner().clone();
    blocking(opened, move |library| {
        let cancelled = downloads.cancel(&library, item, Purpose::Media)?;
        // Not through `ended`, which would take the cancel noted for a running save.
        if let Some(job) = cancelled {
            let quality = Some(job.quality.into());
            downloads.emit(item, false, DownloadStatusDto::Cancelled { quality });
        }
        Ok(())
    })
    .await
}

/// Stops the queued or running chat replay of an item, and drops what its fetch received. The
/// saved media stays.
#[tauri::command]
#[specta::specta]
pub async fn cancel_chat(
    item: ItemId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    let downloads = downloads.inner().clone();
    blocking(opened, move |library| {
        if downloads.cancel(&library, item, Purpose::Chat)?.is_some() {
            downloads.emit(item, true, DownloadStatusDto::Cancelled { quality: None });
        }
        Ok(())
    })
    .await
}

impl Downloads {
    /// Logs and reports `job`, which the person asked for, and has the runner look again.
    fn asked(&self, library: &Library, background: &Background, job: Job) {
        // A running or blocked job comes back as it was.
        if job.origin == Origin::User && job.state == JobState::Waiting {
            diagnostics::queued(&job);
        }
        self.ended(library, job);
        background.wake();
    }

    /// Cancels the open job of `item` for `purpose`, and returns it when it was waiting and is now
    /// cancelled. A running one stops, and reports its cancel once it ends. Cancelling a media
    /// save also ends the item's recording, which may be queued apart from it.
    fn cancel(
        &self,
        library: &Library,
        item: ItemId,
        purpose: Purpose,
    ) -> Result<Option<Job>, String> {
        let chat = purpose == Purpose::Chat;
        // One lock, so a running save cannot end and be reported before its cancel is noted, and
        // neither the save nor the recording can hand the item to the other in between.
        let mut workspace = lock(&library.workspace);
        if !chat {
            live::cancel(&workspace, &self.recorder, item).map_err(|error| error.to_string())?;
        }
        let job =
            queue::cancel_save(&mut workspace, item, purpose).map_err(|error| error.to_string())?;
        Ok(match job {
            // The media save became this recording, which was told to end above. One that has
            // begun reports its end on the live subscribers.
            Some(job) if job.purpose == Purpose::Record => {
                (job.state == JobState::Waiting).then_some(job)
            }
            Some(job) if job.state == JobState::Running => {
                let mut slot = lock(&self.slot);
                slot.cancelled.insert((item, chat));
                if let Some(running) = slot.running(item, chat) {
                    running.cancel.cancel();
                }
                None
            }
            Some(job) if job.state == JobState::Cancelled => {
                if chat {
                    library.downloader.discard_chat(item);
                }
                Some(job)
            }
            _ => None,
        })
    }
}

/// The last state of every queued, waiting, and running save. Recordings are in
/// `live_recordings`.
#[tauri::command]
#[specta::specta]
pub async fn running_saves(
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<Vec<DownloadEventDto>, String> {
    let downloads = downloads.inner().clone();
    blocking(opened, move |library| {
        let (jobs, hidden) = {
            let workspace = lock(&library.workspace);
            let jobs = queue::open_jobs(&workspace).map_err(|error| error.to_string())?;
            let hidden = if jobs.iter().any(Job::waits_while_hidden) {
                workspace.hidden().map_err(|error| error.to_string())?
            } else {
                HashSet::new()
            };
            (jobs, hidden)
        };
        let retries = downloads.retry_times();
        let mut slot = lock(&downloads.slot);
        Ok(jobs
            .iter()
            .filter(|job| matches!(job.purpose, Purpose::Media | Purpose::Chat))
            .filter(|job| !job.is_held(&hidden))
            .map(|job| {
                let chat = job.purpose == Purpose::Chat;
                DownloadEventDto {
                    item: job.item,
                    chat,
                    status: slot.running(job.item, chat).map_or_else(
                        || job_status(job, &retries).unwrap_or(DownloadStatusDto::Preparing),
                        |running| running.last.clone(),
                    ),
                }
            })
            .collect())
    })
    .await
}

/// Sends the states of saves and chat replays, those that change together as one message.
#[tauri::command]
#[specta::specta]
pub fn subscribe_download_events(
    on_event: Events<Vec<DownloadEventDto>>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    lock(&downloads.listeners).push(on_event);
    Ok(())
}

/// Every item whose promotion works or waits for the replay of its broadcast. Other items have
/// no state to show.
#[tauri::command]
#[specta::specta]
pub async fn running_promotions(
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<Vec<PromotionDto>, String> {
    let downloads = downloads.inner().clone();
    blocking(opened, move |library| {
        let items: HashSet<ItemId> = {
            let workspace = lock(&library.workspace);
            let promotions = workspace.promotions().map_err(|error| error.to_string())?;
            let jobs = queue::open_jobs(&workspace).map_err(|error| error.to_string())?;
            (promotions.iter())
                .filter(|progress| progress.settled.is_none())
                .map(|progress| progress.item)
                .chain(
                    (jobs.iter())
                        .filter(|job| job.purpose == Purpose::Promote)
                        .map(|job| job.item),
                )
                .collect()
        };
        Ok((items.into_iter())
            .map(|item| PromotionDto {
                item,
                state: downloads.promotion_state(&library, item),
            })
            .filter(|promotion| !matches!(promotion.state, PromotionStateDto::Idle))
            .collect())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_promotion_events(
    on_event: Events<PromotionDto>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    lock(&downloads.promotion_listeners).push(on_event);
    Ok(())
}
