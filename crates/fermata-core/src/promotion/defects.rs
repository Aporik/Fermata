//! Reads what the candidate lacks off the representative's frames, once the candidate is placed.

use super::align::{AUDIBLE, Alignment, Reference, SILENT, Status, runs};
use super::audio::{FPS, Track};
use super::{Defect, DefectKind, Range, SHORTER_TOLERANCE, time};

/// The shortest defect inside the broadcast, in seconds.
pub(super) const MIN_DEFECT: f64 = 2.0;
/// A missing start or end must be longer than this, which the length rule allows.
const EDGE_TOLERANCE: f64 = SHORTER_TOLERANCE;
/// When the candidate is too short, a missing range at least this long explains it.
const MIN_SHORTFALL: f64 = 1.0;
/// A candidate frame this many dB quieter than the representative's, after their usual
/// difference, lacks its sound.
const QUIETER: f32 = 20.0;
/// Inaudible frames may join two parts of one defect across at most this many seconds.
const BRIDGE: f64 = 2.0;
/// Seconds added on each side of a defect, beyond what the frames show.
const MARGIN: f64 = 1.0;

pub(super) struct Found {
    pub(super) defects: Vec<Defect>,
    /// Broadcast ranges the candidate holds.
    pub(super) candidate: Vec<Range>,
}

/// What each representative frame shows of the candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    /// No part holds it.
    Absent,
    /// The candidate holds it, or it is inaudible.
    Held,
    Missing,
    Silenced,
    Mismatched,
}

/// `short` reports missing ranges whether audible or not, since the candidate is too short.
pub(super) fn find(
    reference: &Reference,
    candidate: &Track,
    alignment: &Alignment,
    short: bool,
) -> Found {
    let frames = classify(reference, candidate, alignment);
    let held: Vec<bool> = frames
        .iter()
        .map(|&frame| !matches!(frame, Frame::Absent | Frame::Missing))
        .collect();
    let first_held = held.iter().position(|&held| held);
    let last_held = held.iter().rposition(|&held| held);
    let mut defects = Vec::new();
    for frame in [Frame::Missing, Frame::Silenced, Frame::Mismatched] {
        for (first, end) in spans(reference, &frames, frame, short) {
            let kind = match frame {
                Frame::Silenced => DefectKind::Silence,
                Frame::Mismatched => DefectKind::Mismatch,
                _ if first_held.is_none_or(|held| end <= held) => DefectKind::MissingStart,
                _ if last_held.is_none_or(|held| first > held) => DefectKind::MissingEnd,
                _ => DefectKind::Cut,
            };
            let length = time(end - first);
            let enough = if short && frame == Frame::Missing {
                length >= MIN_SHORTFALL
            } else if matches!(kind, DefectKind::MissingStart | DefectKind::MissingEnd) {
                length > EDGE_TOLERANCE
            } else {
                length >= MIN_DEFECT
            };
            if enough {
                defects.push(Defect {
                    kind,
                    start: time(first),
                    end: time(end),
                });
            }
        }
    }
    defects.extend(reorders(alignment));
    let limit = time(reference.len());
    for defect in &mut defects {
        defect.start = (defect.start - MARGIN).max(0.0);
        defect.end = (defect.end + MARGIN).min(limit);
    }
    let defects = merge(defects);
    let candidate = subtract(
        &union(alignment.map().iter().map(|span| Range {
            start: span.broadcast,
            end: span.broadcast + span.length,
        })),
        &union(
            defects
                .iter()
                .filter(|defect| matches!(defect.kind, DefectKind::Silence | DefectKind::Mismatch))
                .map(|defect| Range {
                    start: defect.start,
                    end: defect.end,
                }),
        ),
    );
    Found { defects, candidate }
}

fn classify(reference: &Reference, candidate: &Track, alignment: &Alignment) -> Vec<Frame> {
    // The candidate frame placed on each representative frame, preferring a matched one.
    let mut placed: Vec<Option<usize>> = vec![None; reference.len()];
    for frame in 0..candidate.len() {
        let Some(at) = reference.at(frame, alignment.shift(frame)) else {
            continue;
        };
        if placed[at].is_none_or(|other| alignment.status[other] != Status::Matched) {
            placed[at] = Some(frame);
        }
    }
    let mut differences: Vec<f32> = placed
        .iter()
        .enumerate()
        .filter_map(|(at, frame)| {
            let frame = (*frame)?;
            let (ours, theirs) = (candidate.level[frame], reference.track.level[at]);
            (alignment.status[frame] == Status::Matched && ours >= AUDIBLE && theirs >= AUDIBLE)
                .then_some(ours - theirs)
        })
        .collect();
    differences.sort_by(f32::total_cmp);
    let gain = differences
        .get(differences.len() / 2)
        .copied()
        .unwrap_or(0.0);
    (0..reference.len())
        .map(|at| {
            if !reference.present[at] {
                return Frame::Absent;
            }
            let theirs = reference.track.level[at];
            let Some(frame) = placed[at] else {
                return Frame::Missing;
            };
            let ours = candidate.level[frame];
            if theirs < AUDIBLE {
                Frame::Held
            } else if ours < SILENT || ours - gain < theirs - QUIETER {
                Frame::Silenced
            } else if alignment.status[frame] == Status::Mismatched {
                Frame::Mismatched
            } else {
                Frame::Held
            }
        })
        .collect()
}

/// Runs of `kind` as `(first, end)` frames. A missing run is trimmed to audible frames unless
/// `short` asks for every missing frame. Other runs hold audible frames only, and may cross at
/// most [`BRIDGE`] of inaudible frames.
fn spans(reference: &Reference, frames: &[Frame], kind: Frame, short: bool) -> Vec<(usize, usize)> {
    let audible = |at: usize| reference.track.level[at] >= AUDIBLE;
    let flags: Vec<bool> = frames.iter().map(|&frame| frame == kind).collect();
    if kind == Frame::Missing {
        return runs(&flags)
            .filter_map(|(first, end)| {
                if short {
                    return Some((first, end));
                }
                let first = (first..end).find(|&at| audible(at))?;
                let last = (first..end).rfind(|&at| audible(at))?;
                Some((first, last + 1))
            })
            .collect();
    }
    let bridge = (BRIDGE * FPS as f64) as usize;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (first, end) in runs(&flags) {
        match spans.last_mut() {
            Some(last)
                if first - last.1 <= bridge
                    && (last.1..first).all(|at| frames[at] != Frame::Absent && !audible(at)) =>
            {
                last.1 = end;
            }
            _ => spans.push((first, end)),
        }
    }
    spans
}

/// Segments outside the heaviest chain of segments in broadcast order hold their ranges out of
/// order.
fn reorders(alignment: &Alignment) -> Vec<Defect> {
    let ranges: Vec<(f64, f64, usize)> = alignment
        .segments
        .iter()
        .map(|segment| {
            let start = time(segment.first) + alignment.offset[segment.first];
            let end = time(segment.end) + alignment.offset[segment.end - 1];
            (start, end, segment.evidence)
        })
        .collect();
    // The heaviest chain ending at each segment, and the segment before it.
    let mut weight: Vec<usize> = Vec::with_capacity(ranges.len());
    let mut before: Vec<Option<usize>> = Vec::with_capacity(ranges.len());
    for (index, &(start, _, evidence)) in ranges.iter().enumerate() {
        let previous = (0..index)
            .filter(|&other| ranges[other].1 <= start + MIN_DEFECT)
            .max_by_key(|&other| weight[other]);
        weight.push(evidence + previous.map_or(0, |other| weight[other]));
        before.push(previous);
    }
    let mut chained = vec![false; ranges.len()];
    let mut next = (0..ranges.len()).max_by_key(|&index| weight[index]);
    while let Some(index) = next {
        chained[index] = true;
        next = before[index];
    }
    ranges
        .iter()
        .zip(chained)
        .filter(|&(&(start, end, _), chained)| !chained && end - start >= MIN_DEFECT)
        .map(|(&(start, end, _), _)| Defect {
            kind: DefectKind::Reorder,
            start: start.max(0.0),
            end,
        })
        .collect()
}

/// Joins overlapping defects of one kind.
fn merge(mut defects: Vec<Defect>) -> Vec<Defect> {
    defects.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<Defect> = Vec::with_capacity(defects.len());
    for defect in defects {
        match merged
            .iter_mut()
            .rev()
            .find(|other| other.kind == defect.kind && other.end >= defect.start)
        {
            Some(other) => other.end = other.end.max(defect.end),
            None => merged.push(defect),
        }
    }
    merged
}

/// Sorted, disjoint ranges that cover `ranges`.
fn union(ranges: impl Iterator<Item = Range>) -> Vec<Range> {
    let mut ranges: Vec<Range> = ranges.filter(|range| range.end > range.start).collect();
    ranges.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut joined: Vec<Range> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match joined.last_mut() {
            Some(last) if range.start <= last.end + 1e-6 => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

/// `ranges` without `holes`, both sorted and disjoint.
fn subtract(ranges: &[Range], holes: &[Range]) -> Vec<Range> {
    let mut left = Vec::new();
    for &range in ranges {
        let mut start = range.start;
        for hole in holes
            .iter()
            .filter(|hole| hole.end > range.start && hole.start < range.end)
        {
            if hole.start > start {
                left.push(Range {
                    start,
                    end: hole.start,
                });
            }
            start = start.max(hole.end);
        }
        if range.end > start {
            left.push(Range {
                start,
                end: range.end,
            });
        }
    }
    left
}
