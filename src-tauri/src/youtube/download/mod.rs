//! Saves of YouTube items through the job queue, with their states sent to every subscriber.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use fermata_core::archive::ItemId;
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::queue::{self, Job, Origin, Outcome, Purpose, State as JobState};
use fermata_core::youtube::download::{
    DownloadError, Failure as YtDlpFailure, FailureReason, Part, Quality, Status,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel as Events;

use crate::background::Background;
use crate::media::{Library, Opened, lock};
use crate::tools::YtDlp;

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
            Status::Done(_) => Self::Done,
            Status::Cancelled => Self::Cancelled,
            Status::Failed(error) => Self::Failed {
                reason: error.reason(),
                detail: error.to_string(),
            },
        }
    }
}

/// Queued saves, the one that runs, and the windows that follow them.
#[derive(Default)]
pub struct Downloads {
    slot: Mutex<Slot>,
    listeners: Mutex<Vec<Events<DownloadEventDto>>>,
}

#[derive(Default)]
struct Slot {
    running: Option<Running>,
    /// Items whose running job the person cancelled. The queue records the cancel once the
    /// attempt ends, even if it ended another way.
    cancelled: HashSet<ItemId>,
}

struct Running {
    item: ItemId,
    cancel: Cancel,
    last: DownloadStatusDto,
}

impl Downloads {
    fn emit(&self, item: ItemId, status: DownloadStatusDto) {
        let event = DownloadEventDto { item, status };
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Runs one attempt of `job` on a thread that quitting cancels and waits for. `None` when
    /// quitting began first. An attempt that fails as outdated after a newer yt-dlp arrives
    /// tries once more with it.
    pub fn run(
        self: &Arc<Self>,
        library: &Arc<Library>,
        yt_dlp: &Arc<YtDlp>,
        job: &Job,
    ) -> Option<Outcome> {
        let item = job.item;
        let downloader = match &library.downloader {
            Ok(downloader) => downloader.clone(),
            Err(error) => {
                return Some(Outcome::Failed {
                    reason: error.reason(),
                    detail: error.to_string(),
                });
            }
        };
        let cancel = Cancel::default();
        {
            let mut slot = lock(&self.slot);
            if slot.cancelled.contains(&item) {
                cancel.cancel();
            }
            slot.running = Some(Running {
                item,
                cancel: cancel.clone(),
                last: DownloadStatusDto::Preparing,
            });
        }
        self.emit(item, DownloadStatusDto::Preparing);
        let (send, ended) = mpsc::channel();
        let downloads = self.clone();
        let running = library.clone();
        let quality = job.quality;
        let token = cancel.clone();
        let tool = yt_dlp.clone();
        let started = library.jobs.spawn(cancel, move || {
            let started = Instant::now();
            let save = |yt_dlp: &Path| {
                downloader.run(
                    yt_dlp,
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
                        if let Some(running) = &mut lock(&downloads.slot).running {
                            running.last = status.clone();
                        }
                        downloads.emit(item, status);
                    },
                )
            };
            let status = match tool.resolve() {
                None => Status::Failed(DownloadError::MissingTool("yt-dlp")),
                Some(used) => match save(&used.path) {
                    status if !outdated(&status) => status,
                    status => match tool.after_outdated(&used, started, &token) {
                        _ if token.is_cancelled() => Status::Cancelled,
                        Some(newer) => save(&newer.path),
                        None => status,
                    },
                },
            };
            let _ = send.send(status);
        });
        let status = started.then(|| ended.recv().ok()).flatten();
        lock(&self.slot).running = None;
        Some(match status? {
            Status::Done(_) => Outcome::Done,
            Status::Cancelled => Outcome::Cancelled,
            Status::Failed(error) => Outcome::Failed {
                reason: error.reason(),
                detail: error.to_string(),
            },
            _ => unreachable!("a save ends done, cancelled, or failed"),
        })
    }

    /// Reports the state that `job` reached after an attempt, after applying a cancel that
    /// arrived while it ran.
    pub fn ended(&self, workspace: &Mutex<Workspace>, job: Job) {
        let cancelled = lock(&self.slot).cancelled.remove(&job.item);
        let job = if cancelled && job.state.is_open() {
            match queue::cancel(&mut lock(workspace), job.item, job.purpose) {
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
        if let Some(status) = job_status(&job) {
            self.emit(job.item, status);
        }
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
fn job_status(job: &Job) -> Option<DownloadStatusDto> {
    let reason = || job.reason.unwrap_or(FailureReason::Transient);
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
        downloads.ended(&library.workspace, job);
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
        let job = queue::cancel(&mut lock(&library.workspace), item, Purpose::Media)
            .map_err(|error| error.to_string())?;
        match job {
            Some(job) if job.state == JobState::Running => {
                let mut slot = lock(&downloads.slot);
                slot.cancelled.insert(item);
                if let Some(running) = slot.running.as_ref().filter(|r| r.item == item) {
                    running.cancel.cancel();
                }
            }
            Some(job) => downloads.ended(&library.workspace, job),
            None => {}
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
        let slot = lock(&downloads.slot);
        let running = slot.running.as_ref();
        Ok(jobs
            .iter()
            .filter(|job| job.purpose == Purpose::Media)
            .map(|job| DownloadEventDto {
                item: job.item,
                status: running.filter(|r| r.item == job.item).map_or_else(
                    || job_status(job).unwrap_or(DownloadStatusDto::Preparing),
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
