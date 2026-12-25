//! What the Workspace keeps about each live item's promotion. The item's versions, their maps,
//! the representative, the trash, and `live` stay in the Archive. This record only drives the
//! work and explains its verdicts, so losing it loses no media.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::watch::Watch;
use super::{Defect, Range, Reason, Verdict};
use crate::archive::{DefectKind, ItemId, Origin, Span, VersionId};
use crate::youtube::download::Quality;

/// A version that promotion saves after the broadcast ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The replay YouTube serves right after the end.
    PostLive,
    /// The processed archive.
    Vod,
}

impl Stage {
    pub fn origin(self) -> Origin {
        match self {
            Self::PostLive => Origin::PostLive,
            Self::Vod => Origin::Vod,
        }
    }

    pub(crate) fn of(origin: Origin) -> Option<Self> {
        match origin {
            Origin::PostLive => Some(Self::PostLive),
            Origin::Vod => Some(Self::Vod),
            _ => None,
        }
    }
}

/// Why a live item settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum SettleReason {
    /// The VOD comparison ended, whatever its verdict.
    VodCompared,
    /// The video turned private or was deleted.
    Unavailable,
    /// No VOD was saved within 7 days of the end.
    Unprocessed,
    /// YouTube did not archive a broadcast over 12 hours.
    Unarchived,
    /// The person settled it.
    Requested,
}

/// How a comparison proved or judged a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// By broadcast time, as the post-live replay shares the recording's clock.
    Broadcast,
    /// By aligning the sound.
    Alignment,
}

/// What a check did with its two versions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    /// `kept` holds everything audible in `discarded`, which went to the trash as covered.
    Covered {
        kept: VersionId,
        discarded: Vec<VersionId>,
    },
    /// `kept` is the representative, and `excerpts` hold the ranges that only `discarded` held.
    /// `discarded` went to the trash as excerpted.
    Excerpted {
        kept: VersionId,
        discarded: Vec<VersionId>,
        excerpts: Vec<VersionId>,
    },
    /// Both stay whole. `why` says what stopped a reduction that the verdict allowed, and
    /// `excerpts` are those it made before it stopped, which repeat ranges still held whole.
    KeptBoth {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        excerpts: Vec<VersionId>,
    },
}

/// One comparison of a later version with the representative it would replace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub candidate: VersionId,
    pub against: VersionId,
    pub stage: Stage,
    pub method: Method,
    pub verdict: Verdict,
    pub reasons: Vec<Reason>,
    pub defects: Vec<Defect>,
    pub match_rate: Option<f64>,
    pub decoding_ms: u64,
    pub elapsed_ms: u64,
    /// `None` until the outcome is applied.
    pub outcome: Option<Outcome>,
    pub at: Timestamp,
}

/// Changes to the Archive that a check decided, kept until all of them are saved, so an
/// interruption finishes them rather than deciding again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Plan {
    /// `keep` becomes the representative, `candidate` takes `map`, and `discard` goes to the
    /// trash as covered.
    Cover {
        keep: VersionId,
        discard: Vec<VersionId>,
        candidate: VersionId,
        map: Vec<Span>,
    },
    /// `keep` becomes the representative, `candidate` takes `map`, and `reduce` is cut to
    /// excerpts of what `keep` lacks before it goes to the trash as excerpted.
    Excerpt {
        keep: VersionId,
        reduce: Vec<VersionId>,
        candidate: VersionId,
        map: Vec<Span>,
        lacks: Vec<Lack>,
    },
    /// `candidate` takes `map`, and both stay whole.
    Keep {
        candidate: VersionId,
        map: Vec<Span>,
        why: Option<String>,
    },
}

impl Plan {
    /// The versions this plan moves to the trash.
    pub(super) fn discards(&self) -> &[VersionId] {
        match self {
            Self::Cover { discard, .. } => discard,
            Self::Excerpt { reduce, .. } => reduce,
            Self::Keep { .. } => &[],
        }
    }
}

/// A broadcast range that the kept representative lacks, cut from the versions it reduces.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lack {
    pub defect: DefectKind,
    pub start: f64,
    pub end: f64,
    /// Only the sound is cut, as the representative's picture runs on across the range.
    pub sound: bool,
}

impl Lack {
    pub fn range(self) -> Range {
        Range {
            start: self.start,
            end: self.end,
        }
    }
}

/// A check whose outcome is being applied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub check: Check,
    pub plan: Plan,
}

/// What a probe of the watch page found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub watch: Watch,
    pub at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    pub reason: SettleReason,
    pub at: Timestamp,
}

/// Failed saves of each stage. A stage that fails [`MAX_SAVE_FAILURES`] times is not saved again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failures {
    pub post_live: u32,
    pub vod: u32,
}

pub const MAX_SAVE_FAILURES: u32 = 5;

impl Failures {
    pub fn of(&mut self, stage: Stage) -> &mut u32 {
        match stage {
            Stage::PostLive => &mut self.post_live,
            Stage::Vod => &mut self.vod,
        }
    }
}

/// The representative's picture, measured once it became the representative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Height {
    pub version: VersionId,
    /// The shorter side of its video in pixels. `None` for sound alone.
    pub pixels: Option<u32>,
}

/// One live item's promotion, from the end of its broadcast until it settles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub item: ItemId,
    /// The YouTube video ID.
    pub video: String,
    /// When the broadcast ended. The watch cadence and the 7-day limit count from it.
    pub ended: Timestamp,
    /// When the watch page is probed next. `None` once nothing is left to watch for.
    pub probe: Option<Timestamp>,
    pub seen: Option<Seen>,
    /// The stage that the next promotion job saves.
    pub save: Option<Stage>,
    pub failures: Failures,
    /// What the last replay save that counts in `failures` failed with.
    pub replay_error: Option<String>,
    pub checks: Vec<Check>,
    pub pending: Option<Pending>,
    /// Why the next promotion job settles the item.
    pub settle: Option<SettleReason>,
    pub settled: Option<Settled>,
    /// A chat replay job was queued after the watch page listed the replay chat.
    pub chat: bool,
    /// `None` until measured, or when it could not be read.
    #[serde(default)]
    pub height: Option<Height>,
    /// The best height the processed VOD's watch page listed last, while it was lower than the
    /// representative's, so its save waits for a higher one until [`super::watch::WATCH_WINDOW`].
    #[serde(default)]
    pub lower: Option<u32>,
    /// The quality of a save by hand that waits for the next read, which records the stream in it
    /// when it airs again. The promotion itself saves the kind the item already has.
    #[serde(default)]
    pub asked: Option<Quality>,
}

impl Progress {
    pub fn new(item: ItemId, video: String, ended: Timestamp, now: Timestamp) -> Self {
        Self {
            item,
            video,
            ended,
            probe: Some(now),
            seen: None,
            save: None,
            failures: Failures::default(),
            replay_error: None,
            checks: Vec::new(),
            pending: None,
            settle: None,
            settled: None,
            chat: false,
            height: None,
            lower: None,
            asked: None,
        }
    }

    /// Whether its job has a step to run, besides comparing a version.
    pub fn has_work(&self) -> bool {
        self.pending.is_some() || self.save.is_some() || self.settle.is_some()
    }

    pub fn checked(&self, version: VersionId) -> bool {
        self.checks.iter().any(|check| check.candidate == version)
    }

    /// Whether a check moved `version` to the trash. Listed again, the person restored it, and no
    /// later check discards it.
    pub(super) fn discarded(&self, version: VersionId) -> bool {
        self.checks.iter().any(|check| match &check.outcome {
            Some(Outcome::Covered { discarded, .. } | Outcome::Excerpted { discarded, .. }) => {
                discarded.contains(&version)
            }
            _ => false,
        })
    }
}
