//! Reads what the candidate lacks off the representative's frames, once the candidate is placed.

use super::align::{Alignment, Status};
use super::audio::Track;
use super::reference::{AUDIBLE, Reference, SILENT, runs};
use super::{Defect, DefectKind, FPS, Range, SHORTER_TOLERANCE, time};
use crate::archive::Span;

/// The shortest defect inside the broadcast, in seconds.
pub(super) const MIN_DEFECT: f64 = 2.0;
/// A missing start or end must be longer than this, which the length rule allows.
const EDGE_TOLERANCE: f64 = SHORTER_TOLERANCE;
/// When the candidate is too short, a missing range at least this long explains it.
const MIN_SHORTFALL: f64 = 1.0;
/// A candidate frame this many dB quieter than the representative's, after their usual
/// difference, lacks its sound.
const QUIETER: f32 = 20.0;
/// A silence or mismatch continues past less than this many seconds of held audible sound, as
/// a short false match inside replaced sound can be.
const HELD_BREAK: f64 = 1.0;
/// Seconds added on each side of a defect, beyond what the frames show.
const MARGIN: f64 = 1.0;
/// Segments in broadcast order may overlap by this many seconds, as boundaries are inexact.
const ORDER_OVERLAP: f64 = 2.0;

pub(super) struct Found {
    pub(super) defects: Vec<Defect>,
    /// Broadcast ranges the candidate holds.
    pub(super) candidate: Vec<Range>,
    /// Broadcast ranges where the representative is inaudible and the candidate sounds, as over a
    /// dropout in a recording. Only the candidate holds them.
    pub(super) louder: Vec<Range>,
}

/// What each representative frame shows of the candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    /// No part holds it.
    Absent,
    /// The candidate holds it, or it is inaudible.
    Held,
    /// It is inaudible, and the candidate sounds.
    Louder,
    /// The candidate sounds here, but too sparsely to judge.
    Unclear,
    Missing,
    Silenced,
    Mismatched,
}

/// `short` reports missing ranges whether audible or not, since the candidate is too short.
pub(super) fn find(
    reference: &Reference,
    candidate: &Track,
    alignment: &Alignment,
    map: &[Span],
    short: bool,
) -> Found {
    let frames = classify(reference, candidate, alignment);
    let mut defects = missing(reference, &frames, short);
    let stretches = unheard(reference, &frames);
    defects.extend(stretches.iter().map(|&(first, end)| {
        let count = |kind| {
            frames[first..end]
                .iter()
                .filter(|&&frame| frame == kind)
                .count()
        };
        // Pauses in sound that replaced the representative's read as silence.
        let kind = if count(Frame::Silenced) >= count(Frame::Mismatched) {
            DefectKind::Silence
        } else {
            DefectKind::Mismatch
        };
        Defect {
            kind,
            start: time(first),
            end: time(end),
        }
    }));
    defects.extend(reorders(alignment));
    let limit = time(reference.len());
    for defect in &mut defects {
        defect.start = (defect.start - MARGIN).max(0.0);
        defect.end = (defect.end + MARGIN).min(limit);
    }
    let defects = merge(defects);
    // The candidate holds other sound where it mismatches, and lacks only its silenced frames.
    let silent: Vec<Range> = stretches
        .iter()
        .flat_map(|&(first, end)| {
            let flags: Vec<bool> = frames[first..end]
                .iter()
                .map(|&frame| frame == Frame::Silenced)
                .collect();
            runs(&flags)
                .map(|(start, stop)| Range {
                    start: time(first + start),
                    end: time(first + stop),
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let candidate = subtract(
        &union(map.iter().map(|span| Range {
            start: span.broadcast,
            end: span.broadcast + span.length,
        })),
        &silent,
    );
    let louder = louder(reference, &frames);
    Found {
        defects,
        candidate,
        louder,
    }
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
            let Some(frame) = placed[at] else {
                return Frame::Missing;
            };
            // The loudest of the frame and its neighbors, as offsets drift by a frame between
            // their steps.
            let ours = candidate.level[frame.saturating_sub(1)..(frame + 2).min(candidate.len())]
                .iter()
                .copied()
                .fold(f32::MIN, f32::max);
            let theirs = reference.track.level[at];
            if !reference.audible(at) {
                if ours - gain >= AUDIBLE.max(theirs + QUIETER) {
                    Frame::Louder
                } else {
                    Frame::Held
                }
            } else if ours < SILENT || ours - gain < theirs - QUIETER {
                Frame::Silenced
            } else {
                match alignment.status[frame] {
                    Status::Matched => Frame::Held,
                    Status::Mismatched => Frame::Mismatched,
                    Status::Unknown => Frame::Unclear,
                }
            }
        })
        .collect()
}

/// In each stretch where the representative is inaudible, from the first frame where the
/// candidate sounds to the last, when it sounds for at least [`MIN_DEFECT`]. Pauses in the
/// candidate's sound do not split it.
fn louder(reference: &Reference, frames: &[Frame]) -> Vec<Range> {
    let least = (MIN_DEFECT * FPS as f64).round() as usize;
    let quiet: Vec<bool> = (0..frames.len())
        .map(|at| reference.present[at] && !reference.audible(at))
        .collect();
    runs(&quiet)
        .filter_map(|(first, end)| {
            let sounds = |at: &usize| frames[*at] == Frame::Louder;
            if (first..end).filter(sounds).count() < least {
                return None;
            }
            let start = (first..end).find(sounds)?;
            let last = (first..end).rfind(sounds)?;
            Some(Range {
                start: time(start),
                end: time(last + 1),
            })
        })
        .collect()
}

/// Ranges the candidate does not reach, trimmed to audible frames unless `short` asks for every
/// missing frame, and named by where they fall.
fn missing(reference: &Reference, frames: &[Frame], short: bool) -> Vec<Defect> {
    let held: Vec<bool> = frames
        .iter()
        .map(|&frame| !matches!(frame, Frame::Absent | Frame::Missing))
        .collect();
    let first_held = held.iter().position(|&held| held);
    let last_held = held.iter().rposition(|&held| held);
    let flags: Vec<bool> = frames
        .iter()
        .map(|&frame| frame == Frame::Missing)
        .collect();
    runs(&flags)
        .filter_map(|(first, end)| {
            if short {
                return Some((first, end));
            }
            let first = (first..end).find(|&at| reference.audible(at))?;
            let last = (first..end).rfind(|&at| reference.audible(at))?;
            Some((first, last + 1))
        })
        .filter_map(|(first, end)| {
            let kind = if first_held.is_none_or(|held| end <= held) {
                DefectKind::MissingStart
            } else if last_held.is_none_or(|held| first > held) {
                DefectKind::MissingEnd
            } else {
                DefectKind::Cut
            };
            let length = time(end - first);
            let enough = if short {
                length >= MIN_SHORTFALL
            } else if kind == DefectKind::Cut {
                length >= MIN_DEFECT
            } else {
                length > EDGE_TOLERANCE
            };
            enough.then(|| Defect {
                kind,
                start: time(first),
                end: time(end),
            })
        })
        .collect()
}

/// Stretches from a silenced or mismatched frame to another, with at least [`MIN_DEFECT`] of
/// them. A stretch ends at a frame no part holds, a frame the candidate does not reach, or
/// [`HELD_BREAK`] of held audible frames. Inaudible and unclear frames do not end it.
fn unheard(reference: &Reference, frames: &[Frame]) -> Vec<(usize, usize)> {
    let held_break = (HELD_BREAK * FPS as f64) as usize;
    let least = (MIN_DEFECT * FPS as f64).round() as usize;
    let mut stretches = Vec::new();
    // The stretch so far: its first frame, the end of its last unheard frame, how many unheard
    // frames it has, and held audible frames since the last.
    let mut current: Option<(usize, usize, usize, usize)> = None;
    let mut close = |current: &mut Option<(usize, usize, usize, usize)>| {
        if let Some((first, end, count, _)) = current.take()
            && count >= least
        {
            stretches.push((first, end));
        }
    };
    for (at, &frame) in frames.iter().enumerate() {
        match frame {
            Frame::Silenced | Frame::Mismatched => {
                let (first, end, count, held) = current.get_or_insert((at, at, 0, 0));
                (*first, *end, *count, *held) = (*first, at + 1, *count + 1, 0);
            }
            Frame::Absent | Frame::Missing => close(&mut current),
            Frame::Held if reference.audible(at) => {
                if let Some((.., held)) = &mut current {
                    *held += 1;
                    if *held >= held_break {
                        close(&mut current);
                    }
                }
            }
            Frame::Held | Frame::Louder | Frame::Unclear => {}
        }
    }
    close(&mut current);
    stretches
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
            .filter(|&other| ranges[other].1 <= start + ORDER_OVERLAP)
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

/// Seconds of audible sound in the longest stretch of the candidate's own time that the alignment
/// only carried an offset across, counting the frames it lands among the representative's parts.
/// That sound may be the representative's, held where the map cannot say, so defects near it
/// prove nothing.
pub(super) fn unplaced(reference: &Reference, candidate: &Track, alignment: &Alignment) -> f64 {
    let confident = alignment.confident();
    let (mut longest, mut current) = (0, 0);
    for frame in 0..candidate.len() {
        if confident[frame] {
            current = 0;
            continue;
        }
        let lands = reference.at(frame, alignment.shift(frame)).is_some();
        if lands && candidate.level[frame] >= AUDIBLE {
            current += 1;
            longest = longest.max(current);
        }
    }
    time(longest)
}

/// Seconds of the candidate's audible sound that the comparison neither matched nor names, so
/// only the candidate may hold it: sound before the broadcast clock, and different sound over the
/// representative's audible frames outside a mismatch defect. Sound where the representative has
/// no part or is inaudible is not counted, since excerpts of the candidate keep it.
pub(super) fn unmatched(
    reference: &Reference,
    candidate: &Track,
    alignment: &Alignment,
    defects: &[Defect],
) -> f64 {
    let named = |at: usize| {
        let at = time(at);
        (defects.iter()).any(|defect| {
            defect.kind == DefectKind::Mismatch && defect.start <= at && at < defect.end
        })
    };
    let count = (0..candidate.len())
        .filter(|&frame| {
            if candidate.level[frame] < AUDIBLE || alignment.status[frame] == Status::Matched {
                return false;
            }
            let Ok(at) = usize::try_from(frame as i64 + alignment.shift(frame)) else {
                return true;
            };
            at < reference.len()
                && reference.audible(at)
                && alignment.status[frame] == Status::Mismatched
                && !named(at)
        })
        .count();
    time(count)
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
pub(super) fn union(ranges: impl Iterator<Item = Range>) -> Vec<Range> {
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
pub(super) fn subtract(ranges: &[Range], holes: &[Range]) -> Vec<Range> {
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
