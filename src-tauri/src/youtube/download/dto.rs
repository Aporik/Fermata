//! What the windows see of saves and chat replays.

use fermata_core::archive::ItemId;
use fermata_core::promotion::{Activity, Stage};
use fermata_core::queue::{self, Job, Purpose, State as JobState};
use fermata_core::youtube::download::{ChatStep, FailureReason, Part, Quality, Status};
use serde::{Deserialize, Serialize};
use specta::Type;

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
    pub(super) item: ItemId,
    /// The state is of the item's chat replay job, not of its save.
    pub(super) chat: bool,
    pub(super) status: DownloadStatusDto,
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
    /// A chat replay reached `reached` seconds of the item's `length`.
    Chat {
        reached: u32,
        length: Option<u32>,
    },
    Done,
    Cancelled {
        /// The quality to save it again with. Null for a chat replay.
        quality: Option<QualityDto>,
    },
    /// The save left the queue without an end of its own. A recording or a promotion took its item
    /// over, or the item is hidden.
    Dropped,
    Failed {
        reason: FailureReason,
        detail: String,
        /// The quality to save it again with. Null for a chat replay.
        quality: Option<QualityDto>,
    },
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PartDto {
    Video,
    Audio,
    Captions,
}

impl DownloadStatusDto {
    /// What an attempt that runs reports. `None` for its end, which the queue reports once it has
    /// recorded it.
    pub(super) fn running(status: &Status) -> Option<Self> {
        Some(match status {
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
                },
                received: *received,
                size: *size,
            },
            Status::Processing => Self::Processing,
            Status::Publishing => Self::Publishing,
            Status::Chat(ChatStep::Page { summary, duration }) => Self::Chat {
                reached: u32::try_from(summary.reached_ms / 1000).unwrap_or(u32::MAX),
                length: *duration,
            },
            // A resumed fetch shows where it continues once its first page arrives.
            Status::Chat(ChatStep::Began { .. } | ChatStep::Restarted { .. }) => Self::Preparing,
            Status::Done { .. } | Status::Cancelled | Status::Failed(_) => return None,
        })
    }
}

/// Where an item's promotion is, as the window shows it.
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromotionDto {
    pub(super) item: ItemId,
    pub(super) state: PromotionStateDto,
}

#[derive(Clone, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum PromotionStateDto {
    /// The recording ended, and nothing that YouTube serves after the broadcast joined it yet.
    Waiting,
    /// The replay failed too often to be saved again, and the VOD has not arrived.
    ReplayFailed {
        /// What its last save failed with.
        error: Option<String>,
    },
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
    /// Nothing to show.
    Idle,
}

impl From<Activity> for PromotionStateDto {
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

/// The state a window shows for `job`. `None` for a job that is running, whose own reports win.
pub(super) fn job_status(job: &Job, retries: &queue::RetryTimes) -> Option<DownloadStatusDto> {
    let reason = || job.reason.unwrap_or(FailureReason::Transient);
    let detail = || job.detail.clone().unwrap_or_default();
    let quality = (job.purpose != Purpose::Chat).then(|| job.quality.into());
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
        JobState::Cancelled => DownloadStatusDto::Cancelled { quality },
        JobState::Ended => DownloadStatusDto::Failed {
            reason: reason(),
            detail: detail(),
            quality,
        },
    })
}
