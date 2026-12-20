use std::fs;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::Path;

use super::sound::Sound;
use super::{Audio, Evidence, Row, RowId, Source, Summary, digest};
use crate::archive::music::Timebase;
use crate::archive::{
    Clock, GeneratedTranscript, Item, ItemId, ROUNDING, Result, TranscriptEdits, TranscriptSource,
    TranscriptSpan, VersionId, read_record, round_millis,
};
use crate::music::remote_version;
use crate::transcripts::{self, Pick, captions};

/// The most rows a generated claim may cite.
pub const MAX_ROWS: usize = 4;

/// One transcript source's rows, split into passages a claim may cite.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub item: ItemId,
    pub input: VersionId,
    pub source: Source,
    pub passages: Vec<Passage>,
}

/// Consecutive rows that one saved version plays without a break.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub version: VersionId,
    pub rows: Vec<Row>,
}

impl Passage {
    /// Copies a claim's rows from a zero-based, half-open range, never from model text. `None`
    /// when empty, past the passage or over [`MAX_ROWS`].
    pub fn evidence(&self, range: Range<usize>) -> Option<Evidence> {
        let rows = self.rows.get(range)?;
        if rows.len() > MAX_ROWS {
            return None;
        }
        Evidence::new(self.version, rows.to_vec())
    }
}

impl Snapshot {
    /// Whether the run read this content from the same input, and cites only rows that follow
    /// each other in one passage.
    pub(super) fn matches(&self, record: &Summary) -> bool {
        self.input == record.input
            && self.source.same_content(&record.source)
            && record.claims.iter().all(|claim| {
                let evidence = &claim.evidence;
                !evidence.rows.is_empty()
                    && self.passages.iter().any(|passage| {
                        evidence.version == passage.version
                            && (passage.rows)
                                .windows(evidence.rows.len())
                                .any(|rows| rows == evidence.rows)
                    })
            })
    }
}

/// A row of the source with its seconds on its own clock.
struct Shown {
    row: Row,
    own: TranscriptSpan,
    /// `row`'s seconds before rounding, which the checks against maps use.
    placed: (f64, f64),
}

/// A source's rows in shown order, `None` where a row does not place or holds no text. No
/// passage crosses skipped singing or a row that does not place, wherever it lies.
struct Read {
    source: Source,
    rows: Vec<Option<Shown>>,
    skipped: Vec<TranscriptSpan>,
    unplaced: Vec<TranscriptSpan>,
    /// The version Fermata's run transcribed.
    input: Option<VersionId>,
}

/// The source as it stands now, compared by content alone.
pub(super) fn current(dir: &Path, item: &Item, source: &Source) -> bool {
    matches!(read(dir, item, &source.name()), Ok(Some(now)) if now.source.same_content(source))
}

/// The source the item's `스크립트` tab shows.
pub(super) fn shown(dir: &Path, item: &Item, audio: &[Audio]) -> Result<Option<Snapshot>> {
    let (fermata, choice) = generated(dir, item)?;
    let has_rows = |file: &str| caption(dir, item, file).is_some_and(|read| !read.rows.is_empty());
    let read = match transcripts::shown_source(
        item,
        choice.as_ref(),
        !fermata.rows.is_empty(),
        has_rows,
    ) {
        None => None,
        Some(TranscriptSource::Generated) => Some(fermata),
        Some(TranscriptSource::Caption(file)) => caption(dir, item, &file),
    };
    Ok(read.and_then(|read| snapshot(dir, item, audio, read)))
}

/// The named source, whether or not the item shows it.
pub(super) fn of(
    dir: &Path,
    item: &Item,
    name: &TranscriptSource,
    audio: &[Audio],
) -> Result<Option<Snapshot>> {
    Ok(read(dir, item, name)?.and_then(|read| snapshot(dir, item, audio, read)))
}

fn snapshot(dir: &Path, item: &Item, audio: &[Audio], read: Read) -> Option<Snapshot> {
    let input = item.representative()?.id;
    let source = read.source.clone();
    let passages = split(item, &Sound::new(dir, item, audio), read);
    (!passages.is_empty()).then(|| Snapshot {
        item: item.id(),
        input,
        source,
        passages,
    })
}

fn read(dir: &Path, item: &Item, name: &TranscriptSource) -> Result<Option<Read>> {
    match name {
        TranscriptSource::Generated => Ok(Some(generated(dir, item)?.0)),
        TranscriptSource::Caption(file) => Ok(caption(dir, item, file)),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "transcript times are whole milliseconds far below i64's range"
)]
fn whole_millis(seconds: f64) -> i64 {
    (seconds * 1000.0).round() as i64
}

fn position(index: usize) -> NonZeroUsize {
    NonZeroUsize::MIN.saturating_add(index)
}

/// Fermata's transcript with the person's edits, and the person's choice of source.
fn generated(dir: &Path, item: &Item) -> Result<(Read, Option<TranscriptSource>)> {
    let run = read_record::<GeneratedTranscript>(dir, item.id())?;
    let edits = read_record::<TranscriptEdits>(dir, item.id())?.map(|(_, record)| record);
    let segments = run
        .as_ref()
        .map_or(&[][..], |(_, run)| run.segments.as_slice());
    let added = edits
        .as_ref()
        .map_or(&[][..], |edits| edits.segments.as_slice());
    let tuples: Vec<_> = (added.iter())
        .map(|edit| {
            let span = edit.span();
            let (start, end) = (whole_millis(span.start()), whole_millis(span.end()));
            (edit.id(), start, end, span.version(), &edit.text)
        })
        .collect();
    let source = Source::Generated {
        sha256: run.as_ref().map(|(bytes, _)| digest(bytes)),
        revision: edits.as_ref().map_or(0, TranscriptEdits::revision),
        edits: digest(&serde_json::to_vec(&tuples).expect("segment tuples serialize")),
    };
    let mut rows = Vec::new();
    let mut unplaced = Vec::new();
    for pick in transcripts::shown_order(item, segments, added) {
        let (id, own, text) = match pick {
            Pick::Generated(at) => {
                let segment = &segments[at];
                (RowId::Segment(position(at)), segment.span(), &segment.text)
            }
            Pick::Edited(at) => {
                let edit = &added[at];
                (RowId::Edit(edit.id()), edit.span(), &edit.text)
            }
        };
        if place(item, own).is_none() {
            unplaced.push(own);
        }
        rows.push(shown_row(item, id, own, text));
    }
    let input = run.as_ref().map(|(_, run)| run.input);
    let skipped = run.map_or_else(Vec::new, |(_, run)| run.skipped);
    let choice = edits.and_then(|edits| edits.source);
    Ok((
        Read {
            source,
            rows,
            skipped,
            unplaced,
            input,
        },
        choice,
    ))
}

/// A listed caption attachment Fermata reads. `None` when it is missing or unreadable.
fn caption(dir: &Path, item: &Item, name: &str) -> Option<Read> {
    let attachment = transcripts::caption_files(item).find(|a| a.file == name)?;
    let bytes = fs::read(dir.join(name)).ok()?;
    let cues = captions::cues(attachment, &bytes)?;
    // `None` when the online video's seconds count on no saved version.
    let clock = match transcripts::caption_clock(item) {
        Timebase::Item => Some(None),
        Timebase::RemoteVod => remote_version(item).map(|remote| Some(remote.id)),
        Timebase::Version(id) => Some(Some(id)),
    };
    let mut unplaced = Vec::new();
    let rows = (cues.into_iter().enumerate())
        .map(|(at, cue)| {
            let own = TranscriptSpan::new(cue.start, cue.end, clock?);
            if place(item, own).is_none() {
                unplaced.push(own);
            }
            shown_row(item, RowId::Cue(position(at)), own, &cue.text)
        })
        .collect();
    Some(Read {
        source: Source::Caption {
            name: name.to_owned(),
            sha256: digest(&bytes),
        },
        rows,
        skipped: Vec::new(),
        unplaced,
        input: None,
    })
}

fn clock(item: &Item, version: Option<VersionId>) -> Option<Clock<'_>> {
    match version {
        Some(id) => Some(item.clock_map(item.versions().iter().find(|v| v.id == id)?)),
        None => Some(Clock::Own),
    }
}

/// Whole milliseconds on the item's clock, where one measured stretch holds the span.
/// Seconds on the item's clock, unrounded, where one measured stretch holds the span.
fn place(item: &Item, span: TranscriptSpan) -> Option<(f64, f64)> {
    clock(item, span.version())?.interval_to_item(span.start(), span.end())
}

/// `None` where the row does not place in whole milliseconds or holds no text.
fn shown_row(item: &Item, id: RowId, own: TranscriptSpan, text: &str) -> Option<Shown> {
    let placed = place(item, own)?;
    let row = Row {
        id,
        start: round_millis(placed.0),
        end: round_millis(placed.1),
        text: text.to_owned(),
    };
    row.check().ok()?;
    Some(Shown { row, own, placed })
}

/// A stretch no passage crosses, with its seconds on the item's clock where they place.
type Barrier = (TranscriptSpan, Option<(f64, f64)>);

fn barriers(item: &Item, spans: &[TranscriptSpan]) -> Vec<Barrier> {
    (spans.iter())
        .map(|&span| (span, place(item, span)))
        .collect()
}

/// Seconds on `version`'s own clock from `placed.0` to `placed.1` on the item's clock, where its
/// map measures both and keeps broadcast order, so nothing outside them on its clock falls
/// between them on the item's.
fn to_version(item: &Item, version: VersionId, placed: (f64, f64)) -> Option<(f64, f64)> {
    let clock = known_clock(item, version)?;
    let ordered = (clock.measured().windows(2))
        .all(|pair| pair[0].broadcast + pair[0].length <= pair[1].broadcast + ROUNDING);
    let (start, end) = (clock.to_version(placed.0)?, clock.end_to_version(placed.1)?);
    (ordered && start <= end).then_some((start, end))
}

/// A listed or discarded version's clock. A discarded version's map still says where its
/// seconds fell, though its rows no longer place.
fn known_clock(item: &Item, version: VersionId) -> Option<Clock<'_>> {
    let trashed = item.trash().iter().map(|trashed| &trashed.version);
    (item.versions().iter().chain(trashed))
        .find(|known| known.id == version)
        .map(|known| item.clock_map(known))
}

/// Whether one measured stretch of the run's input holds `placed`, so the run heard everything
/// between two rows there. `false` once the input and its map are gone.
fn heard(item: &Item, input: VersionId, placed: (f64, f64)) -> bool {
    match known_clock(item, input) {
        Some(Clock::Own) => true,
        Some(clock) => (clock.measured().iter()).any(|span| {
            span.broadcast - ROUNDING <= placed.0
                && placed.1 <= span.broadcast + span.length + ROUNDING
        }),
        None => false,
    }
}

/// Whether a barrier falls in `own` seconds on `clock`, or in `placed` on the item's clock.
/// One that does not place is sought on its own clock, through its version's map. `None` when
/// that map does not measure both ends of `placed`, so the barrier could lie anywhere.
fn crosses(
    item: &Item,
    barriers: &[Barrier],
    clock: Option<VersionId>,
    own: (f64, f64),
    placed: (f64, f64),
) -> Option<bool> {
    let overlaps = |(a, b): (f64, f64), (c, d): (f64, f64)| a < d && c < b;
    let mut unknown = false;
    for &(span, at) in barriers {
        let theirs = (span.start(), span.end());
        let found = if span.version() == clock {
            Some(overlaps(theirs, own))
        } else if let Some(at) = at {
            Some(overlaps(at, placed))
        } else {
            (span.version())
                .and_then(|version| to_version(item, version, placed))
                .map(|range| overlaps(theirs, range))
        };
        match found {
            Some(true) => return Some(true),
            Some(false) => {}
            None => unknown = true,
        }
    }
    (!unknown).then_some(false)
}

/// Whether `next` continues `previous` in its source: both count one clock that holds them
/// without a cut, in order, with no barrier between them, and where Fermata ran, its input
/// measured all between them. A person's correction can only repeat what the run heard.
fn follows(
    item: &Item,
    input: Option<VersionId>,
    barriers: &[Barrier],
    previous: &Shown,
    next: &Shown,
) -> bool {
    let (a, b) = (previous.own, next.own);
    let own = (a.start(), a.end().max(b.end()));
    let placed = (previous.placed.0, previous.placed.1.max(next.placed.1));
    let heard = |input| heard(item, input, placed);
    a.version() == b.version()
        && a.start() <= b.start()
        && previous.placed.0 <= next.placed.0
        && input.is_none_or(heard)
        && clock(item, a.version())
            .and_then(|clock| clock.interval_to_item(own.0, own.1))
            .is_some()
        && crosses(item, barriers, a.version(), own, placed) == Some(false)
}

/// Joins neighbouring rows into passages where nothing can fall between them: each row
/// [`follows`] the one before, and the passage's version alone plays all of it. A change of
/// version starts a passage, and a row in skipped singing is left out.
fn split(item: &Item, sound: &Sound, read: Read) -> Vec<Passage> {
    let skipped = barriers(item, &read.skipped);
    let all: Vec<Barrier> = (skipped.iter().copied())
        .chain(barriers(item, &read.unplaced))
        .collect();
    // Each passage with its unrounded seconds on the item's clock.
    let mut passages: Vec<(Passage, (f64, f64))> = Vec::new();
    // The last passage's last row, while the next row may join it.
    let mut last: Option<Shown> = None;
    for shown in read.rows {
        let shown = shown.filter(|s| {
            let own = (s.own.start(), s.own.end());
            crosses(item, &skipped, s.own.version(), own, s.placed) != Some(true)
        });
        let Some(shown) = shown else {
            last = None;
            continue;
        };
        let hull = (passages.last()).map(|(_, hull)| (hull.0, hull.1.max(shown.placed.1)));
        let joins = (last.as_ref().zip(passages.last()).zip(hull)).is_some_and(
            |((previous, (passage, _)), hull)| {
                follows(item, read.input, &all, previous, &shown)
                    && sound.sole(hull.0, hull.1) == Some(passage.version)
            },
        );
        if let Some(hull) = hull.filter(|_| joins) {
            let (passage, extent) = passages.last_mut().expect("a passage to join");
            passage.rows.push(shown.row.clone());
            *extent = hull;
        } else if let Some(version) = sound.covering(shown.placed.0, shown.placed.1) {
            let passage = Passage {
                version,
                rows: vec![shown.row.clone()],
            };
            passages.push((passage, shown.placed));
        } else {
            last = None;
            continue;
        }
        last = Some(shown);
    }
    passages.sort_by(|a, b| a.1.0.total_cmp(&b.1.0));
    passages.into_iter().map(|(passage, _)| passage).collect()
}
