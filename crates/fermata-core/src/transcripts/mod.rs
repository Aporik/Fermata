//! What a transcript shows, read without the model: Fermata's segments with the person's edits
//! applied, and caption rows. Times place as setlist rows do.

pub mod captions;
pub mod original;
#[cfg(test)]
pub(crate) mod tests;
pub mod view;
#[cfg(test)]
mod view_tests;

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::archive::music::{SetlistTime, Timebase};
use crate::archive::{
    Attachment, AttachmentKind, EditSegment, Item, Segment, TranscriptSegmentId, TranscriptSource,
    TranscriptSpan,
};
use crate::music::{On, place, remote_version};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Generated,
    /// The person's segment.
    Edited(TranscriptSegmentId),
    Caption,
}

/// One shown row.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub kind: LineKind,
    pub start: SetlistTime,
    pub end: SetlistTime,
    pub text: String,
}

impl Line {
    fn new(kind: LineKind, span: TranscriptSpan, text: &str) -> Self {
        let clock = span.version().map_or(Timebase::Item, Timebase::Version);
        Self {
            kind,
            start: SetlistTime {
                clock,
                seconds: span.start(),
            },
            end: SetlistTime {
                clock,
                seconds: span.end(),
            },
            text: text.to_owned(),
        }
    }

    /// Seconds on `on` where the line starts and ends, where measured maps place both.
    pub fn placed(&self, item: &Item, on: On) -> Option<(f64, f64)> {
        Some((
            place(item, self.start, on, false)?,
            place(item, self.end, on, true)?,
        ))
    }
}

/// Fermata's transcript as shown: the generated segments that none of the person's segments
/// hides, and the person's segments that have text. A segment of the person's hides every
/// generated segment whose middle it covers, compared on the clock both share, else on the
/// item's clock where maps place both. Lines come in order of their start on the item's clock,
/// then unplaced ones by version and their own seconds.
pub fn shown(item: &Item, generated: &[Segment], edits: &[EditSegment]) -> Vec<Line> {
    (shown_order(item, generated, edits).into_iter())
        .map(|pick| match pick {
            Pick::Generated(at) => {
                let segment = &generated[at];
                Line::new(LineKind::Generated, segment.span(), &segment.text)
            }
            Pick::Edited(at) => {
                let edit = &edits[at];
                Line::new(LineKind::Edited(edit.id()), edit.span(), &edit.text)
            }
        })
        .collect()
}

/// A segment that [`shown`] shows, by its index among the generated or the person's segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pick {
    Generated(usize),
    Edited(usize),
}

/// What [`shown`] shows, in its order.
pub(crate) fn shown_order(item: &Item, generated: &[Segment], edits: &[EditSegment]) -> Vec<Pick> {
    let visible = (generated.iter().enumerate())
        .filter(|(_, segment)| {
            !edits
                .iter()
                .any(|edit| covers(item, edit.span(), segment.span()))
        })
        .map(|(at, segment)| (Pick::Generated(at), segment.span()));
    let added = (edits.iter().enumerate())
        .filter(|(_, edit)| !edit.text.trim().is_empty())
        .map(|(at, edit)| (Pick::Edited(at), edit.span()));
    let picks = sort_by_start(item, visible.chain(added).collect(), |(_, span)| {
        start_of(*span)
    });
    picks.into_iter().map(|(pick, _)| pick).collect()
}

/// What [`shown`] shows, in its order, each with the segment that follows it in its source: the
/// next shown one on its clock by their own seconds, whatever the maps place.
pub(crate) fn shown_sequence(
    item: &Item,
    generated: &[Segment],
    edits: &[EditSegment],
) -> Vec<(Pick, Option<Pick>)> {
    let picks = shown_order(item, generated, edits);
    let span = |pick: Pick| match pick {
        Pick::Generated(at) => generated[at].span(),
        Pick::Edited(at) => edits[at].span(),
    };
    let mut along = picks.clone();
    // Stable, so segments that start together keep their shown order.
    along.sort_by(|&a, &b| {
        let (a, b) = (span(a), span(b));
        (a.version().cmp(&b.version())).then(a.start().total_cmp(&b.start()))
    });
    let next: HashMap<Pick, Pick> = (along.windows(2))
        .filter(|pair| span(pair[0]).version() == span(pair[1]).version())
        .map(|pair| (pair[0], pair[1]))
        .collect();
    (picks.into_iter())
        .map(|pick| (pick, next.get(&pick).copied()))
        .collect()
}

/// Whether some segment of the person's and some generated segment count different clocks, so
/// which segments [`shown`] shows depends on the maps.
pub(crate) fn hides_across_clocks(generated: &[Segment], edits: &[EditSegment]) -> bool {
    let clocks: HashSet<_> = generated
        .iter()
        .map(|segment| segment.span().version())
        .collect();
    (edits.iter()).any(|edit| clocks.iter().any(|&clock| clock != edit.span().version()))
}

/// Where a span starts, on its own clock.
pub(crate) fn start_of(span: TranscriptSpan) -> SetlistTime {
    SetlistTime {
        clock: span.version().map_or(Timebase::Item, Timebase::Version),
        seconds: span.start(),
    }
}

/// Which source an item's `스크립트` tab shows: the person's choice while it has rows, else
/// Fermata's transcript, else the first publisher captions in the item's list, else the first
/// automatic captions. `fermata` says whether Fermata's transcript shows a segment with text
/// after the person's edits, and
/// `has_rows` whether a caption file holds rows. `None` when no source has rows.
pub fn shown_source(
    item: &Item,
    choice: Option<&TranscriptSource>,
    fermata: bool,
    has_rows: impl Fn(&str) -> bool,
) -> Option<TranscriptSource> {
    let available = |source: &TranscriptSource| match source {
        TranscriptSource::Generated => fermata,
        TranscriptSource::Caption(file) => {
            caption_files(item).any(|a| a.file == *file) && has_rows(file)
        }
    };
    if let Some(choice) = choice.filter(|choice| available(choice)) {
        return Some(choice.clone());
    }
    if fermata {
        return Some(TranscriptSource::Generated);
    }
    let first = |automatic: bool| {
        caption_files(item)
            .filter(|a| matches!(a.kind, AttachmentKind::AutomaticCaptions(_)) == automatic)
            .find(|a| has_rows(&a.file))
    };
    (first(false).or_else(|| first(true))).map(|a| TranscriptSource::Caption(a.file.clone()))
}

/// The item's caption attachments in a format Fermata reads, in the item's order.
pub fn caption_files(item: &Item) -> impl Iterator<Item = &Attachment> {
    (item.attachments().iter()).filter(|attachment| {
        matches!(
            attachment.kind,
            AttachmentKind::Subtitles(_) | AttachmentKind::AutomaticCaptions(_)
        ) && captions::Format::of(&attachment.file).is_some()
    })
}

/// The clock caption times count on. An item without saved media has no clock but the online
/// video's own seconds.
pub fn caption_clock(item: &Item) -> Timebase {
    let saved = !item.versions().is_empty() || !item.trash().is_empty();
    if saved && item.downloads().is_empty() && remote_version(item).is_none() {
        Timebase::Item
    } else {
        Timebase::RemoteVod
    }
}

/// Compares in half milliseconds, which hold every middle of millisecond times exactly.
fn covers(item: &Item, edit: TranscriptSpan, segment: TranscriptSpan) -> bool {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "times are far below i64's range"
    )]
    let halves = |seconds: f64| (seconds * 2000.0).round() as i64;
    if edit.version() == segment.version() {
        let middle = halves(segment.start()) / 2 + halves(segment.end()) / 2;
        return halves(edit.start()) <= middle && middle < halves(edit.end());
    }
    let on_item = |seconds, version: Option<_>, end| {
        let clock = version.map_or(Timebase::Item, Timebase::Version);
        place(item, SetlistTime { clock, seconds }, On::Item, end).map(halves)
    };
    let middle = f64::midpoint(segment.start(), segment.end());
    let placed = (
        on_item(edit.start(), edit.version(), false),
        on_item(edit.end(), edit.version(), true),
        on_item(middle, segment.version(), false),
    );
    matches!(placed, (Some(start), Some(end), Some(middle)) if start <= middle && middle < end)
}

fn sorted(item: &Item, lines: Vec<Line>) -> Vec<Line> {
    sort_by_start(item, lines, |line| line.start)
}

/// Sorts by the start on the item's clock, then unplaced ones by version and their own seconds.
pub(crate) fn sort_by_start<T>(
    item: &Item,
    found: Vec<T>,
    start: impl Fn(&T) -> SetlistTime,
) -> Vec<T> {
    let mut keyed: Vec<_> = (found.into_iter())
        .map(|found| {
            let at = start(&found);
            (place(item, at, On::Item, false), at, found)
        })
        .collect();
    keyed.sort_by(|(a, x, _), (b, y, _)| match (a, b) {
        (Some(a), Some(b)) => a.total_cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => {
            (clock_key(x.clock).cmp(&clock_key(y.clock))).then(x.seconds.total_cmp(&y.seconds))
        }
    });
    keyed.into_iter().map(|(_, _, found)| found).collect()
}

fn clock_key(clock: Timebase) -> String {
    match clock {
        Timebase::Item => String::new(),
        Timebase::RemoteVod => "remote".to_owned(),
        Timebase::Version(id) => id.to_string(),
    }
}
