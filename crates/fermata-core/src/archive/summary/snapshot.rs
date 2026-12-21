use std::fs;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::Path;

use super::record::{bounds, within_minute};
use super::sound::Sound;
use super::{Audio, Evidence, Row, RowId, Source, Summary, digest};
use crate::archive::music::Timebase;
use crate::archive::{
    Clock, GeneratedTranscript, Item, ItemId, ROUNDING, Result, TranscriptEdits, TranscriptSource,
    TranscriptSpan, VersionId, read_record, round_millis,
};
use crate::music::remote_version;
use crate::music::tracks::Track;
use crate::transcripts::{self, Pick, captions};

/// Placed original rows, including whole quotes that cannot enter generation.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub snapshot: Snapshot,
    pub outside: Vec<Row>,
}

/// Frozen generation input. Each passage is one talk segment before prompt budgeting.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub item: ItemId,
    pub input: VersionId,
    pub source: Source,
    pub passages: Vec<Passage>,
    /// Passages the model could not summarize, by time. Their rows stay original text.
    pub omitted: Vec<Passage>,
    pub songs: Vec<Range<f64>>,
    pub skipped: Vec<TranscriptSpan>,
}

/// Consecutive rows that one saved version plays without a break.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub version: VersionId,
    pub rows: Vec<Row>,
}

/// A segment with fewer letters and digits is thin. A model invents what it means.
const MIN_LETTERS: usize = 40;

impl Passage {
    fn thin(&self) -> bool {
        let letters = |row: &Row| row.text.chars().filter(|c| c.is_alphanumeric()).count();
        self.rows.iter().map(letters).sum::<usize>() < MIN_LETTERS
    }

    pub fn bounds(&self) -> Option<(f64, f64)> {
        bounds(&self.rows)
    }

    /// Copy a consecutive range, including pauses, from the snapshot alone.
    pub fn evidence(&self, range: Range<usize>) -> Option<Evidence> {
        Evidence::new(self.version, self.rows.get(range)?.to_vec())
    }

    /// Whether [`Self::evidence`] accepts `range`, without copying rows.
    pub fn cites(&self, range: Range<usize>) -> bool {
        (self.rows.get(range).and_then(bounds))
            .is_some_and(|(start, end)| within_minute(start, end))
    }
}

/// Whether `parts` split each of `whole` between rows, in order, and nothing else.
fn refines<'a>(parts: impl IntoIterator<Item = &'a Passage>, whole: &[Passage]) -> bool {
    let mut parts = parts.into_iter();
    whole.iter().all(|passage| {
        let mut rows = passage.rows.as_slice();
        while !rows.is_empty() {
            let rest = parts
                .next()
                .filter(|part| !part.rows.is_empty() && part.version == passage.version)
                .and_then(|part| rows.strip_prefix(part.rows.as_slice()));
            let Some(rest) = rest else {
                return false;
            };
            rows = rest;
        }
        true
    }) && parts.next().is_none()
}

impl Snapshot {
    /// `frozen` may split a passage between rows when one prompt cannot hold it. Each of its
    /// passages is one segment of the record, and it accounts for the omitted ones.
    pub(super) fn matches(&self, record: &Summary, frozen: &Self) -> bool {
        let mut read: Vec<_> = frozen.passages.iter().chain(&frozen.omitted).collect();
        let start = |passage: &Passage| passage.bounds().map_or(0.0, |(start, _)| start);
        read.sort_by(|a, b| start(a).total_cmp(&start(b)));
        self.item == frozen.item
            && self.input == frozen.input
            && self.input == record.input
            && frozen.source == record.source
            && self.source.same_content(&record.source)
            && self.songs == frozen.songs
            && self.skipped == frozen.skipped
            && refines(read, &self.passages)
            && frozen.passages.len() == record.segments.len()
            && frozen.passages.iter().zip(&record.segments).all(|(p, s)| {
                p.bounds() == Some((s.start, s.end))
                    && s.sentences.iter().all(|sentence| {
                        let e = &sentence.evidence;
                        e.version == p.version
                            && !e.rows.is_empty()
                            && p.rows.windows(e.rows.len()).any(|rows| rows == e.rows)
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

pub(super) fn original(
    dir: &Path,
    item: &Item,
    audio: &[Audio],
    tracks: &[Track],
) -> Result<Option<Timeline>> {
    let visible = |r: &Read| r.rows.iter().any(Option::is_some);
    let selected = transcripts::original::select(
        item,
        &|a| fs::read(dir.join(&a.file)).ok(),
        |a| caption(dir, item, &a.file).filter(visible),
        || -> Result<_> {
            let r = generated(dir, item)?;
            Ok((r.input.is_some() || visible(&r)).then_some(r))
        },
    )?;
    Ok(selected.and_then(|read| timeline(dir, item, audio, tracks, read)))
}

/// Recheck the named source even when the reader changed its choice.
pub(super) fn of(
    dir: &Path,
    item: &Item,
    name: &TranscriptSource,
    audio: &[Audio],
    tracks: &[Track],
) -> Result<Option<Snapshot>> {
    Ok(read(dir, item, name)?
        .and_then(|read| timeline(dir, item, audio, tracks, read))
        .map(|t| t.snapshot))
}

fn timeline(
    dir: &Path,
    item: &Item,
    audio: &[Audio],
    tracks: &[Track],
    mut read: Read,
) -> Option<Timeline> {
    let input = item.representative()?.id;
    let source = read.source.clone();
    let songs = crate::music::tracks::barriers(tracks);
    // A publisher track may include singing the transcription skipped. Keep these
    // barriers even after the disposable audio analysis is gone.
    if matches!(source, Source::Caption { .. })
        && let Ok(Some((_, run))) = read_record::<GeneratedTranscript>(dir, item.id())
    {
        read.skipped = run.skipped;
    }
    let skipped = read.skipped.clone();
    let (passages, outside) = split(item, &Sound::new(dir, item, audio), read, &songs);
    Some(Timeline {
        snapshot: Snapshot {
            item: item.id(),
            input,
            source,
            passages,
            omitted: Vec::new(),
            songs,
            skipped,
        },
        outside,
    })
}

fn read(dir: &Path, item: &Item, name: &TranscriptSource) -> Result<Option<Read>> {
    match name {
        TranscriptSource::Generated => Ok(Some(generated(dir, item)?)),
        TranscriptSource::Caption(file) => Ok(caption(dir, item, file)),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "transcript times are whole milliseconds far below i64's range"
)]
pub(super) fn whole_millis(seconds: f64) -> i64 {
    (seconds * 1000.0).round() as i64
}

fn position(index: usize) -> NonZeroUsize {
    NonZeroUsize::MIN.saturating_add(index)
}

/// Fermata's transcript with the person's edits.
fn generated(dir: &Path, item: &Item) -> Result<Read> {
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
    Ok(Read {
        source,
        rows,
        skipped,
        unplaced,
        input,
    })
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
/// version starts a passage, and a row in skipped singing is left out. So is a thin segment
/// where another says enough, so an item that says little can still have a summary.
fn split(item: &Item, sound: &Sound, read: Read, songs: &[Range<f64>]) -> (Vec<Passage>, Vec<Row>) {
    let mut outside = Vec::new();
    let singing = |start: f64, end: f64| songs.iter().any(|r| r.start < end && start < r.end);
    let skipped = barriers(item, &read.skipped);
    let all: Vec<Barrier> = (skipped.iter().copied())
        .chain(barriers(item, &read.unplaced))
        .collect();
    // Each passage with its unrounded seconds on the item's clock.
    let mut passages: Vec<(Passage, (f64, f64))> = Vec::new();
    // The last passage's last row, while the next row may join it.
    let mut last: Option<Shown> = None;
    for shown in read.rows {
        let Some(shown) = shown else {
            last = None;
            continue;
        };
        let own = (shown.own.start(), shown.own.end());
        if !within_minute(shown.row.start, shown.row.end)
            || singing(shown.placed.0, shown.placed.1)
            || crosses(item, &skipped, shown.own.version(), own, shown.placed) == Some(true)
        {
            outside.push(shown.row);
            last = None;
            continue;
        }
        let hull = (passages.last()).map(|(_, hull)| (hull.0, hull.1.max(shown.placed.1)));
        let joins = (last.as_ref().zip(passages.last()).zip(hull)).is_some_and(
            |((previous, (passage, _)), hull)| {
                follows(item, read.input, &all, previous, &shown)
                    && !singing(hull.0, hull.1)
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
            outside.push(shown.row);
            last = None;
            continue;
        }
        last = Some(shown);
    }
    passages.sort_by(|a, b| a.1.0.total_cmp(&b.1.0));
    let mut windows: Vec<_> = passages
        .into_iter()
        .flat_map(|(p, _)| super::segment::windows(p))
        .collect();
    if windows.iter().any(|window| !window.thin()) {
        let thin = windows.extract_if(.., |window| window.thin());
        outside.extend(thin.flat_map(|window| window.rows));
    }
    (windows, outside)
}
