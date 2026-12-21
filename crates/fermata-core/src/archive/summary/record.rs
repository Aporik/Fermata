use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::num::NonZeroUsize;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::{EMPTY_EDITS, Snapshot};
use crate::archive::record::{FolderRecord, Record, RecordError};
use crate::archive::{
    Attachment, ItemId, TranscriptSegmentId, TranscriptSource, VersionId, is_sha256, round_millis,
};
use crate::transcripts::captions;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    format: u64,
    pub item: ItemId,
    pub input: VersionId,
    pub source: Source,
    pub model: Model,
    pub prompt: u32,
    pub decoding: Decoding,
    pub runtime: Runtime,
    #[serde(deserialize_with = "utc")]
    pub created: Timestamp,
    pub overview: Vec<String>,
    pub topics: Vec<Topic>,
    pub segments: Vec<Segment>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    pub overview: Vec<String>,
    pub topics: Vec<Topic>,
    pub segments: Vec<Segment>,
}

fn utc<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
    use serde::de::Error;
    let text = String::deserialize(deserializer)?;
    if !(text.ends_with('Z') || text.ends_with("+00:00")) {
        return Err(D::Error::custom("created must be UTC"));
    }
    text.parse().map_err(D::Error::custom)
}

impl Summary {
    pub fn new(
        snapshot: &Snapshot,
        model: Model,
        prompt: u32,
        decoding: Decoding,
        runtime: Runtime,
        created: Timestamp,
        content: Content,
    ) -> Self {
        Self {
            format: Self::FORMAT,
            item: snapshot.item,
            input: snapshot.input,
            source: snapshot.source.clone(),
            model,
            prompt,
            decoding,
            runtime,
            created,
            overview: content.overview,
            topics: content.topics,
            segments: content.segments,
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

/// A name or an address without a scheme, a port, a path or credentials.
fn is_host(text: &str) -> bool {
    !text.is_empty()
        && (text.parse::<IpAddr>().is_ok()
            || text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)))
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
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    revision: Option<u64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    edits: Option<String>,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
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
#[serde(untagged, deny_unknown_fields)]
pub enum Model {
    /// A catalog entry and its GGUF.
    Local {
        id: String,
        version: u32,
        sha256: String,
    },
    /// The name sent to a service, which has no file to hash.
    Api { id: String },
}

/// The settings a run sent. A local run sends every one, and a service only those it accepts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decoding {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub temperature: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub top_k: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub top_p: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub seed: Option<u32>,
    pub context_tokens: u32,
    pub segment_tokens: u32,
    pub overview_tokens: u32,
}

impl Default for Decoding {
    fn default() -> Self {
        Self {
            temperature: Some(0.0),
            top_k: Some(1),
            top_p: Some(1.0),
            seed: Some(42),
            context_tokens: 8192,
            segment_tokens: 1000,
            overview_tokens: 1000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Runtime {
    /// The llama.cpp release and where it ran.
    Local { tag: String, device: Device },
    /// The host of the address alone.
    Api { service: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Vulkan,
    Cpu,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Topic {
    pub label: String,
    pub segments: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub id: usize,
    pub start: f64,
    pub end: f64,
    pub heading: String,
    pub sentences: Vec<Sentence>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sentence {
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
pub(super) fn bounds(rows: &[Row]) -> Option<(f64, f64)> {
    let start = rows.iter().map(|row| row.start).reduce(f64::min)?;
    let end = rows.iter().map(|row| row.end).reduce(f64::max)?;
    Some((start, end))
}

pub(super) fn within_minute(start: f64, end: f64) -> bool {
    end <= round_millis(start + 60.0)
}

fn valid_range(start: f64, end: f64) -> bool {
    let whole = |seconds: f64| seconds.is_finite() && round_millis(seconds) == seconds;
    whole(start) && whole(end) && 0.0 <= start && start < end
}

impl Evidence {
    /// Includes pauses and the full extent of overlapping cues.
    pub(super) fn new(version: VersionId, rows: Vec<Row>) -> Option<Self> {
        let (start, end) = bounds(&rows)?;
        if !within_minute(start, end) {
            return None;
        }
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
            within_minute(self.start, self.end),
            "citation exceeds 60 seconds",
        )?;
        ensure(
            bounds(&self.rows) == Some((self.start, self.end)),
            "sentence's range does not bound its rows",
        )?;
        ensure(
            self.rows.is_sorted_by(|a, b| a.start <= b.start),
            "sentence's rows are out of order",
        )?;
        // Parsed cues have no hidden edits. A missing cue breaks a passage, while
        // generated row numbers can skip segments covered by the person's edits.
        if matches!(source, Source::Caption { .. }) {
            ensure(
                self.rows.windows(2).all(|rows| {
                    matches!((rows[0].id,rows[1].id),
                        (RowId::Cue(a),RowId::Cue(b)) if a.get().checked_add(1)==Some(b.get())
                    )
                }),
                "nonconsecutive caption cues",
            )?;
        }
        for row in &self.rows {
            row.check()?;
            ensure(ids.insert(row.id), "sentence cites a row twice")?;
            ensure(
                source.cites(row.id),
                "sentence cites a row its source cannot hold",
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
        ensure(
            valid_range(self.start, self.end),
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
        ensure(self.format == Self::FORMAT, "unknown format")?;
        let d = &self.decoding;
        self.source.check()?;
        match (&self.model, &self.runtime) {
            (
                Model::Local {
                    id,
                    version,
                    sha256,
                },
                Runtime::Local { tag, .. },
            ) => {
                ensure(
                    !id.trim().is_empty() && *version > 0,
                    "model needs an ID and a version from 1",
                )?;
                ensure_sha256(sha256, "the model hash")?;
                ensure(!tag.trim().is_empty(), "runtime needs a release tag")?;
                ensure(
                    d.temperature.is_some()
                        && d.top_k.is_some()
                        && d.top_p.is_some()
                        && d.seed.is_some(),
                    "a local run needs every decoding setting",
                )?;
            }
            (Model::Api { id }, Runtime::Api { service }) => {
                ensure(!id.trim().is_empty(), "model needs a name")?;
                ensure(is_host(service), "service is not a host name alone")?;
            }
            _ => return Err("mixes a local run with one through an API".to_owned()),
        }
        ensure(self.prompt > 0, "prompt version starts at 1")?;
        ensure(
            d.temperature.is_none_or(|t| t.is_finite() && t >= 0.0)
                && d.top_p.is_none_or(|p| (0.0..=1.0).contains(&p))
                && (1..d.context_tokens).contains(&d.segment_tokens)
                && (1..d.context_tokens).contains(&d.overview_tokens),
            "decoding settings are out of range",
        )?;
        ensure(
            (2..=4).contains(&self.overview.len())
                && self.overview.iter().all(|s| !s.trim().is_empty()),
            "overview needs two to four sentences",
        )?;
        ensure(
            !self.segments.is_empty() && self.segments.is_sorted_by(|a, b| a.start <= b.start),
            "needs segments in time order",
        )?;
        let mut labels = BTreeSet::new();
        ensure(!self.topics.is_empty(), "needs topics")?;
        for topic in &self.topics {
            let label = topic.label.trim();
            ensure(
                !label.is_empty() && labels.insert(label),
                "blank or duplicate topic",
            )?;
            let ids = &topic.segments;
            ensure(
                !ids.is_empty()
                    && ids.iter().all(|id| (1..=self.segments.len()).contains(id))
                    && ids.windows(2).all(|w| w[0] < w[1]),
                "invalid topic segment IDs",
            )?;
        }
        let mut cited = BTreeMap::new();
        for (i, segment) in self.segments.iter().enumerate() {
            ensure(
                segment.id == i + 1 && valid_range(segment.start, segment.end),
                "invalid segment ID or range",
            )?;
            ensure(
                !segment.heading.trim().is_empty() && !segment.sentences.is_empty(),
                "needs a heading and sentences",
            )?;
            let version = segment.sentences[0].evidence.version;
            for sentence in &segment.sentences {
                ensure(!sentence.text.trim().is_empty(), "sentence has no text")?;
                let evidence = &sentence.evidence;
                evidence.check(&self.source)?;
                ensure(evidence.version == version, "segment changes sound version")?;
                ensure(
                    segment.start <= evidence.start && evidence.end <= segment.end,
                    "citation outside segment",
                )?;
                for row in &evidence.rows {
                    let identity = (segment.id, row);
                    ensure(
                        cited
                            .insert(row.id, identity)
                            .is_none_or(|old| old == identity),
                        "conflicting cited row",
                    )?;
                }
            }
        }
        Ok(())
    }
}

impl Record for Summary {
    type Id = ItemId;
    const FORMAT: u64 = 2;
    const MIN_FORMAT: u64 = 2;

    fn id(&self) -> ItemId {
        self.item
    }

    fn validate(&self) -> Result<(), RecordError> {
        self.check().map_err(RecordError::Summary)
    }
}
