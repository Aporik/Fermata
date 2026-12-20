use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::{EMPTY_EDITS, Snapshot};
use crate::archive::record::{FolderRecord, Format, Record, RecordError};
use crate::archive::{
    Attachment, ItemId, TranscriptSegmentId, TranscriptSource, VersionId, is_sha256, round_millis,
};
use crate::transcripts::captions;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    format: Format,
    pub item: ItemId,
    pub input: VersionId,
    pub source: Source,
    pub model: Model,
    pub prompt: u32,
    pub decoding: Decoding,
    pub runtime: Runtime,
    pub created: Timestamp,
    pub claims: Vec<Claim>,
}

impl Summary {
    pub fn new(
        snapshot: &Snapshot,
        model: Model,
        prompt: u32,
        decoding: Decoding,
        runtime: Runtime,
        created: Timestamp,
        claims: Vec<Claim>,
    ) -> Self {
        Self {
            format: Format,
            item: snapshot.item,
            input: snapshot.input,
            source: snapshot.source.clone(),
            model,
            prompt,
            decoding,
            runtime,
            created,
            claims,
        }
    }
}

/// The transcript a run read. Only its content decides staleness: choosing another source to
/// show raises the revision and changes no hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawSource", into = "RawSource")]
pub enum Source {
    /// Fermata's transcript with the person's edits. `sha256` is `None` when no generated file
    /// existed and only the person's rows were read.
    Generated {
        sha256: Option<String>,
        revision: u64,
        edits: String,
    },
    Caption {
        name: String,
        sha256: String,
    },
}

impl Source {
    pub fn name(&self) -> TranscriptSource {
        match self {
            Self::Generated { .. } => TranscriptSource::Generated,
            Self::Caption { name, .. } => TranscriptSource::Caption(name.clone()),
        }
    }

    /// The same transcript, whatever its revision.
    pub(super) fn same_content(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Generated { sha256, edits, .. },
                Self::Generated {
                    sha256: other_sha256,
                    edits: other_edits,
                    ..
                },
            ) => sha256 == other_sha256 && edits == other_edits,
            (Self::Caption { .. }, Self::Caption { .. }) => self == other,
            _ => false,
        }
    }

    fn cites(&self, id: RowId) -> bool {
        match (self, id) {
            (Self::Generated { sha256, .. }, RowId::Segment(_)) => sha256.is_some(),
            (Self::Generated { edits, .. }, RowId::Edit(_)) => edits != EMPTY_EDITS,
            (Self::Caption { .. }, RowId::Cue(_)) => true,
            _ => false,
        }
    }

    fn check(&self) -> Result<(), String> {
        match self {
            Self::Generated {
                sha256,
                revision,
                edits,
            } => {
                if let Some(hash) = sha256 {
                    ensure_sha256(hash, "the generated transcript's hash")?;
                }
                ensure_sha256(edits, "the edits hash")?;
                ensure(
                    *revision > 0 || edits == EMPTY_EDITS,
                    "edits need a transcript revision",
                )
            }
            Self::Caption { name, sha256 } => {
                ensure(
                    Attachment::is_valid_name(name) && captions::Format::of(name).is_some(),
                    format!("{name:?} is not a caption file name"),
                )?;
                ensure_sha256(sha256, "the caption file's hash")
            }
        }
    }
}

fn ensure(valid: bool, problem: impl Into<String>) -> Result<(), String> {
    if valid { Ok(()) } else { Err(problem.into()) }
}

fn ensure_sha256(value: &str, what: &str) -> Result<(), String> {
    ensure(
        is_sha256(value),
        format!("{what} is not a lowercase SHA-256"),
    )
}

/// `source` as written: `sha256` is always present, and `revision` and `edits` only for
/// Fermata's transcript.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSource {
    name: TranscriptSource,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    edits: Option<String>,
}

impl TryFrom<RawSource> for Source {
    type Error = String;

    fn try_from(raw: RawSource) -> Result<Self, String> {
        let source = match (raw.name, raw.sha256, raw.revision, raw.edits) {
            (TranscriptSource::Generated, sha256, Some(revision), Some(edits)) => Self::Generated {
                sha256,
                revision,
                edits,
            },
            (TranscriptSource::Generated, ..) => {
                return Err("Fermata's transcript needs a revision and an edits hash".to_owned());
            }
            (TranscriptSource::Caption(name), Some(sha256), None, None) => {
                Self::Caption { name, sha256 }
            }
            (TranscriptSource::Caption(_), ..) => {
                return Err("a caption source has a hash and no revision or edits".to_owned());
            }
        };
        source.check()?;
        Ok(source)
    }
}

impl From<Source> for RawSource {
    fn from(source: Source) -> Self {
        let name = source.name();
        match source {
            Source::Generated {
                sha256,
                revision,
                edits,
            } => Self {
                name,
                sha256,
                revision: Some(revision),
                edits: Some(edits),
            },
            Source::Caption { sha256, .. } => Self {
                name,
                sha256: Some(sha256),
                revision: None,
                edits: None,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    pub version: u32,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decoding {
    pub temperature: f64,
    pub top_k: u32,
    pub top_p: f64,
    pub seed: u32,
    pub context_tokens: u32,
    pub claim_tokens: u32,
    pub merge_tokens: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    pub tag: String,
    pub device: Device,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Vulkan,
    Cpu,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub text: String,
    pub evidence: Evidence,
}

/// Consecutive source rows, bounded by the earliest start and the latest end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub version: VersionId,
    pub start: f64,
    pub end: f64,
    pub rows: Vec<Row>,
}

/// The earliest start and the latest end. `None` without rows.
fn bounds(rows: &[Row]) -> Option<(f64, f64)> {
    let start = rows.iter().map(|row| row.start).reduce(f64::min)?;
    let end = rows.iter().map(|row| row.end).reduce(f64::max)?;
    Some((start, end))
}

impl Evidence {
    /// `None` without rows. [`super::Passage::evidence`] also caps the rows a claim cites.
    pub(super) fn new(version: VersionId, rows: Vec<Row>) -> Option<Self> {
        let (start, end) = bounds(&rows)?;
        Some(Self {
            version,
            start,
            end,
            rows,
        })
    }

    fn check(&self, source: &Source) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        ensure(
            bounds(&self.rows) == Some((self.start, self.end)),
            "claim's range does not bound its rows",
        )?;
        ensure(
            self.rows.is_sorted_by(|a, b| a.start <= b.start),
            "claim's rows are out of order",
        )?;
        for row in &self.rows {
            row.check()?;
            ensure(ids.insert(row.id), "claim cites a row twice")?;
            ensure(
                source.cites(row.id),
                "claim cites a row its source cannot hold",
            )?;
        }
        Ok(())
    }
}

/// One cited row with its exact original text, on the item's clock.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawRow", into = "RawRow")]
pub struct Row {
    pub id: RowId,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

impl Row {
    /// Times in whole milliseconds from 0 with the start first, and visible text.
    pub(super) fn check(&self) -> Result<(), String> {
        let whole = |seconds: f64| seconds.is_finite() && round_millis(seconds) == seconds;
        ensure(
            whole(self.start) && whole(self.end) && 0.0 <= self.start && self.start < self.end,
            format!(
                "row times {} to {} are not whole milliseconds from 0 with the start first",
                self.start, self.end
            ),
        )?;
        ensure(!self.text.trim().is_empty(), "a cited row has no text")
    }
}

/// Which row of the recorded source, valid only within its revision and hashes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowId {
    /// One-based position among the generated segments, before hiding or placement.
    Segment(NonZeroUsize),
    /// One-based position among the parsed cues, before placement.
    Cue(NonZeroUsize),
    /// The person's segment.
    Edit(TranscriptSegmentId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Segment,
    Cue,
    Edit,
}

/// `{kind, id, start, end, text}` as written, where `kind` decides what `id` holds.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRow {
    kind: Kind,
    id: serde_json::Value,
    start: f64,
    end: f64,
    text: String,
}

impl TryFrom<RawRow> for Row {
    type Error = String;

    fn try_from(raw: RawRow) -> Result<Self, String> {
        let position = || {
            (raw.id.as_u64())
                .and_then(|id| usize::try_from(id).ok())
                .and_then(NonZeroUsize::new)
                .ok_or_else(|| format!("row id {} is not a one-based position", raw.id))
        };
        let id = match raw.kind {
            Kind::Segment => RowId::Segment(position()?),
            Kind::Cue => RowId::Cue(position()?),
            Kind::Edit => RowId::Edit(
                serde_json::from_value(raw.id.clone())
                    .map_err(|error| format!("row id {} is not a segment ID: {error}", raw.id))?,
            ),
        };
        let row = Self {
            id,
            start: raw.start,
            end: raw.end,
            text: raw.text,
        };
        row.check()?;
        Ok(row)
    }
}

impl From<Row> for RawRow {
    fn from(row: Row) -> Self {
        let (kind, id) = match row.id {
            RowId::Segment(position) => (Kind::Segment, position.get().into()),
            RowId::Cue(position) => (Kind::Cue, position.get().into()),
            RowId::Edit(id) => (
                Kind::Edit,
                serde_json::to_value(id).expect("segment IDs serialize"),
            ),
        };
        Self {
            kind,
            id,
            start: row.start,
            end: row.end,
            text: row.text,
        }
    }
}

impl FolderRecord for Summary {
    const FILE: &str = "summary-generated.json";
}

impl Summary {
    fn check(&self) -> Result<(), String> {
        let d = &self.decoding;
        self.source.check()?;
        ensure(
            !self.model.id.trim().is_empty() && self.model.version > 0,
            "model needs an ID and a version from 1",
        )?;
        ensure_sha256(&self.model.sha256, "the model hash")?;
        ensure(self.prompt > 0, "prompt version starts at 1")?;
        ensure(
            !self.runtime.tag.trim().is_empty(),
            "runtime needs a release tag",
        )?;
        ensure(
            d.temperature.is_finite()
                && d.temperature >= 0.0
                && (0.0..=1.0).contains(&d.top_p)
                && (1..d.context_tokens).contains(&d.claim_tokens)
                && (1..d.context_tokens).contains(&d.merge_tokens),
            "decoding settings are out of range",
        )?;
        ensure(!self.claims.is_empty(), "needs a claim")?;
        ensure(
            (self.claims).is_sorted_by(|a, b| a.evidence.start <= b.evidence.start),
            "claims are out of time order",
        )?;
        for claim in &self.claims {
            ensure(!claim.text.trim().is_empty(), "claim has no text")?;
            ensure(!claim.evidence.rows.is_empty(), "claim cites no rows")?;
            claim.evidence.check(&self.source)?;
        }
        Ok(())
    }
}

impl Record for Summary {
    type Id = ItemId;

    fn id(&self) -> ItemId {
        self.item
    }

    /// Everything [`TryFrom`] checks on read, so a saved record always reads back. Generation
    /// caps the rows per claim, and reading leaves that cap to the build that wrote it.
    fn validate(&self) -> Result<(), RecordError> {
        self.check().map_err(RecordError::Summary)
    }
}
