//! Transcripts beside an item's `item.json`. `transcript-generated.json` holds Fermata's last
//! successful run, which only a later run replaces, atomically and without history.
//! `transcript.json` holds the person's edits, which only the person changes, with replaced
//! records in `history/transcript/` as `user.json` keeps them.
//!
//! A write never replaces a record it cannot read, so a damaged file stays as it is until the
//! person repairs it.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::record::{
    Attachment, AttachmentKind, FolderRecord, Format, Item, ItemId, Record, RecordError,
    TranscriptSegmentId, VersionId, parse, serialize,
};
use super::{Archive, Error, JOINED_EDITS, ProblemKind, Result, Saved, read_record};
use crate::index::Workspace;
use crate::transcripts::{self, captions::Cue};

/// Names how [`stamp`] reads the records into the Workspace's cache. Change it too whenever
/// other transcript records count as valid or other attachments as caption files, since a scan does
/// not parse one whose stamp it knows and keeps the stamp of a folder whose listing stays the same,
/// and whenever a row has other grams, since a save writes only those of rows that changed.
pub(super) const DERIVATION: &str = "2";

/// A scan writes the transcripts of this many items to the index in one transaction, or fewer
/// once they hold this many rows.
const BATCH_ITEMS: usize = 64;
const BATCH_ROWS: usize = 20_000;

/// The speech model of a run, as its package manifest names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechModel {
    pub name: String,
    pub version: u32,
}

/// A stretch of an item in seconds with millisecond precision: on the item's clock, or with
/// `version` that version's own seconds where no map places them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranscriptSpan {
    start: f64,
    end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<VersionId>,
}

impl TranscriptSpan {
    /// Rounds both ends to milliseconds.
    pub fn new(start: f64, end: f64, version: Option<VersionId>) -> Self {
        Self {
            start: round_millis(start),
            end: round_millis(end),
            version,
        }
    }

    /// `start` to `end` seconds into `version`, moved onto the item's clock where the version's
    /// map places both ends, as a run places its times when it ends.
    pub fn on_version(item: &Item, version: VersionId, start: f64, end: f64) -> Self {
        let placed = (item.versions().iter().find(|listed| listed.id == version))
            .map(|listed| item.clock_map(listed))
            .and_then(|clock| Some((clock.to_item(start)?, clock.end_to_item(end)?)))
            .filter(|(start, end)| start < end);
        match placed {
            Some((start, end)) => Self::new(start, end, None),
            None => Self::new(start, end, Some(version)),
        }
    }

    pub fn start(&self) -> f64 {
        self.start
    }

    pub fn end(&self) -> f64 {
        self.end
    }

    /// The version whose own seconds these are, or `None` on the item's clock.
    pub fn version(&self) -> Option<VersionId> {
        self.version
    }

    /// Times in whole milliseconds, at least 0, with the start first.
    fn valid(&self) -> bool {
        let whole = |seconds: f64| seconds.is_finite() && round_millis(seconds) == seconds;
        whole(self.start) && whole(self.end) && 0.0 <= self.start && self.start < self.end
    }
}

/// Rounds to whole milliseconds, as transcript times are kept.
pub(crate) fn round_millis(seconds: f64) -> f64 {
    (seconds * 1000.0).round() / 1000.0
}

/// One segment of a run, in time order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    start: f64,
    end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<VersionId>,
    pub text: String,
}

impl Segment {
    pub fn new(span: TranscriptSpan, text: impl Into<String>) -> Self {
        Self {
            start: span.start,
            end: span.end,
            version: span.version,
            text: text.into(),
        }
    }

    pub fn span(&self) -> TranscriptSpan {
        TranscriptSpan {
            start: self.start,
            end: self.end,
            version: self.version,
        }
    }
}

/// Contents of `transcript-generated.json`: the item's last successful run. It keeps no tokens,
/// scores or partial runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratedTranscript {
    format: Format,
    item: ItemId,
    pub model: SpeechModel,
    /// The transcribed version.
    pub input: VersionId,
    /// The detector model version whose analysis set [`Self::skipped`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub singing: Option<u32>,
    /// Singing that the run left out.
    #[serde(default)]
    pub skipped: Vec<TranscriptSpan>,
    pub started: Timestamp,
    pub finished: Timestamp,
    pub segments: Vec<Segment>,
}

impl GeneratedTranscript {
    pub fn new(
        item: ItemId,
        model: SpeechModel,
        input: VersionId,
        started: Timestamp,
        finished: Timestamp,
    ) -> Self {
        Self {
            format: Format,
            item,
            model,
            input,
            singing: None,
            skipped: Vec::new(),
            started,
            finished,
            segments: Vec::new(),
        }
    }

    pub fn item(&self) -> ItemId {
        self.item
    }

    /// Versions that times name, besides the input.
    fn versions(&self) -> impl Iterator<Item = VersionId> + '_ {
        (self.skipped.iter().copied())
            .chain(self.segments.iter().map(Segment::span))
            .filter_map(|span| span.version)
    }
}

impl FolderRecord for GeneratedTranscript {
    const FILE: &str = "transcript-generated.json";
}

impl Record for GeneratedTranscript {
    type Id = ItemId;

    fn id(&self) -> ItemId {
        self.item
    }

    fn validate(&self) -> std::result::Result<(), RecordError> {
        // Time order holds within each clock, since a map can move a later stretch earlier.
        let mut last = std::collections::BTreeMap::new();
        let ordered = self.segments.iter().all(|segment| {
            let span = segment.span();
            let previous = last.insert(span.version, span.start);
            span.valid()
                && !segment.text.trim().is_empty()
                && previous.is_none_or(|previous| previous <= span.start)
        });
        if ordered
            && self.skipped.iter().all(TranscriptSpan::valid)
            && !self.model.name.trim().is_empty()
            && self.started <= self.finished
        {
            Ok(())
        } else {
            Err(RecordError::Transcript)
        }
    }
}

/// Which source the person chose to show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum TranscriptSource {
    /// Fermata's transcript with the person's edits.
    Generated,
    /// A caption attachment, by its file name.
    Caption(String),
}

const GENERATED: &str = "generated";

impl From<String> for TranscriptSource {
    fn from(name: String) -> Self {
        if name == GENERATED {
            Self::Generated
        } else {
            Self::Caption(name)
        }
    }
}

impl From<TranscriptSource> for String {
    fn from(source: TranscriptSource) -> Self {
        match source {
            TranscriptSource::Generated => GENERATED.to_owned(),
            TranscriptSource::Caption(file) => file,
        }
    }
}

/// A segment of the person's. It hides every generated segment whose middle it covers, and
/// empty text only hides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditSegment {
    id: TranscriptSegmentId,
    start: f64,
    end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<VersionId>,
    pub text: String,
}

impl EditSegment {
    pub fn new(span: TranscriptSpan, text: impl Into<String>) -> Self {
        Self::with_id(TranscriptSegmentId::generate(), span, text.into())
    }

    pub(crate) fn with_id(id: TranscriptSegmentId, span: TranscriptSpan, text: String) -> Self {
        Self {
            id,
            start: span.start,
            end: span.end,
            version: span.version,
            text,
        }
    }

    pub fn id(&self) -> TranscriptSegmentId {
        self.id
    }

    pub fn span(&self) -> TranscriptSpan {
        TranscriptSpan {
            start: self.start,
            end: self.end,
            version: self.version,
        }
    }
}

/// Contents of `transcript.json`: the person's edits of an item's transcript.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranscriptEdits {
    format: Format,
    item: ItemId,
    revision: u64,
    edited: Timestamp,
    /// Omitted until the person chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TranscriptSource>,
    #[serde(default)]
    pub segments: Vec<EditSegment>,
}

impl TranscriptEdits {
    /// An unsaved first edit. For later edits clone the current record.
    pub fn new(item: ItemId) -> Self {
        Self {
            format: Format,
            item,
            revision: 0,
            edited: Timestamp::UNIX_EPOCH,
            source: None,
            segments: Vec::new(),
        }
    }

    pub fn item(&self) -> ItemId {
        self.item
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn edited(&self) -> Timestamp {
        self.edited
    }

    pub fn segment_mut(&mut self, id: TranscriptSegmentId) -> Option<&mut EditSegment> {
        self.segments.iter_mut().find(|segment| segment.id == id)
    }

    /// Returns whether the segment was there. Removing a segment restores what it hid.
    pub fn remove_segment(&mut self, id: TranscriptSegmentId) -> bool {
        let before = self.segments.len();
        self.segments.retain(|segment| segment.id != id);
        self.segments.len() != before
    }

    fn same_edits(&self, other: &Self) -> bool {
        self.source == other.source && self.segments == other.segments
    }
}

impl FolderRecord for TranscriptEdits {
    const FILE: &str = "transcript.json";
    const HISTORY: &str = "history/transcript";
}

impl Record for TranscriptEdits {
    type Id = ItemId;

    fn id(&self) -> ItemId {
        self.item
    }

    fn validate(&self) -> std::result::Result<(), RecordError> {
        let mut ids = BTreeSet::new();
        let source = match &self.source {
            Some(TranscriptSource::Caption(file)) => super::Attachment::is_valid_name(file),
            _ => true,
        };
        if self.revision > 0
            && source
            && (self.segments.iter())
                .all(|segment| segment.span().valid() && ids.insert(segment.id))
        {
            Ok(())
        } else {
            Err(RecordError::Transcript)
        }
    }
}

/// Both records of an item, either of which may be absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub generated: Option<GeneratedTranscript>,
    pub edits: Option<TranscriptEdits>,
}

impl Transcript {
    /// The names of both record files in the item's folder.
    pub const FILES: [&str; 2] = [GeneratedTranscript::FILE, TranscriptEdits::FILE];
}

/// A record file's bytes if it is there, or why they cannot be read.
type Bytes = std::result::Result<Option<Vec<u8>>, ProblemKind>;

/// Reads a record file named in `names`, the folder's file names.
fn read_bytes(dir: &Path, file: &str, names: Option<&BTreeSet<String>>) -> Bytes {
    if names.is_some_and(|names| !names.contains(file)) {
        return Ok(None);
    }
    match fs::read(dir.join(file)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ProblemKind::Unreadable(error.to_string())),
    }
}

/// A record file of an item.
enum RecordFile<R> {
    /// As the folder holds it.
    Read(Bytes),
    /// As a save just read or wrote it, with the record in its bytes.
    Held(Vec<u8>, R),
}

impl<R: FolderRecord<Id = ItemId>> RecordFile<R> {
    fn read(dir: &Path, names: Option<&BTreeSet<String>>) -> Self {
        Self::Read(read_bytes(dir, R::FILE, names))
    }

    /// The file's bytes if it is there, or `None` when they cannot be read.
    fn bytes(&self) -> Option<Option<&[u8]>> {
        match self {
            Self::Read(bytes) => bytes.as_ref().ok().map(Option::as_deref),
            Self::Held(bytes, _) => Some(Some(bytes)),
        }
    }

    /// The record, which must be `item`'s, or the file's name and why it is unusable.
    fn parse(self, item: ItemId) -> std::result::Result<Option<R>, (String, ProblemKind)> {
        let bytes = match self {
            Self::Read(bytes) => bytes,
            Self::Held(_, record) => return Ok(Some(record)),
        };
        let parsed = bytes.and_then(|bytes| {
            let Some(bytes) = bytes else {
                return Ok(None);
            };
            match parse::<R>(&bytes) {
                Ok(record) if record.id() == item => Ok(Some(record)),
                Ok(record) => Err(ProblemKind::InvalidRecord(format!(
                    "it belongs to item {}",
                    record.id()
                ))),
                Err(error) => Err(ProblemKind::InvalidRecord(error.to_string())),
            }
        });
        parsed.map_err(|kind| (R::FILE.to_owned(), kind))
    }
}

impl<R> From<Option<(Vec<u8>, R)>> for RecordFile<R> {
    fn from(read: Option<(Vec<u8>, R)>) -> Self {
        read.map_or(Self::Read(Ok(None)), |(bytes, record)| {
            Self::Held(bytes, record)
        })
    }
}

/// Each unusable file's name and why.
pub(super) type Problems = Vec<(String, ProblemKind)>;

/// An item's transcript records and the cues of its caption files in the item's order, as the
/// Workspace caches them under `stamp`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cached {
    pub stamp: String,
    /// The item's record as read with them.
    pub item: Item,
    pub transcript: Transcript,
    /// Each caption file's name and cues on its own seconds.
    pub captions: Vec<(String, Vec<Cue>)>,
}

impl Cached {
    /// How many rows the Workspace holds of it.
    fn rows(&self) -> usize {
        let Transcript { generated, edits } = &self.transcript;
        generated.as_ref().map_or(0, |run| run.segments.len())
            + edits.as_ref().map_or(0, |edits| edits.segments.len())
            + (self.captions.iter().map(|(_, cues)| cues.len())).sum::<usize>()
    }
}

/// An item's transcript files as they lie in its folder, before any record is parsed. Caption
/// bytes are not read, so a scan stays quick.
struct Files<'a> {
    generated: RecordFile<GeneratedTranscript>,
    edits: RecordFile<TranscriptEdits>,
    /// Each caption file with its size and modification time.
    captions: Vec<(&'a Attachment, Option<(u64, u128)>)>,
}

impl<'a> Files<'a> {
    fn read(dir: &Path, item: &'a Item, names: Option<&BTreeSet<String>>) -> Self {
        let generated = RecordFile::read(dir, names);
        Self::with(generated, RecordFile::read(dir, names), dir, item, names)
    }

    fn with(
        generated: RecordFile<GeneratedTranscript>,
        edits: RecordFile<TranscriptEdits>,
        dir: &Path,
        item: &'a Item,
        names: Option<&BTreeSet<String>>,
    ) -> Self {
        Self {
            generated,
            edits,
            captions: (transcripts::caption_files(item))
                .filter(|attachment| names.is_none_or(|names| names.contains(&attachment.file)))
                .filter_map(
                    |attachment| match fs::metadata(dir.join(&attachment.file)) {
                        Ok(found) => Some((attachment, Some(file_stamp(&found)))),
                        Err(error) if error.kind() == ErrorKind::NotFound => None,
                        Err(_) => Some((attachment, None)),
                    },
                )
                .collect(),
        }
    }

    /// Whether each file of the item that `names` lists was read, or its size and time.
    fn all_there(&self, item: &Item, names: &BTreeSet<String>) -> bool {
        let listed = |file: &str| names.contains(file);
        let [generated, edits] = Transcript::FILES.map(listed);
        let captions = transcripts::caption_files(item).filter(|caption| listed(&caption.file));
        generated == matches!(self.generated.bytes(), Some(Some(_)))
            && edits == matches!(self.edits.bytes(), Some(Some(_)))
            && captions.count()
                == (self.captions.iter())
                    .filter(|(_, file)| file.is_some())
                    .count()
    }

    /// The stamp of the records' bytes and the caption files' names, sizes and modification
    /// times. `None` when the item has neither record nor caption file, or a record cannot be
    /// read.
    fn stamp(&self) -> Option<String> {
        let (generated, edits) = (self.generated.bytes()?, self.edits.bytes()?);
        if generated.is_none() && edits.is_none() && self.captions.is_empty() {
            return None;
        }
        Some(stamp(generated, edits, &self.captions))
    }

    fn parse(self, item: ItemId) -> std::result::Result<Transcript, Problems> {
        match (self.generated.parse(item), self.edits.parse(item)) {
            (Ok(generated), Ok(edits)) => Ok(Transcript { generated, edits }),
            (generated, edits) => Err([generated.err(), edits.err()]
                .into_iter()
                .flatten()
                .collect()),
        }
    }

    /// What the Workspace caches of `item`, whose folder is `dir`: both records and the cues of
    /// each caption file. `Ok(None)` when the item has none. `Err` when a file cannot be read now.
    fn cached(self, dir: &Path, item: &Item) -> std::result::Result<Option<Cached>, ()> {
        let stamp = self.stamp();
        let listed: Vec<_> = (self.captions.iter())
            .map(|(attachment, _)| *attachment)
            .collect();
        let transcript = self.parse(item.id()).map_err(|_| ())?;
        let Some(stamp) = stamp else {
            return Ok(None);
        };
        let mut captions = Vec::new();
        for attachment in listed {
            let bytes = fs::read(dir.join(&attachment.file)).map_err(|_| ())?;
            let cues = transcripts::captions::cues(attachment, &bytes).unwrap_or_default();
            captions.push((attachment.file.clone(), cues));
        }
        Ok(Some(Cached {
            stamp,
            item: item.clone(),
            transcript,
            captions,
        }))
    }
}

/// The stamp of the item's transcripts in `dir`, whose file names are `names`, once both records
/// are known to be usable. `None` when the item has no transcript. And whether each of these files
/// that `names` lists was there. `known` is a stamp of this item that a [`Transcript`] was read
/// under before, and the same one now means the same bytes, which are not parsed again.
pub(super) fn read_stamp(
    dir: &Path,
    item: &Item,
    names: &BTreeSet<String>,
    known: Option<&String>,
) -> std::result::Result<(Option<String>, bool), Problems> {
    let files = Files::read(dir, item, Some(names));
    let stamp = files.stamp();
    let whole = files.all_there(item, names);
    if stamp.is_none() || stamp.as_ref() != known {
        files.parse(item.id())?;
    }
    Ok((stamp, whole))
}

/// A caption file's size and modification time in nanoseconds, which change when it does.
fn file_stamp(found: &fs::Metadata) -> (u64, u128) {
    let modified = (found.modified().ok())
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    (found.len(), modified)
}

/// Names the records' bytes and the caption files, so the Workspace reads only items whose
/// transcripts changed.
fn stamp(
    generated: Option<&[u8]>,
    edits: Option<&[u8]>,
    captions: &[(&Attachment, Option<(u64, u128)>)],
) -> String {
    let mut hash = Sha256::new();
    hash.update(DERIVATION.as_bytes());
    let mut part = |bytes: Option<&[u8]>| match bytes {
        Some(bytes) => {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        }
        None => hash.update(u64::MAX.to_be_bytes()),
    };
    part(generated);
    part(edits);
    for (attachment, file) in captions {
        part(Some(attachment.file.as_bytes()));
        part(Some(
            serde_json::to_string(&attachment.kind)
                .unwrap_or_default()
                .as_bytes(),
        ));
        match file {
            Some((size, modified)) => {
                part(Some(&size.to_be_bytes()));
                part(Some(&modified.to_be_bytes()));
            }
            None => part(None),
        }
    }
    format!("{:x}", hash.finalize())
}

impl Archive {
    /// Replaces the item's `transcript-generated.json` with a successful run's result,
    /// atomically and without history. Refuses to replace a record it cannot read. Every time
    /// must name a version the item lists, as must the input. After an error, retry with the
    /// same arguments.
    pub fn save_generated_transcript(
        &mut self,
        record: &GeneratedTranscript,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let id = record.item;
        let (_, folder, _, item) = self.read_item(id)?;
        let dir = self.root.join(folder);
        let previous = read_record::<GeneratedTranscript>(&dir, id)?;
        let listed = |version: VersionId| item.versions().iter().any(|v| v.id == version);
        if let Some(version) = std::iter::once(record.input)
            .chain(record.versions())
            .find(|&version| !listed(version))
        {
            return Err(Error::UnknownVersion(version));
        }
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(GeneratedTranscript::FILE),
            source,
        })?;
        let bytes = serialize(record);
        if previous.is_none_or(|(old, _)| old != bytes) {
            self.replace_record(&dir, GeneratedTranscript::FILE, &bytes)?;
        }
        let generated = RecordFile::Held(bytes, record.clone());
        let edits = RecordFile::read(&dir, None);
        Ok(self.saved_transcript(id, &dir, generated, edits, workspace))
    }

    /// Saves the person's edits at `at` and leaves the record as saved in `draft`. The draft's
    /// revision must still be current, so a stale edit fails with [`Error::Changed`]. Reload after
    /// a stale or interrupted edit. Keeps the replaced record in `history/transcript/` unless it
    /// was saved within [`JOINED_EDITS`] of `at`. A segment that is new or moves to another
    /// version must name a version the item lists, and a newly chosen caption a `subtitles` or
    /// `automatic_captions` attachment it lists. An edit that changes nothing writes nothing.
    pub fn save_transcript_edits(
        &mut self,
        draft: &mut TranscriptEdits,
        at: Timestamp,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let id = draft.item;
        let (_, folder, _, item) = self.read_item(id)?;
        let dir = self.root.join(folder);
        let path = dir.join(TranscriptEdits::FILE);
        let previous = read_record::<TranscriptEdits>(&dir, id)?;
        let empty = TranscriptEdits::new(id);
        let before = previous.as_ref().map_or(&empty, |(_, record)| record);
        if draft.revision != before.revision {
            return Err(Error::Changed(path));
        }
        if draft.same_edits(before) {
            // A retry after an interrupted save still brings the catalog and index up to it.
            let generated = RecordFile::read(&dir, None);
            return Ok(self.saved_transcript(id, &dir, generated, previous.into(), workspace));
        }
        let kept: BTreeSet<_> = (before.segments.iter())
            .map(|segment| (segment.id, segment.version))
            .collect();
        if let Some(version) = (draft.segments.iter())
            .filter(|segment| !kept.contains(&(segment.id, segment.version)))
            .filter_map(|segment| segment.version)
            .find(|&version| !item.versions().iter().any(|v| v.id == version))
        {
            return Err(Error::UnknownVersion(version));
        }
        if draft.source != before.source
            && let Some(TranscriptSource::Caption(file)) = &draft.source
            && !(item.attachments().iter()).any(|a| {
                a.file == *file
                    && matches!(
                        a.kind,
                        AttachmentKind::Subtitles(_) | AttachmentKind::AutomaticCaptions(_)
                    )
            })
        {
            return Err(Error::AttachmentName(file.clone()));
        }
        let mut record = draft.clone();
        record.revision = (record.revision.checked_add(1)).ok_or(Error::InvalidRecord {
            path: path.clone(),
            source: RecordError::Transcript,
        })?;
        record.edited = at;
        record
            .validate()
            .map_err(|source| Error::InvalidRecord { path, source })?;
        let kept = previous
            .filter(|(_, old)| at.duration_since(old.edited).abs() >= JOINED_EDITS)
            .map(|(bytes, _)| bytes);
        let bytes = self.publish_record(&dir, &record, kept)?;
        draft.clone_from(&record);
        let generated = RecordFile::read(&dir, None);
        let edits = RecordFile::Held(bytes, record);
        Ok(self.saved_transcript(id, &dir, generated, edits, workspace))
    }

    /// Both transcript records of the item as they are on disk, without the model.
    pub fn read_transcript(&self, id: ItemId) -> Result<Transcript> {
        let dir = self.item_folder(id)?;
        self.verify_root()?;
        let generated = read_record::<GeneratedTranscript>(&dir, id)?;
        let edits = read_record::<TranscriptEdits>(&dir, id)?;
        Ok(Transcript {
            generated: generated.map(|(_, record)| record),
            edits: edits.map(|(_, record)| record),
        })
    }

    /// Puts the item's transcripts after a save in the catalog and the index. An unreadable
    /// record or caption file leaves the item out of the index, as a scan does.
    fn saved_transcript(
        &mut self,
        id: ItemId,
        dir: &Path,
        generated: RecordFile<GeneratedTranscript>,
        edits: RecordFile<TranscriptEdits>,
        workspace: &mut Workspace,
    ) -> Saved {
        let read = self.cache_files(id, dir, generated, edits);
        self.index(workspace, |workspace, archive| {
            workspace.save_transcripts(archive.id, [(id, read.as_ref())])
        })
    }

    /// Reads the item's transcripts in `dir` and keeps their stamp in the catalog, or drops it
    /// when they cannot be read or the item has none.
    pub(super) fn cache_transcript(&mut self, id: ItemId, dir: &Path) -> Option<Cached> {
        let generated = RecordFile::read(dir, None);
        self.cache_files(id, dir, generated, RecordFile::read(dir, None))
    }

    /// As [`Self::cache_transcript`], with the records as given.
    fn cache_files(
        &mut self,
        id: ItemId,
        dir: &Path,
        generated: RecordFile<GeneratedTranscript>,
        edits: RecordFile<TranscriptEdits>,
    ) -> Option<Cached> {
        let read = (self.catalog.items.get(&id)).and_then(|entry| {
            let files = Files::with(generated, edits, dir, &entry.record, None);
            files.cached(dir, &entry.record).ok().flatten()
        });
        match &read {
            Some(read) => self.catalog.transcripts.insert(id, read.stamp.clone()),
            None => self.catalog.transcripts.remove(&id),
        };
        read
    }

    /// Reads the transcripts of items whose cached rows are stale. A record or caption file that
    /// cannot be read now stays out of the index until the next scan finds it readable.
    pub(super) fn index_transcripts(
        &mut self,
        workspace: &mut Workspace,
    ) -> crate::index::Result<()> {
        let cached = workspace.transcript_stamps()?;
        let stale: Vec<_> = (self.catalog.transcripts.iter())
            .filter(|(id, stamp)| cached.get(id) != Some(stamp))
            .map(|(id, _)| *id)
            .collect();
        let (mut batch, mut rows) = (Vec::new(), 0);
        for id in stale {
            let Some(entry) = self.catalog.items.get(&id) else {
                continue;
            };
            let dir = self.root.join(&entry.folder);
            let files = Files::read(&dir, &entry.record, None);
            if let Ok(Some(read)) = files.cached(&dir, &entry.record) {
                rows += read.rows();
                batch.push((id, read));
            }
            if batch.len() >= BATCH_ITEMS || rows >= BATCH_ROWS {
                self.index_batch(std::mem::take(&mut batch), workspace)?;
                rows = 0;
            }
        }
        self.index_batch(batch, workspace)
    }

    fn index_batch(
        &mut self,
        batch: Vec<(ItemId, Cached)>,
        workspace: &mut Workspace,
    ) -> crate::index::Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let read = batch.iter().map(|(id, read)| (*id, Some(read)));
        workspace.save_transcripts(self.id, read)?;
        let stamps = batch.into_iter().map(|(id, read)| (id, read.stamp));
        self.catalog.transcripts.extend(stamps);
        Ok(())
    }
}
