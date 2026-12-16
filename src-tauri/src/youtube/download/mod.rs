//! Saves of YouTube items through the job queue, with their states sent to every subscriber.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use fermata_core::archive::ItemId;
use fermata_core::import::Cancel;
use fermata_core::queue::{self, Failure, Job, Origin, Outcome, Purpose, State as JobState};
use fermata_core::youtube::download::{
    DownloadError, Failure as YtDlpFailure, Part, Quality, Status,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel as Events;

use crate::background::Background;
use crate::media::{Library, Opened, lock};

#[derive(Clone, Copy, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QualityDto {
    Best,
    /// The shorter side of the video is at most `height` pixels.
    Height {
        height: u32,
    },
    Audio,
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
    /// Failed, and runs again at `at` (RFC 3339), or when the account changes if `at` is null.
    Retrying {
        reason: DownloadFailureDto,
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
    Done,
    Cancelled,
    Failed {
        reason: DownloadFailureDto,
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

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DownloadFailureDto {
    MissingTool,
    NotYoutube,
    AlreadySaving,
    NotReady,
    Limited,
    SignInRequired,
    Unavailable,
    FormatUnavailable,
    Outdated,
    MergeFailed,
    Transient,
    NoMedia,
    Storage,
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
            Status::Done(_) => Self::Done,
            Status::Cancelled => Self::Cancelled,
            Status::Failed(error) => Self::Failed {
                reason: failure_dto(error),
                detail: error.to_string(),
            },
        }
    }
}

fn failure_dto(error: &DownloadError) -> DownloadFailureDto {
    match error {
        DownloadError::MissingTool(_) => DownloadFailureDto::MissingTool,
        DownloadError::NotYoutube(_) => DownloadFailureDto::NotYoutube,
        DownloadError::AlreadySaving(_) => DownloadFailureDto::AlreadySaving,
        DownloadError::YtDlp { failure, .. } => match failure {
            YtDlpFailure::NotReady => DownloadFailureDto::NotReady,
            YtDlpFailure::Limited => DownloadFailureDto::Limited,
            YtDlpFailure::SignInRequired => DownloadFailureDto::SignInRequired,
            YtDlpFailure::Unavailable => DownloadFailureDto::Unavailable,
            YtDlpFailure::FormatUnavailable => DownloadFailureDto::FormatUnavailable,
            YtDlpFailure::Outdated => DownloadFailureDto::Outdated,
            YtDlpFailure::MergeFailed => DownloadFailureDto::MergeFailed,
            YtDlpFailure::Transient => DownloadFailureDto::Transient,
        },
        DownloadError::NoMedia => DownloadFailureDto::NoMedia,
        DownloadError::Io { .. } | DownloadError::Archive(_) => DownloadFailureDto::Storage,
    }
}

/// Queued saves, the one that runs, and the windows that follow them.
#[derive(Default)]
pub struct Downloads {
    /// The cancel and last state of the running save.
    active: Mutex<HashMap<ItemId, (Cancel, DownloadStatusDto)>>,
    listeners: Mutex<Vec<Events<DownloadEventDto>>>,
}

impl Downloads {
    fn emit(&self, item: ItemId, status: DownloadStatusDto) {
        let event = DownloadEventDto { item, status };
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Runs one attempt of `job` on a thread that quitting cancels and waits for. Returns its
    /// outcome with the precise reason of a failure, or `None` when the app is quitting.
    pub fn run(
        self: &Arc<Self>,
        library: &Arc<Library>,
        job: &Job,
        background: &Background,
    ) -> Option<(Outcome, Option<DownloadFailureDto>)> {
        let item = job.item;
        let downloader = match &library.downloader {
            Ok(downloader) => downloader.clone(),
            Err(error) => {
                let reason = failure_dto(error);
                return Some((outcome(error), Some(reason)));
            }
        };
        let cancel = Cancel::default();
        lock(&self.active).insert(item, (cancel.clone(), DownloadStatusDto::Preparing));
        self.emit(item, DownloadStatusDto::Preparing);
        let (send, ended) = mpsc::channel();
        let downloads = self.clone();
        let running = library.clone();
        let quality = job.quality;
        let token = cancel.clone();
        library.jobs.spawn(cancel, move || {
            let status = downloader.run(
                &running.archive,
                &running.workspace,
                item,
                quality,
                &token,
                |status| {
                    // The final state is reported once the queue has recorded it.
                    if matches!(
                        status,
                        Status::Done(_) | Status::Cancelled | Status::Failed(_)
                    ) {
                        return;
                    }
                    let status = DownloadStatusDto::from(status);
                    if let Some((_, last)) = lock(&downloads.active).get_mut(&item) {
                        *last = status.clone();
                    }
                    downloads.emit(item, status);
                },
            );
            let _ = send.send(status);
        });
        let status = ended.recv().ok();
        lock(&self.active).remove(&item);
        match status? {
            Status::Done(_) => Some((Outcome::Done, None)),
            Status::Cancelled if background.is_stopping() => None,
            Status::Cancelled => Some((Outcome::Cancelled, None)),
            Status::Failed(error) => Some((outcome(&error), Some(failure_dto(&error)))),
            _ => unreachable!("a save ends done, cancelled, or failed"),
        }
    }

    /// Reports the state that `job` reached after an attempt. `reason` is the attempt's precise
    /// failure, when it failed.
    pub fn ended(&self, job: &Job, reason: Option<DownloadFailureDto>) {
        if let Some(status) = job_status(job, reason) {
            self.emit(job.item, status);
        }
    }
}

/// The state a window shows for `job`. `None` for a job that is running, whose own reports win.
fn job_status(job: &Job, reason: Option<DownloadFailureDto>) -> Option<DownloadStatusDto> {
    let reason = || reason.unwrap_or_else(|| coarse(job.failure));
    let detail = || job.detail.clone().unwrap_or_default();
    Some(match job.state {
        JobState::Running => return None,
        JobState::Waiting if job.failure.is_none() => DownloadStatusDto::Queued,
        JobState::Waiting | JobState::Blocked => DownloadStatusDto::Retrying {
            reason: reason(),
            detail: detail(),
            at: job.at.map(|at| at.to_string()),
        },
        JobState::Done => DownloadStatusDto::Done,
        JobState::Cancelled => DownloadStatusDto::Cancelled,
        JobState::Ended => DownloadStatusDto::Failed {
            reason: reason(),
            detail: detail(),
        },
    })
}

/// A failure's reason as the queue records it, for jobs read back from the Workspace.
fn coarse(failure: Option<Failure>) -> DownloadFailureDto {
    match failure {
        Some(Failure::Unavailable) => DownloadFailureDto::Unavailable,
        Some(Failure::SignInRequired | Failure::NotEntitled) => DownloadFailureDto::SignInRequired,
        Some(Failure::Limited) => DownloadFailureDto::Limited,
        Some(Failure::NotReady) => DownloadFailureDto::NotReady,
        Some(Failure::Outdated) => DownloadFailureDto::Outdated,
        Some(Failure::Unsupported) => DownloadFailureDto::MissingTool,
        Some(Failure::Other) | None => DownloadFailureDto::Transient,
    }
}

fn outcome(error: &DownloadError) -> Outcome {
    let failure = match error {
        DownloadError::MissingTool(_) | DownloadError::NotYoutube(_) => Failure::Unsupported,
        DownloadError::YtDlp { failure, .. } => match failure {
            YtDlpFailure::NotReady => Failure::NotReady,
            YtDlpFailure::Limited => Failure::Limited,
            YtDlpFailure::SignInRequired => Failure::SignInRequired,
            YtDlpFailure::Unavailable => Failure::Unavailable,
            YtDlpFailure::Outdated => Failure::Outdated,
            YtDlpFailure::FormatUnavailable
            | YtDlpFailure::MergeFailed
            | YtDlpFailure::Transient => Failure::Other,
        },
        DownloadError::AlreadySaving(_)
        | DownloadError::NoMedia
        | DownloadError::Io { .. }
        | DownloadError::Archive(_) => Failure::Other,
    };
    Outcome::Failed {
        failure,
        detail: error.to_string(),
    }
}

/// Queues a save of an item. Its states arrive on every subscriber, ending with `done`,
/// `cancelled`, or `failed`, and `retrying` between attempts.
#[tauri::command]
#[specta::specta]
pub async fn save_item(
    item: ItemId,
    quality: QualityDto,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let downloads = downloads.inner().clone();
    let background = background.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let job = queue::enqueue(
            &mut lock(&library.workspace),
            item,
            Purpose::Media,
            quality.into(),
            Origin::User,
            Timestamp::now(),
        )
        .map_err(|error| error.to_string())?;
        downloads.ended(&job, None);
        background.wake();
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Stops a queued or running save. Its files are removed and the item stays as it was.
#[tauri::command]
#[specta::specta]
pub async fn cancel_save(
    item: ItemId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let downloads = downloads.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some((cancel, _)) = lock(&downloads.active).get(&item) {
            cancel.cancel();
            return Ok(());
        }
        let job = queue::cancel(&mut lock(&library.workspace), item, Purpose::Media)
            .map_err(|error| error.to_string())?;
        if let Some(job) = job {
            downloads.ended(&job, None);
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The last state of every queued, waiting, and running save.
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
        let active = lock(&downloads.active);
        Ok(jobs
            .iter()
            .filter(|job| job.purpose == Purpose::Media)
            .map(|job| DownloadEventDto {
                item: job.item,
                status: active.get(&job.item).map_or_else(
                    || job_status(job, None).unwrap_or(DownloadStatusDto::Preparing),
                    |(_, status)| status.clone(),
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
