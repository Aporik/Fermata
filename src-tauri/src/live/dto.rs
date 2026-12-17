//! What the window sees of recordings.

use fermata_core::archive::ItemId;
use fermata_core::diagnostics::{LiveVerdict, RecordingEnd};
use serde::Serialize;
use specta::Type;

use super::plan::{Concluded, Miss};

/// One item's recording, as the window shows it.
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordingDto {
    pub item: ItemId,
    pub state: RecordingStateDto,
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
    /// The recording ended, and the item waits for its `promote` job. `ended` is `failed` when
    /// the capture broke.
    Ended {
        ended: RecordingEnd,
        versions: u32,
        /// Parts that could not become versions, kept in the item's `recording/` folder.
        unfinalized: u32,
    },
    /// The stream was never recorded.
    Missed {
        reason: Miss,
    },
    Cancelled,
}

impl RecordingStateDto {
    /// Whether the job is still open.
    pub fn is_open(&self) -> bool {
        matches!(
            self,
            Self::Waiting { .. } | Self::Recording { .. } | Self::Finalizing
        )
    }

    pub fn concluded(concluded: Concluded, versions: u32, unfinalized: u32) -> Self {
        match concluded {
            Concluded::Ended(ended) => Self::Ended {
                ended,
                versions,
                unfinalized,
            },
            Concluded::Missed(reason) => Self::Missed { reason },
            Concluded::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GapDto {
    pub from: f64,
    pub to: f64,
}
