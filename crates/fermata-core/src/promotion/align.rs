//! Places the candidate on the broadcast clock.
//!
//! The offsets that anchors agree on become the states of a path through the candidate's
//! five-second blocks, which pays for every change of offset, so it changes only where the sound
//! demands it. A repeated song matches at several offsets, and the path keeps the one it is on.
//! Once placed, every sounding frame is judged by the second of sound around it.

use super::anchors::{self, MIN_SUPPORT};
use super::audio::Track;
use super::reference::Reference;
use super::sound::{LOCAL, MATCH, best, informative, judge};
use super::{Budget, FPS, frames, time};
use crate::archive::Span;

/// Frames in a block, the unit of evidence for the path.
pub(super) const BLOCK: usize = 5 * FPS;
/// Fine frames searched on each side of an agreed offset.
const SEARCH: i64 = 6;
/// The path's cost of changing offset, of drifting to an offset at most `DRIFT_LIMIT` seconds
/// away, and of a block whose offset leads outside the representative. Sound cannot come more
/// than `EARLIEST` seconds before the broadcast starts. A change costs about one mismatched
/// block, so a piece of two or three blocks between edits is placed, and more than one absent
/// block, so a gap in the representative keeps the offset. The corpus passes from 0.6 to 1.1.
const JUMP: f32 = 0.8;
const DRIFT: f32 = 0.1;
const DRIFT_LIMIT: f64 = 1.0;
const ABSENT: f32 = 0.5;
const EARLIEST: f64 = -10.0;
/// Breaks ties, as when one song fills a broadcast, toward a candidate that starts with it.
const LIKELY_START: f64 = 5.0;
const UNLIKELY_START: f32 = 0.5;
/// A block's offset is the median of the measured offsets within this many blocks.
const SMOOTHING: usize = 3;
/// Offsets within one segment that differ by more than this many seconds start a new span.
const DRIFT_STEP: f64 = 0.15;

/// How a candidate frame's sound compares at its offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Matched,
    Mismatched,
    /// Silent, or too little of the representative is near to tell.
    Unknown,
}

/// Candidate frames that share one offset, give or take drift.
#[derive(Clone, Copy, Debug)]
pub(super) struct Segment {
    pub(super) first: usize,
    pub(super) end: usize,
    /// Matched frames.
    pub(super) evidence: usize,
}

#[derive(Default)]
pub(super) struct Alignment {
    /// Each candidate frame's broadcast time minus its own, in seconds.
    pub(super) offset: Vec<f64>,
    pub(super) status: Vec<Status>,
    /// In candidate order, none empty. Empty when nothing aligned.
    pub(super) segments: Vec<Segment>,
    /// Blocks whose sound was compared on the path, and those of them that matched.
    compared: usize,
    matched: usize,
}

impl Alignment {
    /// Frames from a candidate frame to its broadcast frame.
    pub(super) fn shift(&self, frame: usize) -> i64 {
        frames(self.offset[frame])
    }

    pub(super) fn match_rate(&self) -> Option<f64> {
        (self.compared > 0).then(|| self.matched as f64 / self.compared as f64)
    }

    /// Candidate frames whose place the sound measured: in each segment, from its first matched
    /// frame to its last. Elsewhere the path only carries an offset past the sound it matched,
    /// as before the first match, after the last, and where the offset changes.
    pub(super) fn confident(&self) -> Vec<bool> {
        let mut confident = vec![false; self.offset.len()];
        for segment in &self.segments {
            let matched = |frame: &usize| self.status[*frame] == Status::Matched;
            if let (Some(first), Some(last)) = (
                (segment.first..segment.end).find(matched),
                (segment.first..segment.end).rfind(matched),
            ) {
                confident[first..=last].fill(true);
            }
        }
        confident
    }

    /// Spans of frames that share an offset and whether the sound placed them, from broadcast
    /// time 0.
    pub(super) fn map(&self) -> Vec<Span> {
        let confident = self.confident();
        let mut map: Vec<Span> = Vec::new();
        let mut first = 0;
        while first < self.offset.len() {
            let (offset, sure) = (self.offset[first], confident[first]);
            let end = first
                + (self.offset[first..].iter().zip(&confident[first..]))
                    .position(|(&other, &placed)| other != offset || placed != sure)
                    .unwrap_or(self.offset.len() - first);
            // Sound before the broadcast started has no place on its clock.
            let at = time(first).max(-offset);
            let length = time(end) - at;
            if length > 0.0 {
                map.push(Span {
                    at,
                    broadcast: ((at + offset) * 1000.0).round() / 1000.0,
                    length,
                    estimated: !sure,
                });
            }
            first = end;
        }
        // `at + length` may round past the next span's start.
        for index in 1..map.len() {
            let next = map[index].at;
            let span = &mut map[index - 1];
            while span.at + span.length > next {
                span.length = span.length.next_down();
            }
        }
        map
    }
}

/// What a block shows at one agreed offset.
#[derive(Clone, Copy, Debug)]
enum Evidence {
    /// The block is too quiet or plain, and every offset costs the same.
    Plain,
    /// The offset leads outside the representative.
    Absent,
    /// The offset leads before the broadcast started.
    Before,
    Found {
        correlation: f32,
        offset: f64,
    },
}

impl Evidence {
    fn cost(self) -> f32 {
        match self {
            Self::Plain => 0.0,
            Self::Absent => ABSENT,
            Self::Before => 1.0,
            Self::Found { correlation, .. } => 1.0 - correlation.max(0.0),
        }
    }

    fn matched(self) -> bool {
        matches!(self, Self::Found { correlation, .. } if correlation >= MATCH)
    }
}

/// `None` when the budget ran out.
pub(super) fn align(
    reference: &Reference,
    candidate: &Track,
    budget: &Budget,
) -> Option<Alignment> {
    let blocks = candidate.len() / BLOCK;
    let plain: Vec<bool> = (0..blocks)
        .map(|block| !informative(candidate, block * BLOCK, BLOCK))
        .collect();
    let offsets = anchors::offsets(reference, candidate, &plain, budget)?;
    if offsets.is_empty() {
        return Some(Alignment::default());
    }
    let mut evidence = Vec::with_capacity(blocks);
    for (block, &plain) in plain.iter().enumerate() {
        if budget.exhausted() {
            return None;
        }
        evidence.push(
            offsets
                .iter()
                .map(|&offset| {
                    if plain {
                        Evidence::Plain
                    } else if time((block + 1) * BLOCK) + offset < EARLIEST {
                        Evidence::Before
                    } else {
                        let start = block * BLOCK;
                        match best(reference, candidate, start, BLOCK, frames(offset), SEARCH) {
                            None => Evidence::Absent,
                            Some((correlation, offset)) => Evidence::Found {
                                correlation,
                                offset,
                            },
                        }
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    let mut states = path(&evidence, &offsets);
    if !settle(&mut states, &evidence, &offsets) {
        return Some(Alignment::default());
    }
    let chosen: Vec<Evidence> = states
        .iter()
        .zip(&evidence)
        .map(|(&state, row)| row[state])
        .collect();
    let mut alignment = place(candidate, &states, &chosen, &offsets);
    for index in 1..alignment.segments.len() {
        refine(reference, candidate, &mut alignment, index);
    }
    verify(reference, candidate, &mut alignment);
    Some(alignment)
}

/// The cheapest offset for each block, paying for every change.
fn path(evidence: &[Vec<Evidence>], offsets: &[f64]) -> Vec<usize> {
    let count = offsets.len();
    let mut totals: Vec<f32> = offsets
        .iter()
        .zip(&evidence[0])
        .map(|(offset, evidence)| {
            let start = if offset.abs() > LIKELY_START {
                UNLIKELY_START
            } else {
                0.0
            };
            start + evidence.cost()
        })
        .collect();
    let mut from: Vec<Vec<usize>> = Vec::with_capacity(evidence.len());
    for row in &evidence[1..] {
        let mut next = vec![0.0; count];
        let mut back = vec![0; count];
        for state in 0..count {
            let (mut cheapest, mut source) = (totals[state], state);
            for other in (0..count).filter(|&other| other != state) {
                let step = if (offsets[other] - offsets[state]).abs() <= DRIFT_LIMIT {
                    DRIFT
                } else {
                    JUMP
                };
                if totals[other] + step < cheapest {
                    (cheapest, source) = (totals[other] + step, other);
                }
            }
            next[state] = cheapest + row[state].cost();
            back[state] = source;
        }
        totals = next;
        from.push(back);
    }
    let mut state = (0..count)
        .min_by(|&a, &b| totals[a].total_cmp(&totals[b]))
        .expect("there is an offset");
    let mut states = vec![state];
    for back in from.iter().rev() {
        state = back[state];
        states.push(state);
    }
    states.reverse();
    states
}

/// Runs of blocks whose offsets differ by drift at most, as `(first, end)`.
fn segments(states: &[usize], offsets: &[f64]) -> Vec<(usize, usize)> {
    let mut segments = Vec::new();
    let mut first = 0;
    for block in 1..=states.len() {
        if block == states.len()
            || (offsets[states[block]] - offsets[states[block - 1]]).abs() > DRIFT_LIMIT
        {
            segments.push((first, block));
            first = block;
        }
    }
    segments
}

/// Gives a segment to its neighbor when fewer than [`MIN_SUPPORT`] of its blocks match, since its
/// anchors do not agree, or when nothing in it contradicts the neighbor's offset, which keeps an
/// offset across a gap in the representative. Returns whether a segment remains.
fn settle(states: &mut [usize], evidence: &[Vec<Evidence>], offsets: &[f64]) -> bool {
    let unopposed = |blocks: std::ops::Range<usize>, state: usize| {
        blocks
            .into_iter()
            .all(|block| matches!(evidence[block][state], Evidence::Plain | Evidence::Absent))
    };
    loop {
        let mut change = None;
        for (first, end) in segments(states, offsets) {
            let before = (first > 0).then(|| states[first - 1]);
            let after = (end < states.len()).then(|| states[end]);
            let matched = (first..end)
                .filter(|&block| evidence[block][states[block]].matched())
                .count();
            let neighbor = if matched < MIN_SUPPORT {
                let Some(state) = before.or(after) else {
                    return false;
                };
                Some(state)
            } else {
                [before, after]
                    .into_iter()
                    .flatten()
                    .find(|&state| unopposed(first..end, state))
            };
            if let Some(state) = neighbor {
                change = Some((first, end, state));
                break;
            }
        }
        let Some((first, end, state)) = change else {
            return true;
        };
        states[first..end].fill(state);
    }
}

/// Gives every candidate frame the offset of its block, smoothed within its segment, and counts
/// the blocks compared on the path.
fn place(candidate: &Track, states: &[usize], chosen: &[Evidence], offsets: &[f64]) -> Alignment {
    let mut alignment = Alignment {
        offset: vec![0.0; candidate.len()],
        status: vec![Status::Unknown; candidate.len()],
        ..Alignment::default()
    };
    for item in chosen {
        if let Evidence::Found { correlation, .. } = item {
            alignment.compared += 1;
            alignment.matched += usize::from(*correlation >= MATCH);
        }
    }
    for (first, end) in segments(states, offsets) {
        let fallback = offsets[states[first]];
        let smoothed = smooth(&chosen[first..end], fallback);
        let mut run = 0;
        while run < smoothed.len() {
            let mut stop = run + 1;
            while stop < smoothed.len() && (smoothed[stop] - smoothed[run]).abs() <= DRIFT_STEP {
                stop += 1;
            }
            let offset = (median(&smoothed[run..stop]) * 100.0).round() / 100.0;
            alignment.offset[(first + run) * BLOCK..(first + stop) * BLOCK].fill(offset);
            run = stop;
        }
        alignment.segments.push(Segment {
            first: first * BLOCK,
            end: if end == states.len() {
                candidate.len()
            } else {
                end * BLOCK
            },
            evidence: 0,
        });
    }
    let tail = states.len() * BLOCK;
    if tail < candidate.len() {
        let last = alignment.offset[tail - 1];
        alignment.offset[tail..].fill(last);
    }
    alignment
}

/// Each block's offset: the median of the offsets measured within [`SMOOTHING`] blocks, else the
/// nearest measured one, else `fallback`.
fn smooth(chosen: &[Evidence], fallback: f64) -> Vec<f64> {
    let measured: Vec<(usize, f64)> = chosen
        .iter()
        .enumerate()
        .filter_map(|(block, item)| match *item {
            Evidence::Found {
                correlation,
                offset,
            } if correlation >= MATCH => Some((block, offset)),
            _ => None,
        })
        .collect();
    (0..chosen.len())
        .map(|block| {
            let near: Vec<f64> = measured
                .iter()
                .filter(|(other, _)| other.abs_diff(block) <= SMOOTHING)
                .map(|&(_, offset)| offset)
                .collect();
            if near.is_empty() {
                measured
                    .iter()
                    .min_by_key(|(other, _)| other.abs_diff(block))
                    .map_or(fallback, |&(_, offset)| offset)
            } else {
                median(&near)
            }
        })
        .collect()
}

/// Moves the change of offset between a segment and the one before it to the frame where the
/// sound agrees best, inside both segments. Looks a block to each side first, and further while
/// the best frame is at the edge, as over a plain stretch.
fn refine(reference: &Reference, candidate: &Track, alignment: &mut Alignment, index: usize) {
    let boundary = alignment.segments[index].first;
    let (lowest, highest) = (
        alignment.segments[index - 1].first,
        alignment.segments[index].end,
    );
    let shifts = [alignment.shift(boundary - 1), alignment.shift(boundary)];
    let score = |frame: usize, shift: i64| match vote(reference, candidate, frame, shift) {
        Some(true) => 1,
        Some(false) => -1,
        None => 0,
    };
    let mut radius = BLOCK;
    loop {
        let first = boundary.saturating_sub(radius).max(lowest);
        let end = (boundary + radius).min(highest);
        let scores: Vec<[i32; 2]> = (first..end)
            .map(|frame| shifts.map(|shift| score(frame, shift)))
            .collect();
        let mut total: i32 = scores.iter().map(|pair| pair[1]).sum();
        let (mut split, mut top) = (0, total);
        for (position, pair) in scores.iter().enumerate() {
            total += pair[0] - pair[1];
            if total > top {
                (split, top) = (position + 1, total);
            }
        }
        let at_edge = (split == 0 && first > lowest) || (split == end - first && end < highest);
        if !at_edge {
            let offsets = [alignment.offset[boundary - 1], alignment.offset[boundary]];
            alignment.offset[first..first + split].fill(offsets[0]);
            alignment.offset[first + split..end].fill(offsets[1]);
            alignment.segments[index - 1].end = first + split;
            alignment.segments[index].first = first + split;
            return;
        }
        radius *= 2;
    }
}

/// Whether the second of sound around a candidate frame matches the representative's at a shift,
/// or a frame to either side, which offsets that drift between their steps may need.
fn vote(reference: &Reference, candidate: &Track, frame: usize, shift: i64) -> Option<bool> {
    let mut vote = None;
    for shift in shift - 1..=shift + 1 {
        match judge(reference, candidate, frame, shift) {
            Some(true) => return Some(true),
            Some(false) => vote = Some(false),
            None => {}
        }
    }
    vote
}

/// Judges every sounding frame by whether most sounding frames within [`LOCAL`] of it match at
/// their offsets, and drops segments left empty.
fn verify(reference: &Reference, candidate: &Track, alignment: &mut Alignment) {
    let votes: Vec<Option<bool>> = (0..candidate.len())
        .map(|frame| vote(reference, candidate, frame, alignment.shift(frame)))
        .collect();
    for (frame, status) in alignment.status.iter_mut().enumerate() {
        if votes[frame].is_none() {
            continue;
        }
        let near = &votes[frame.saturating_sub(LOCAL)..(frame + LOCAL + 1).min(votes.len())];
        let matched = near.iter().filter(|&&vote| vote == Some(true)).count();
        let mismatched = near.iter().filter(|&&vote| vote == Some(false)).count();
        *status = if matched >= mismatched {
            Status::Matched
        } else {
            Status::Mismatched
        };
    }
    alignment
        .segments
        .retain(|segment| segment.first < segment.end);
    for segment in &mut alignment.segments {
        segment.evidence = alignment.status[segment.first..segment.end]
            .iter()
            .filter(|&&status| status == Status::Matched)
            .count();
    }
}

fn median(values: &[f64]) -> f64 {
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}
