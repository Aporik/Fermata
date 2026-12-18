//! Clips follow their item across media changes, and export to files outside the Archive.
//!
//! A clip keeps seconds on its item's clock: broadcast time on a live item, otherwise the first
//! representative's own time, as [`Item::clock_map`] places each version. Where the
//! representative has a map, the player's bar already plays each second of that clock from the
//! version that holds it, so [`on_bar`] only reads the clip's range off the bar. Elsewhere
//! [`place`] carries the range from the version the clip was made on through the versions' maps
//! to the representative. Where the representative lacks it, the clip plays the version that
//! holds it.

mod export;
#[cfg(test)]
mod tests;

pub use export::{Export, ExportError, Mode, Source, Stretch, export};

use crate::archive::{Clip, Clock, Item, Span, Version, VersionId};

/// How far apart two seconds may be and still count as one, against rounding in stored maps.
const SLACK: f64 = 0.001;

/// Seconds into a version's file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    pub version: VersionId,
    pub at: f64,
}

/// A stretch of the player's bar and what plays it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Seconds on the bar.
    pub start: f64,
    pub end: f64,
    /// The version whose picture plays at `start`, and its sound too unless `sound` names another.
    pub picture: Cut,
    pub sound: Option<Cut>,
}

/// `length` seconds of a clip, played from one place in each file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub picture: Cut,
    /// Sound that plays over the picture in place of its own.
    pub sound: Option<Cut>,
    pub length: f64,
}

/// Where a clip plays on one version's file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub version: VersionId,
    pub start: f64,
    pub end: f64,
}

impl Placed {
    pub fn part(self) -> Part {
        Part {
            picture: Cut {
                version: self.version,
                at: self.start,
            },
            sound: None,
            length: self.end - self.start,
        }
    }
}

/// The parts of seconds `start` to `end` of a bar, in order. Gaps in the bar play nothing.
pub fn on_bar(pieces: &[Piece], start: f64, end: f64) -> Vec<Part> {
    (pieces.iter())
        .filter_map(|piece| {
            let from = start.max(piece.start);
            let to = end.min(piece.end);
            let shift = |cut: Cut| Cut {
                version: cut.version,
                at: cut.at + from - piece.start,
            };
            (to - from > SLACK).then(|| Part {
                picture: shift(piece.picture),
                sound: piece.sound.map(shift),
                length: to - from,
            })
        })
        .collect()
}

/// Where a clip of an item without a bar plays now. Its range moves to the representative
/// through the versions' maps. Where the representative lacks it, the clip plays on the version
/// it was made on, or on another version that holds it. Where none does, it plays on the
/// representative at its own seconds. `length` gives a version's seconds, when known. `None` for
/// an item without media.
pub fn place(item: &Item, clip: &Clip, length: impl Fn(&Version) -> Option<f64>) -> Option<Placed> {
    let representative = item.representative()?;
    let listed = item.versions();
    let made = (listed.iter())
        .chain(item.trash().iter().map(|trashed| &trashed.version))
        .find(|version| version.id == clip.version);
    let own = Placed {
        version: clip.version,
        start: clip.start,
        end: clip.end,
    };
    if clip.version == representative.id {
        return Some(own);
    }
    // A version that left the item, maps and all, keeps its seconds as the item's.
    let clock = match made {
        None => Some((clip.start, clip.end)),
        Some(version) if listed.iter().any(|listed| listed.id == version.id) => {
            spans(item, version).and_then(|map| to_clock(map, clip.start, clip.end))
        }
        Some(version) => to_clock(&version.map, clip.start, clip.end),
    };
    let fits = |version: &Version, (start, end): (f64, f64)| {
        start >= -SLACK && length(version).is_none_or(|length| end <= length + SLACK)
    };
    let on = |version: &Version| {
        let range = from_clock(spans(item, version)?, clock?)?;
        fits(version, range).then_some(Placed {
            version: version.id,
            start: range.0,
            end: range.1,
        })
    };
    let listed_made = listed.iter().find(|version| version.id == clip.version);
    on(representative)
        .or_else(|| listed_made.map(|_| own))
        .or_else(|| (listed.iter()).find_map(on))
        .or(Some(Placed {
            version: representative.id,
            ..own
        }))
}

/// The spans that place a listed version on the item's clock, empty where its own seconds are
/// the clock, and `None` where nothing places it.
fn spans<'a>(item: &Item, version: &'a Version) -> Option<&'a [Span]> {
    match item.clock_map(version) {
        Clock::Own => Some(&[]),
        Clock::Mapped(map) => Some(map),
        Clock::Unplaced => None,
    }
}

/// A version's seconds on the item's clock. A version without a map counts its own seconds.
fn to_clock(map: &[Span], start: f64, end: f64) -> Option<(f64, f64)> {
    if map.is_empty() {
        return Some((start, end));
    }
    let clock = |at: f64, closing: bool| {
        (map.iter())
            .find(|span| {
                let (first, last) = (span.at, span.at + span.length);
                if closing {
                    first + SLACK < at && at <= last + SLACK
                } else {
                    first - SLACK <= at && at < last - SLACK
                }
            })
            .map(|span| span.broadcast + at - span.at)
    };
    let range = (clock(start, false)?, clock(end, true)?);
    (range.0 < range.1).then_some(range)
}

/// The seconds of a version's file that hold a range of the item's clock without a break. A
/// version without a map counts its own seconds.
fn from_clock(map: &[Span], (start, end): (f64, f64)) -> Option<(f64, f64)> {
    if map.is_empty() {
        return Some((start, end));
    }
    (map.iter())
        .find(|span| span.broadcast - SLACK <= start && end <= span.broadcast + span.length + SLACK)
        .map(|span| {
            (
                span.at + start - span.broadcast,
                span.at + end - span.broadcast,
            )
        })
}
