//! What a transcript shows, read without the model: Fermata's segments with the person's edits
//! applied, and caption rows. Times place as setlist rows do.

#[cfg(test)]
mod tests;

use std::cmp::Ordering;

use crate::archive::music::{SetlistTime, Timebase};
use crate::archive::{EditSegment, Item, Segment, TranscriptSegmentId, TranscriptSpan};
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
    let visible = (generated.iter())
        .filter(|segment| {
            !edits
                .iter()
                .any(|edit| covers(item, edit.span(), segment.span()))
        })
        .map(|segment| Line::new(LineKind::Generated, segment.span(), &segment.text));
    let added = (edits.iter())
        .filter(|edit| !edit.text.trim().is_empty())
        .map(|edit| Line::new(LineKind::Edited(edit.id()), edit.span(), &edit.text));
    sorted(item, visible.chain(added).collect())
}

/// Caption rows from cues `(start, end, text)` in their file's seconds. Those count the online
/// video's own seconds and place through R6's remote VOD rule, except on an item Fermata never
/// downloaded, where they count the item's clock.
pub fn captions(item: &Item, cues: impl IntoIterator<Item = (f64, f64, String)>) -> Vec<Line> {
    let clock = caption_clock(item);
    let lines = cues.into_iter().map(|(start, end, text)| Line {
        kind: LineKind::Caption,
        start: SetlistTime {
            clock,
            seconds: start,
        },
        end: SetlistTime {
            clock,
            seconds: end,
        },
        text,
    });
    sorted(item, lines.collect())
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
    let mut keyed: Vec<_> = (lines.into_iter())
        .map(|line| (place(item, line.start, On::Item, false), line))
        .collect();
    keyed.sort_by(|(a, x), (b, y)| match (a, b) {
        (Some(a), Some(b)) => a.total_cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => (clock_key(x.start.clock).cmp(&clock_key(y.start.clock)))
            .then(x.start.seconds.total_cmp(&y.start.seconds)),
    });
    keyed.into_iter().map(|(_, line)| line).collect()
}

fn clock_key(clock: Timebase) -> String {
    match clock {
        Timebase::Item => String::new(),
        Timebase::RemoteVod => "remote".to_owned(),
        Timebase::Version(id) => id.to_string(),
    }
}
