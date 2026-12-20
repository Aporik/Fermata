//! Resolve whole ranges on measured clocks. Two placed endpoints alone can straddle a cut.

use std::path::Path;

use super::Evidence;
use crate::archive::{Clock, DefectKind, Item, Origin, ROUNDING, Span, VersionId};

/// A saved version with sound and its measured length in seconds, supplied by the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Audio {
    pub version: VersionId,
    pub length: f64,
}

/// Seconds into a particular saved file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seek {
    pub version: VersionId,
    pub start: f64,
    pub end: f64,
}

/// One stretch of a saved file that plays the item's clock without a break.
#[derive(Clone, Copy)]
struct Piece {
    version: VersionId,
    span: Span,
}

/// A cited time was rounded to whole milliseconds twice, on its own clock and then on the
/// item's, while maps keep unrounded seconds.
const SLACK: f64 = 2.0 * ROUNDING;

/// Piece edges count within [`SLACK`].
impl Piece {
    fn end(self) -> f64 {
        self.span.broadcast + self.span.length
    }

    fn holds(self, start: f64, end: f64) -> bool {
        self.span.broadcast - SLACK <= start && end <= self.end() + SLACK
    }

    fn overlaps(self, start: f64, end: f64) -> bool {
        self.span.broadcast + SLACK < end && start < self.end() - SLACK
    }

    /// The parts outside `holes`, in broadcast seconds.
    fn without(self, holes: &[(f64, f64)]) -> Vec<Self> {
        let mut parts = vec![self];
        for &(from, to) in holes {
            parts = (parts.into_iter())
                .flat_map(|part| {
                    let shift = |broadcast: f64, end: f64| Self {
                        span: Span {
                            at: part.span.at + (broadcast - part.span.broadcast),
                            broadcast,
                            length: end - broadcast,
                            ..part.span
                        },
                        ..part
                    };
                    let before = shift(part.span.broadcast, part.end().min(from));
                    let after = shift(part.span.broadcast.max(to), part.end());
                    [before, after]
                })
                .filter(|part| part.span.length > 0.0)
                .collect();
        }
        parts
    }

    /// Seconds into the file, kept within the piece, which rounding can pass by a millisecond. `None` when nothing is left to play.
    fn seek(self, start: f64, end: f64) -> Option<Seek> {
        let (first, last) = (self.span.at, self.span.at + self.span.length);
        let at = |time: f64| (self.span.at + (time - self.span.broadcast)).clamp(first, last);
        let (start, end) = (at(start), at(end));
        (start < end).then_some(Seek {
            version: self.version,
            start,
            end,
        })
    }
}

/// Broadcast ranges where an excerpt was kept because the representative is silent or holds
/// different sound there, though its map runs across. Read from every known excerpt's map, so a
/// missing, unreadable or discarded excerpt still keeps the representative out.
fn muted(item: &Item) -> Vec<(f64, f64)> {
    let trashed = item.trash().iter().map(|trashed| &trashed.version);
    (item.versions().iter().chain(trashed))
        .filter(|version| {
            version.origin == Origin::Excerpt
                && matches!(
                    version.defect,
                    Some(DefectKind::Silence | DefectKind::Mismatch)
                )
        })
        .flat_map(|version| match item.clock_map(version) {
            Clock::Mapped(map) => map.to_vec(),
            Clock::Own | Clock::Unplaced => Vec::new(),
        })
        .map(|span| (span.broadcast, span.broadcast + span.length))
        .collect()
}

/// The playable pieces in the order a citation tries them: kept excerpts, the representative,
/// then the other listed versions in item order.
pub(super) struct Sound(Vec<Piece>);

impl Sound {
    pub(super) fn new(dir: &Path, item: &Item, audio: &[Audio]) -> Self {
        let mut versions: Vec<_> = item.versions().iter().collect();
        // Excerpts supply sound missing from the representative, even under its picture.
        versions.sort_by_key(|v| {
            (
                v.origin != Origin::Excerpt,
                Some(v.id) != item.representative().map(|r| r.id),
            )
        });
        let muted = muted(item);
        let mut pieces = Vec::new();
        for version in versions {
            let Some(file) = audio.iter().find(|file| file.version == version.id) else {
                continue;
            };
            if !file.length.is_finite()
                || file.length <= 0.0
                || !dir.join(version.file_name()).is_file()
            {
                continue;
            }
            let clock = item.clock_map(version);
            let spans = if clock == Clock::Own {
                vec![Span::identity(file.length)]
            } else {
                clock.measured()
            };
            let representative = item.representative().is_some_and(|r| r.id == version.id);
            for mut span in spans {
                span.length = span.length.min(file.length - span.at);
                if span.length <= 0.0 {
                    continue;
                }
                let piece = Piece {
                    version: version.id,
                    span,
                };
                if representative {
                    pieces.extend(piece.without(&muted));
                } else {
                    pieces.push(piece);
                }
            }
        }
        Self(pieces)
    }

    /// The first piece that plays the whole range, so nothing between its ends is missing.
    pub(super) fn covering(&self, start: f64, end: f64) -> Option<VersionId> {
        (self.0.iter())
            .find(|piece| piece.holds(start, end))
            .map(|piece| piece.version)
    }

    /// The version of the first piece that plays any of the range, where it plays all of it. An
    /// excerpt that supplies sound inside the range never hides behind a version that also lists
    /// it.
    pub(super) fn sole(&self, start: f64, end: f64) -> Option<VersionId> {
        (self.0.iter())
            .find(|piece| piece.overlaps(start, end))
            .filter(|piece| piece.holds(start, end))
            .map(|piece| piece.version)
    }

    /// The cited version where it still holds the range, else the first piece that does.
    pub(super) fn resolve(&self, evidence: &Evidence) -> Option<Seek> {
        let (start, end) = (evidence.start, evidence.end);
        let mut holding: Vec<_> = (self.0.iter())
            .filter(|piece| piece.holds(start, end))
            .collect();
        holding.sort_by_key(|piece| piece.version != evidence.version);
        holding.into_iter().find_map(|piece| piece.seek(start, end))
    }
}
