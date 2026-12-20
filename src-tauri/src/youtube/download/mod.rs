//! Saves of YouTube items and their chat replays through the job queue, with their states sent
//! to every subscriber.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use fermata_core::MediaKind;
use fermata_core::archive::ItemId;
use fermata_core::diagnostics::Event;
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::promotion::{Activity, Promoter, SaveError, Saver, Stage};
use fermata_core::queue::{self, Context, Job, Origin, Outcome, Purpose, State as JobState};
use fermata_core::youtube::Backoff;
use fermata_core::youtube::account::{Account as SaveAccount, Session};
use fermata_core::youtube::catalog::members::SignedIn;
use fermata_core::youtube::chat;
use fermata_core::youtube::download::{
    DownloadError, Failure as YtDlpFailure, FailureReason, Job as SaveJob, Part, Quality, Status,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel as Events;

use crate::account::Account;
use crate::background::Background;
use crate::diagnostics;
use crate::live::{self, Recorder};
use crate::media::{Library, Opened, lock};
use crate::tools::YtDlp;

#[derive(Clone, Copy, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QualityDto {
    Best,
    /// The shorter side of the video is at most `height` pixels.
    Height {
        height: u32,
    },
    Audio,
}

impl From<Quality> for QualityDto {
    fn from(quality: Quality) -> Self {
        match quality {
            Quality::Best => Self::Best,
            Quality::Height(height) => Self::Height { height },
            Quality::Audio => Self::Audio,
        }
    }
}

impl From<QualityDto> for Quality {
    fn from(quality: QualityDto) -> Self {
        match quality {
            QualityDto::Best => Self::Best,
            QualityDto::Height { height } => Self::Height(height),
            QualityDto::Audio => Self::Audio,
        }
    }
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEventDto {
    item: ItemId,
    status: DownloadStatusDto,
}

#[derive(Clone, Serialize, Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DownloadStatusDto {
    /// Waits for its turn.
    Queued,
    /// Waits for the account to change.
    Blocked {
        reason: FailureReason,
        detail: String,
    },
    /// Failed and waiting to retry. Only future retries have a time (RFC 3339).
    Retrying {
        reason: FailureReason,
        detail: String,
        at: Option<String>,
    },
    Preparing,
    Downloading {
        part: PartDto,
        // Export a non-null JS number. Keep the actual byte count as u64 for large media.
        #[specta(type = u32)]
        received: u64,
        #[specta(type = Option<u32>)]
        size: Option<u64>,
    },
    Processing,
    Publishing,
    /// The new version joined the item, and its chat replay comes next.
    MediaSaved,
    Done,
    Cancelled,
    Failed {
        reason: FailureReason,
        detail: String,
    },
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PartDto {
    Video,
    Audio,
    Captions,
    Chat,
}

impl From<&Status> for DownloadStatusDto {
    fn from(status: &Status) -> Self {
        match status {
            Status::Preparing => Self::Preparing,
            Status::Downloading {
                part,
                received,
                size,
            } => Self::Downloading {
                part: match part {
                    Part::Video => PartDto::Video,
                    Part::Audio => PartDto::Audio,
                    Part::Captions => PartDto::Captions,
                    Part::Chat => PartDto::Chat,
                },
                received: *received,
                size: *size,
            },
            Status::Processing => Self::Processing,
            Status::Publishing => Self::Publishing,
            Status::MediaSaved { .. } => Self::MediaSaved,
            Status::Done { .. } => Self::Done,
            Status::Cancelled => Self::Cancelled,
            Status::Failed(error) => Self::Failed {
                reason: error.reason(),
                detail: error.to_string(),
            },
        }
    }
}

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
struct Noted<'a> {
    account: &'a Account,
    signed_in: &'a SignedIn,
    cookies: AtomicBool,
    /// Whether the last run took the cookies, or, before any took them, whether the job starts
    /// signed in. Once one run needed a sign-in, the save's later runs start signed in.
    signed: AtomicBool,
}

impl Noted<'_> {
    fn context(&self) -> Context {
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

/// Queued saves, the one that runs, and the windows that follow them.
pub struct Downloads {
    writing: AtomicBool,
    slot: Mutex<Slot>,
    listeners: Mutex<Vec<Events<DownloadEventDto>>>,
    /// Ends the recording that a cancelled media save turned into.
    recorder: Arc<Recorder>,
    account: Arc<Account>,
    signed_in: Arc<SignedIn>,
    anonymous: Arc<Mutex<Backoff>>,
}

#[derive(Default)]
struct Slot {
    running: Option<Running>,
    promotion: Option<PromotionJob>,
    /// Items whose running job the person cancelled. The queue records the cancel once the
    /// attempt ends, even if it ended another way.
    cancelled: HashSet<ItemId>,
}

#[derive(Clone, Serialize, Type)]
pub struct PromotionJob {
    item: ItemId,
    title: String,
    stage: PromotionStage,
}

#[derive(Clone, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
enum PromotionStage {
    Saving {
        version: Stage,
        status: DownloadStatusDto,
    },
    Comparing {
        version: Stage,
    },
    Applying {
        version: Stage,
    },
}

impl From<Activity> for PromotionStage {
    fn from(activity: Activity) -> Self {
        match activity {
            Activity::Saving(version) => Self::Saving {
                version,
                status: DownloadStatusDto::Preparing,
            },
            Activity::Comparing(version) => Self::Comparing { version },
            Activity::Applying(version) => Self::Applying { version },
        }
    }
}

/// The acquisition queue runs one attempt at a time. Probes never enter this slot.
#[tauri::command]
#[specta::specta]
pub fn running_promotion(downloads: State<'_, Arc<Downloads>>) -> Option<PromotionJob> {
    lock(&downloads.slot).promotion.clone()
}

struct Running {
    item: ItemId,
    cancel: Cancel,
    last: DownloadStatusDto,
}

impl Downloads {
    pub(crate) fn writing(&self) -> bool {
        self.writing.load(Ordering::Relaxed) || self.recorder.writing()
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

    fn emit(&self, item: ItemId, status: DownloadStatusDto) {
        let event = DownloadEventDto { item, status };
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Runs one attempt of `job` on a thread that quitting cancels and waits for. `None` when
    /// quitting began first. A save that fails as outdated after a newer yt-dlp arrives tries
    /// once more with it. A media save counts as done once its version is saved: a caption or
    /// thumbnail that it left out, and a chat replay that failed after it, retry alone.
    /// Attachments jobs report no states and take no person's cancel. A chat limit after the
    /// media saved backs off `anonymous`, or waits for `signed_in`'s backoff. Each run starts
    /// signed in when the job's context is.
    pub fn run(
        self: &Arc<Self>,
        library: &Arc<Library>,
        yt_dlp: &Arc<YtDlp>,
        job: &Job,
    ) -> Option<(Outcome, Attempt)> {
        let (account, signed_in, anonymous) = (&self.account, &self.signed_in, &self.anonymous);
        let item = job.item;
        let visible = !matches!(job.purpose, Purpose::Attachments | Purpose::Promote);
        let cancel = Cancel::default();
        if visible {
            let mut slot = lock(&self.slot);
            if slot.cancelled.contains(&item) {
                cancel.cancel();
            }
            slot.running = Some(Running {
                item,
                cancel: cancel.clone(),
                last: DownloadStatusDto::Preparing,
            });
            drop(slot);
            self.emit(item, DownloadStatusDto::Preparing);
        }
        let (send, ended) = mpsc::channel();
        let downloads = self.clone();
        let running = library.clone();
        let (purpose, quality) = (job.purpose, job.quality);
        let starts_signed_in = job.context == Context::SignedIn;
        let token = cancel.clone();
        let tool = yt_dlp.clone();
        let owner = account.clone();
        let context = signed_in.clone();
        let started = library.jobs.spawn(cancel, move || {
            let started = Instant::now();
            // What the saved version left out, once it is saved.
            let media_saved: RefCell<Option<Option<String>>> = RefCell::default();
            let received = RefCell::new([0_u64; 4]);
            let used_tag = RefCell::new(None);
            let noted = Noted {
                account: &owner,
                signed_in: &context,
                cookies: AtomicBool::new(false),
                signed: AtomicBool::new(starts_signed_in),
            };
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
                        // The final state is reported once the queue has recorded it.
                        match status {
                            Status::Done { .. } | Status::Cancelled | Status::Failed(_) => return,
                            Status::MediaSaved { missed } => {
                                *media_saved.borrow_mut() = Some(missed.clone());
                            }
                            _ => {}
                        }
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
                            if let Some(PromotionJob {
                                stage: PromotionStage::Saving { status: last, .. },
                                ..
                            }) = &mut lock(&downloads.slot).promotion
                            {
                                *last = status.into();
                            }
                            return;
                        }
                        if !visible {
                            return;
                        }
                        let status = DownloadStatusDto::from(status);
                        if let Some(running) = &mut lock(&downloads.slot).running {
                            running.last = status.clone();
                        }
                        downloads.emit(item, status);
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
                Purpose::Media => with_yt_dlp(&|yt_dlp| SaveJob::Media { yt_dlp, quality }, &token),
                Purpose::Attachments => {
                    with_yt_dlp(&|yt_dlp| SaveJob::Attachments { yt_dlp }, &token)
                }
                Purpose::Chat => save(SaveJob::Chat, &token),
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
                    };
                    let title = lock(&running.archive)
                        .catalog()
                        .items
                        .get(&item)
                        .map(|entry| entry.record.title.clone())
                        .unwrap_or_default();
                    let report = |activity| {
                        lock(&downloads.slot).promotion = Some(PromotionJob {
                            item,
                            title: title.clone(),
                            stage: PromotionStage::from(activity),
                        });
                    };
                    let outcome = promote(&running, &saver, item, &token, &report);
                    let attempt = Attempt {
                        yt_dlp: used_tag.take(),
                        cookies: noted.cookies.load(Ordering::Relaxed),
                        bytes: received.borrow().iter().sum(),
                        context: noted.context(),
                    };
                    let _ = send.send((Ended::Promoted(outcome), None, attempt));
                    return;
                }
                Purpose::Record => {
                    unreachable!("the save runner claims no recordings")
                }
            };
            let attempt = Attempt {
                yt_dlp: used_tag.take(),
                cookies: noted.cookies.load(Ordering::Relaxed),
                bytes: received.borrow().iter().sum(),
                context: noted.context(),
            };
            let _ = send.send((Ended::Saved(status), media_saved.take(), attempt));
        });
        let ended = started.then(|| ended.recv().ok()).flatten();
        if visible {
            lock(&self.slot).running = None;
        } else if purpose == Purpose::Promote {
            lock(&self.slot).promotion = None;
        }
        let (status, media_saved, attempt) = ended?;
        let status = match status {
            Ended::Saved(status) => status,
            Ended::Promoted(outcome) => return Some((outcome, attempt)),
        };
        let retry = |purpose, outcome| {
            let job = queue::retry_alone(
                &mut lock(&library.workspace),
                job,
                purpose,
                outcome,
                attempt.context,
                account.as_ref(),
                Timestamp::now(),
            );
            match job {
                Ok(job) => {
                    diagnostics::queued(&job);
                    self.ended(&library.workspace, job);
                }
                Err(error) => eprintln!("queue: {error}"),
            }
        };
        let missed = match &status {
            Status::Done { missed, .. } => missed.clone(),
            _ => media_saved.clone().flatten(),
        };
        if let Some(missed) = missed {
            retry(
                Purpose::Attachments,
                Outcome::Failed {
                    reason: FailureReason::MissingAttachments,
                    detail: missed,
                },
            );
        }
        let outcome = match status {
            Status::Done { .. } => Outcome::Done,
            Status::Failed(error) if media_saved.is_some() => {
                let outcome = failed(&error, signed_in);
                // The media's success would otherwise end a backoff that the chat just began.
                if matches!(
                    outcome,
                    Outcome::Failed {
                        reason: FailureReason::ChatLimited,
                        ..
                    }
                ) {
                    lock(anonymous).throttled(Timestamp::now());
                }
                retry(Purpose::Chat, outcome);
                Outcome::Done
            }
            Status::Cancelled if media_saved.is_some() => {
                // Quitting stopped the chat replay, which runs alone at the next launch.
                if !lock(&self.slot).cancelled.contains(&item) {
                    let chat = queue::enqueue(
                        &mut lock(&library.workspace),
                        item,
                        Purpose::Chat,
                        Quality::Best,
                        job.origin,
                        Timestamp::now(),
                    );
                    match chat {
                        Ok(chat) => diagnostics::queued(&chat),
                        Err(error) => eprintln!("queue: {error}"),
                    }
                }
                Outcome::Done
            }
            Status::Cancelled => Outcome::Cancelled,
            Status::Failed(error) => failed(&error, signed_in),
            _ => unreachable!("a save ends done, cancelled, or failed"),
        };
        Some((outcome, attempt))
    }

    /// Reports the state that `job` reached after an attempt, after applying a cancel that
    /// arrived while it ran. A save that the monitor turned into a recording since then ends
    /// that recording. Recordings report on the live subscribers instead.
    pub fn ended(&self, workspace: &Mutex<Workspace>, job: Job) {
        if matches!(
            job.purpose,
            Purpose::Attachments | Purpose::Promote | Purpose::Record
        ) {
            return;
        }
        let cancelled = lock(&self.slot).cancelled.remove(&job.item);
        let job = if cancelled && job.state.is_open() {
            let mut workspace = lock(workspace);
            match queue::cancel_save(&mut workspace, job.item, job.purpose) {
                Ok(Some(record)) if record.purpose == Purpose::Record => {
                    // Under the lock, so the recording is still open when told to end.
                    self.recorder.finish(record.item);
                    drop(workspace);
                    if record.state == JobState::Waiting {
                        self.emit(record.item, DownloadStatusDto::Cancelled);
                    }
                    return;
                }
                Ok(Some(job)) => job,
                Ok(None) => return,
                Err(error) => {
                    eprintln!("queue: {error}");
                    job
                }
            }
        } else {
            job
        };
        if let Some(status) = job_status(&job, &self.retry_times()) {
            self.emit(job.item, status);
        }
    }
}

/// How an attempt's thread ended.
enum Ended {
    Saved(Status),
    Promoted(Outcome),
}

/// Saves a live item's later versions through yt-dlp, at the representative's kind.
struct LiveSaver<'a> {
    save: &'a dyn Fn(Stage, Quality, &Cancel) -> Status,
    archive: &'a Mutex<fermata_core::archive::Archive>,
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
            Status::Done { .. } => Ok(true),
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

/// The outcome of a failed save. A limit on signed-in chat, and a run held back from taking the
/// account's cookies, wait for the signed-in backoff.
fn failed(error: &DownloadError, signed_in: &SignedIn) -> Outcome {
    let (reason, detail) = (error.reason(), error.to_string());
    match error {
        DownloadError::HeldBack(until) => Outcome::SignedInLimited {
            until: *until,
            reason,
            detail,
        },
        DownloadError::Chat {
            failure: chat::Failure::Limited,
            signed_in: true,
            ..
        } => {
            let now = Timestamp::now();
            Outcome::SignedInLimited {
                until: signed_in.until(now).unwrap_or(now),
                reason,
                detail,
            }
        }
        _ => Outcome::Failed { reason, detail },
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

/// The state a window shows for `job`. `None` for a job that is running, whose own reports win.
fn job_status(job: &Job, retries: &queue::RetryTimes) -> Option<DownloadStatusDto> {
    let reason = || job.reason.unwrap_or(FailureReason::Transient);
    let detail = || job.detail.clone().unwrap_or_default();
    Some(match job.state {
        JobState::Running => return None,
        JobState::Waiting if job.failure.is_none() => DownloadStatusDto::Queued,
        JobState::Blocked => DownloadStatusDto::Blocked {
            reason: reason(),
            detail: detail(),
        },
        JobState::Waiting => DownloadStatusDto::Retrying {
            reason: reason(),
            detail: detail(),
            at: retries.next(job).map(|at| at.to_string()),
        },
        JobState::Done => DownloadStatusDto::Done,
        JobState::Cancelled => DownloadStatusDto::Cancelled,
        JobState::Ended => DownloadStatusDto::Failed {
            reason: reason(),
            detail: detail(),
        },
    })
}

/// Queues a save of an item, then of its chat replay when it has one. Its states arrive on
/// every subscriber, ending with `done`, `cancelled`, or `failed`, and `retrying` between
/// attempts. An item that a Live tab lists as live or upcoming is recorded instead, with its
/// states on the live subscribers.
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
    let (library, downloads) = (opened.inner().clone()?, downloads.inner().clone());
    let background = background.inner().clone();
    let recorder = recorder.inner().clone();
    let records = {
        let library = library.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let archive = lock(&library.archive);
            let workspace = lock(&library.workspace);
            fermata_core::rules::save_purpose(&archive, &workspace, item)
                .map(|purpose| purpose == Purpose::Record)
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())??
    };
    if records {
        return tauri::async_runtime::spawn_blocking(move || {
            live::enqueue(&library, &recorder, item, quality.into())
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    enqueue(
        library,
        downloads,
        background,
        item,
        Purpose::Media,
        quality.into(),
    )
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
    let (library, downloads) = (opened.inner().clone()?, downloads.inner().clone());
    let background = background.inner().clone();
    // A chat job saves no media, so its quality is unused.
    enqueue(
        library,
        downloads,
        background,
        item,
        Purpose::Chat,
        Quality::Best,
    )
    .await
}

async fn enqueue(
    library: Arc<Library>,
    downloads: Arc<Downloads>,
    background: Arc<Background>,
    item: ItemId,
    purpose: Purpose,
    quality: Quality,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let job = queue::enqueue(
            &mut lock(&library.workspace),
            item,
            purpose,
            quality,
            Origin::User,
            Timestamp::now(),
        )
        .map_err(|error| error.to_string())?;
        // A running or blocked job comes back as it was.
        if job.origin == Origin::User && job.state == JobState::Waiting {
            diagnostics::queued(&job);
        }
        downloads.ended(&library.workspace, job);
        background.wake();
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Stops the queued or running saves of an item, of its media and of its chat replay. Their
/// unpublished files are removed. A version that was already saved stays. A recording ends,
/// keeping what it received as versions.
#[tauri::command]
#[specta::specta]
pub async fn cancel_save(
    item: ItemId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let downloads = downloads.inner().clone();
    let recorder = recorder.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut cancelled = false;
        {
            // One lock, so a running save cannot end and be reported before its cancel is noted.
            let mut workspace = lock(&library.workspace);
            for purpose in [Purpose::Media, Purpose::Chat] {
                let job = queue::cancel_save(&mut workspace, item, purpose)
                    .map_err(|error| error.to_string())?;
                match job {
                    // The media save became this recording, which `live::cancel` ends below. One
                    // that has begun reports its end on the live subscribers.
                    Some(job) if job.purpose == Purpose::Record => {
                        cancelled |= job.state == JobState::Waiting;
                    }
                    Some(job) if job.state == JobState::Running => {
                        let mut slot = lock(&downloads.slot);
                        slot.cancelled.insert(item);
                        if let Some(running) = slot.running.as_ref().filter(|r| r.item == item) {
                            running.cancel.cancel();
                        }
                    }
                    Some(job) if job.state == JobState::Cancelled => cancelled = true,
                    _ => {}
                }
            }
        }
        // Also ends a recording queued apart from the media save.
        live::cancel(&library, &recorder, item)?;
        // Not through `ended`, which would take the cancel noted for a running save.
        if cancelled {
            downloads.emit(item, DownloadStatusDto::Cancelled);
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The last state of every queued, waiting, and running save. Recordings are in
/// `live_recordings`.
#[tauri::command]
#[specta::specta]
pub async fn running_saves(
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<Vec<DownloadEventDto>, String> {
    let library = opened.inner().clone()?;
    let downloads = downloads.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let jobs =
            queue::open_jobs(&lock(&library.workspace)).map_err(|error| error.to_string())?;
        let retries = downloads.retry_times();
        let slot = lock(&downloads.slot);
        let running = slot.running.as_ref();
        Ok(jobs
            .iter()
            .filter(|job| matches!(job.purpose, Purpose::Media | Purpose::Chat))
            .map(|job| DownloadEventDto {
                item: job.item,
                status: running.filter(|r| r.item == job.item).map_or_else(
                    || job_status(job, &retries).unwrap_or(DownloadStatusDto::Preparing),
                    |running| running.last.clone(),
                ),
            })
            .collect())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_download_events(
    on_event: Events<DownloadEventDto>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    lock(&downloads.listeners).push(on_event);
    Ok(())
}
