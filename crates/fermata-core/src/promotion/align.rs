//! Places the candidate on the broadcast clock.
//!
//! Each five-second block of the candidate is an anchor. A coarse search over the whole
//! representative proposes a few offsets for it, and a fine search refines them. Offsets that at
//! least two anchors agree on become the states of a path through the blocks, which pays for every
//! change of offset, so it changes only where the sound demands it. A repeated song matches at
//! several offsets, and the path keeps the one it is on.

use super::audio::{BAND_FLOOR, BANDS, FPS, Track, ZERO_LEVEL};
use super::{Budget, Range, time};
use crate::archive::Span;

/// A candidate frame below this level in dB under full scale is digital silence.
pub(super) const SILENT: f32 = -70.0;
/// A representative frame at or above this level is audible.
pub(super) const AUDIBLE: f32 = -60.0;
/// Frames in a block, the unit of evidence.
const BLOCK: usize = 5 * FPS;
/// Fine frames in a coarse frame. Pairs of bands merge into a coarse band.
const COARSE: usize = 5;
const COARSE_BANDS: usize = BANDS / 2;
const COARSE_BLOCK: usize = BLOCK / COARSE;
/// Correlation at or above which a block's sound matches at an offset.
pub(super) const MATCH: f32 = 0.6;
/// Coarse correlation at or above which a position is refined.
const COARSE_MIN: f32 = 0.3;
/// Positions refined per anchor, at least this many coarse frames apart.
const PEAKS: usize = 4;
const PEAK_RADIUS: usize = 4;
/// Fine frames searched on each side of a coarse position, and of an agreed offset.
const REFINE: i64 = 7;
const SEARCH: i64 = 6;
/// Anchors whose offsets differ by at most `CHAIN` seconds chain into one offset at most `WIDTH`
/// wide, which needs anchors from `MIN_SUPPORT` blocks.
const CHAIN: f64 = 0.3;
const WIDTH: f64 = 1.0;
const MIN_SUPPORT: usize = 2;
const MAX_OFFSETS: usize = 48;
/// The path's cost of changing offset, of drifting to an offset at most `DRIFT_LIMIT` seconds
/// away, and of a block whose offset leads outside the representative. Sound cannot come more
/// than `EARLIEST` seconds before the broadcast starts.
const JUMP: f32 = 3.0;
const DRIFT: f32 = 0.1;
const DRIFT_LIMIT: f64 = 1.0;
const ABSENT: f32 = 0.5;
const EARLIEST: f64 = -10.0;
/// Breaks ties, as when one song fills a broadcast, toward a candidate that starts with it.
const LIKELY_START: f64 = 5.0;
const UNLIKELY_START: f32 = 0.5;
/// Least spread of a block's band energies, in dB, to tell positions apart.
const MIN_SPREAD: f32 = 3.0;
/// Least share of a block's frames that must be compared.
const MIN_COMPARED: f64 = 0.4;
/// Offsets within one segment that differ by more than this many seconds start a new span.
const DRIFT_STEP: f64 = 0.15;
/// Frames on each side of a frame that judge its sound near a change of offset.
const LOCAL: usize = 5;
const LOCAL_MATCH: f32 = 0.5;

/// The representative on the broadcast clock, one frame per tenth of a second from its start.
pub(super) struct Reference {
    pub(super) track: Track,
    /// Whether a part holds the frame.
    pub(super) present: Vec<bool>,
}

impl Reference {
    /// Where parts overlap, the first part's frames count.
    pub(super) fn new(parts: &[Track], maps: &[&[Span]]) -> Self {
        let end = maps
            .iter()
            .flat_map(|map| map.iter())
            .map(|span| span.broadcast + span.length)
            .fold(0.0, f64::max);
        let length = (end * FPS as f64).ceil() as usize;
        let mut track = Track {
            level: vec![ZERO_LEVEL; length],
            bands: vec![[BAND_FLOOR; BANDS]; length],
        };
        let mut present = vec![false; length];
        for (part, map) in parts.iter().zip(maps) {
            for span in map.iter() {
                let first = (span.at * FPS as f64).ceil() as usize;
                let end = ((span.at + span.length) * FPS as f64).ceil() as usize;
                for frame in first..end.min(part.len()) {
                    let broadcast = span.broadcast + time(frame) - span.at;
                    let at = (broadcast * FPS as f64).round();
                    if at < 0.0 || at as usize >= length || present[at as usize] {
                        continue;
                    }
                    let at = at as usize;
                    present[at] = true;
                    track.level[at] = part.level[frame];
                    track.bands[at] = part.bands[frame];
                }
            }
        }
        Self { track, present }
    }

    pub(super) fn len(&self) -> usize {
        self.present.len()
    }

    /// Recorded seconds, with overlap between parts counted once.
    pub(super) fn recorded(&self) -> f64 {
        time(self.present.iter().filter(|&&present| present).count())
    }

    pub(super) fn audible(&self) -> bool {
        (0..self.len()).any(|frame| self.present[frame] && self.track.level[frame] >= AUDIBLE)
    }

    pub(super) fn ranges(&self) -> Vec<Range> {
        runs(&self.present)
            .map(|(first, end)| Range {
                start: time(first),
                end: time(end),
            })
            .collect()
    }

    /// The frame `shift` frames after the candidate's `frame`, when a part holds it.
    pub(super) fn at(&self, frame: usize, shift: i64) -> Option<usize> {
        let at = usize::try_from(frame as i64 + shift).ok()?;
        self.present.get(at).copied()?.then_some(at)
    }
}

/// Runs of `true`, as `(first, end)`.
pub(super) fn runs(flags: &[bool]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut index = 0;
    std::iter::from_fn(move || {
        let first = index + flags[index..].iter().position(|&flag| flag)?;
        let end = first
            + flags[first..]
                .iter()
                .position(|&flag| !flag)
                .unwrap_or(flags.len() - first);
        index = end;
        Some((first, end))
    })
}

/// How a candidate frame's sound compares at its offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Matched,
    Mismatched,
    /// Too quiet, too plain, or outside the representative to tell.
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
    /// In candidate order. Empty when nothing aligned.
    pub(super) segments: Vec<Segment>,
    matched: usize,
    compared: usize,
}

impl Alignment {
    /// Frames from a candidate frame to its broadcast frame.
    pub(super) fn shift(&self, frame: usize) -> i64 {
        (self.offset[frame] * FPS as f64).round() as i64
    }

    pub(super) fn match_rate(&self) -> Option<f64> {
        (self.compared > 0).then(|| self.matched as f64 / self.compared as f64)
    }

    /// Spans of frames that share an offset, from broadcast time 0.
    pub(super) fn map(&self) -> Vec<Span> {
        let mut map: Vec<Span> = Vec::new();
        let mut first = 0;
        while first < self.offset.len() {
            let offset = self.offset[first];
            let end = first
                + self.offset[first..]
                    .iter()
                    .position(|&other| other != offset)
                    .unwrap_or(self.offset.len() - first);
            let (mut at, finish) = (time(first), time(end));
            let mut broadcast = at + offset;
            if broadcast + finish - at > 0.0 {
                if broadcast < 0.0 {
                    at -= broadcast;
                    broadcast = 0.0;
                }
                map.push(Span {
                    at,
                    broadcast: (broadcast * 1000.0).round() / 1000.0,
                    length: finish - at,
                });
            }
            first = end;
        }
        // `at + length` may round past the next span's start.
        for index in 1..map.len() {
            let next = map[index].at;
            let span = &mut map[index - 1];
            while span.at + span.length > next {
                span.length = f64::from_bits(span.length.to_bits() - 1);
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
        .map(|block| !informative(candidate, block * BLOCK))
        .collect();
    let anchors = anchors(reference, candidate, &plain, budget)?;
    let offsets = agree(anchors);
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
                        return Evidence::Plain;
                    }
                    if time((block + 1) * BLOCK) + offset < EARLIEST {
                        return Evidence::Before;
                    }
                    let center = (offset * FPS as f64).round() as i64;
                    match best(reference, candidate, block * BLOCK, BLOCK, center, SEARCH) {
                        None => Evidence::Absent,
                        Some((correlation, offset)) => Evidence::Found {
                            correlation,
                            offset,
                        },
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    let mut states = path(&evidence, &offsets);
    if !settle(&mut states, &evidence, &offsets) {
        return Some(Alignment::default());
    }
    Some(place(reference, candidate, &states, &evidence, &offsets))
}

/// Whether a block has enough sound, varied enough, to tell positions apart.
fn informative(track: &Track, start: usize) -> bool {
    let frames: Vec<usize> = (start..start + BLOCK)
        .filter(|&frame| track.level[frame] >= SILENT)
        .collect();
    if (frames.len() as f64) < MIN_COMPARED * BLOCK as f64 {
        return false;
    }
    let mut means = [0.0; BANDS];
    for &frame in &frames {
        for (mean, value) in means.iter_mut().zip(track.bands[frame]) {
            *mean += value / frames.len() as f32;
        }
    }
    let spread = frames
        .iter()
        .flat_map(|&frame| track.bands[frame].into_iter().zip(means))
        .map(|(value, mean)| (value - mean).powi(2))
        .sum::<f32>()
        / (frames.len() * BANDS) as f32;
    spread >= MIN_SPREAD * MIN_SPREAD
}

/// Correlation of the candidate's `length` frames from `start` with the representative's frames
/// `shift` later. Each band's mean is removed on each side, so loudness and tilt do not count.
/// Silent candidate frames and frames no part holds are left out. `None` when too few remain.
fn similarity(
    reference: &Reference,
    candidate: &Track,
    start: usize,
    length: usize,
    shift: i64,
) -> Option<f32> {
    let pairs: Vec<(usize, usize)> = (start..start + length)
        .filter(|&frame| candidate.level[frame] >= SILENT)
        .filter_map(|frame| Some((frame, reference.at(frame, shift)?)))
        .collect();
    if (pairs.len() as f64) < MIN_COMPARED * length as f64 || pairs.len() < 2 {
        return None;
    }
    let mut means = [[0.0f32; BANDS]; 2];
    for &(ours, theirs) in &pairs {
        for band in 0..BANDS {
            means[0][band] += candidate.bands[ours][band];
            means[1][band] += reference.track.bands[theirs][band];
        }
    }
    for side in &mut means {
        for mean in side.iter_mut() {
            *mean /= pairs.len() as f32;
        }
    }
    let (mut product, mut ours_squared, mut theirs_squared) = (0.0f32, 0.0f32, 0.0f32);
    for &(ours, theirs) in &pairs {
        for band in 0..BANDS {
            let a = candidate.bands[ours][band] - means[0][band];
            let b = reference.track.bands[theirs][band] - means[1][band];
            product += a * b;
            ours_squared += a * a;
            theirs_squared += b * b;
        }
    }
    let scale = (ours_squared * theirs_squared).sqrt();
    Some(if scale > 1e-6 { product / scale } else { 0.0 })
}

/// The best correlation within `radius` frames of `center`, and its offset in seconds,
/// interpolated between frames.
fn best(
    reference: &Reference,
    candidate: &Track,
    start: usize,
    length: usize,
    center: i64,
    radius: i64,
) -> Option<(f32, f64)> {
    let scores: Vec<Option<f32>> = (center - radius..=center + radius)
        .map(|shift| similarity(reference, candidate, start, length, shift))
        .collect();
    let (index, top) = scores
        .iter()
        .enumerate()
        .filter_map(|(index, score)| Some((index, (*score)?)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut fraction = 0.0;
    if let (Some(Some(before)), Some(Some(after))) = (
        index.checked_sub(1).map(|index| scores[index]),
        scores.get(index + 1),
    ) {
        let curve = before - 2.0 * top + after;
        if curve < 0.0 {
            fraction = (0.5 * (before - after) / curve).clamp(-0.5, 0.5);
        }
    }
    let shift = center - radius + index as i64;
    Some((top, (shift as f64 + f64::from(fraction)) / FPS as f64))
}

/// Coarse frames: the mean of [`COARSE`] frames and of band pairs.
struct Coarse {
    values: Vec<[f32; COARSE_BANDS]>,
    present: Vec<bool>,
}

impl Coarse {
    fn new(track: &Track, present: Option<&[bool]>) -> Self {
        let count = track.len() / COARSE;
        let mut values = Vec::with_capacity(count);
        let mut whole = Vec::with_capacity(count);
        for coarse in 0..count {
            let frames = coarse * COARSE..(coarse + 1) * COARSE;
            whole.push(present.is_none_or(|present| present[frames.clone()].iter().all(|&p| p)));
            values.push(std::array::from_fn(|band| {
                frames
                    .clone()
                    .map(|frame| track.bands[frame][2 * band] + track.bands[frame][2 * band + 1])
                    .sum::<f32>()
                    / (2 * COARSE) as f32
            }));
        }
        Self {
            values,
            present: whole,
        }
    }
}

/// A block whose sound matches the representative at an offset in seconds.
struct Anchor {
    block: usize,
    offset: f64,
}

/// Searches the whole representative for each informative block.
fn anchors(
    reference: &Reference,
    candidate: &Track,
    plain: &[bool],
    budget: &Budget,
) -> Option<Vec<Anchor>> {
    let theirs = Coarse::new(&reference.track, Some(&reference.present));
    let ours = Coarse::new(candidate, None);
    let positions = (theirs.values.len() + 1).saturating_sub(COARSE_BLOCK);
    // Window sums over every position: of each band, of squares, and of missing frames.
    let mut sums = vec![[0.0f64; COARSE_BANDS]; theirs.values.len() + 1];
    let mut squares = vec![0.0f64; theirs.values.len() + 1];
    let mut missing = vec![0usize; theirs.values.len() + 1];
    for (index, values) in theirs.values.iter().enumerate() {
        for band in 0..COARSE_BANDS {
            sums[index + 1][band] = sums[index][band] + f64::from(values[band]);
        }
        squares[index + 1] = squares[index] + values.iter().map(|&v| f64::from(v * v)).sum::<f64>();
        missing[index + 1] = missing[index] + usize::from(!theirs.present[index]);
    }
    let spread: Vec<Option<f64>> = (0..positions)
        .map(|position| {
            let end = position + COARSE_BLOCK;
            if missing[end] != missing[position] {
                return None;
            }
            let mean_squares: f64 = (0..COARSE_BANDS)
                .map(|band| (sums[end][band] - sums[position][band]).powi(2))
                .sum::<f64>()
                / COARSE_BLOCK as f64;
            let spread = squares[end] - squares[position] - mean_squares;
            (spread > 1e-3).then(|| spread.sqrt())
        })
        .collect();
    let mut anchors = Vec::new();
    let mut scores = vec![f32::NEG_INFINITY; positions];
    for (block, _) in plain.iter().enumerate().filter(|(_, plain)| !**plain) {
        if budget.exhausted() {
            return None;
        }
        let start = block * COARSE_BLOCK;
        let mut pattern = ours.values[start..start + COARSE_BLOCK].to_vec();
        for band in 0..COARSE_BANDS {
            let mean = pattern.iter().map(|values| values[band]).sum::<f32>() / COARSE_BLOCK as f32;
            for values in &mut pattern {
                values[band] -= mean;
            }
        }
        let norm = pattern.iter().flatten().map(|v| v * v).sum::<f32>().sqrt();
        if norm < 1e-3 {
            continue;
        }
        for (position, score) in scores.iter_mut().enumerate() {
            *score = match spread[position] {
                None => f32::NEG_INFINITY,
                Some(spread) => {
                    let product: f32 = pattern
                        .iter()
                        .zip(&theirs.values[position..position + COARSE_BLOCK])
                        .map(|(a, b)| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>())
                        .sum();
                    product / (norm * spread as f32)
                }
            };
        }
        for _ in 0..PEAKS {
            let Some((position, &top)) =
                scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
            else {
                break;
            };
            if top < COARSE_MIN {
                break;
            }
            for score in &mut scores
                [position.saturating_sub(PEAK_RADIUS)..(position + PEAK_RADIUS + 1).min(positions)]
            {
                *score = f32::NEG_INFINITY;
            }
            let center = (position * COARSE) as i64 - (block * BLOCK) as i64;
            if let Some((correlation, offset)) =
                best(reference, candidate, block * BLOCK, BLOCK, center, REFINE)
                && correlation >= MATCH
            {
                anchors.push(Anchor { block, offset });
            }
        }
    }
    Some(anchors)
}

/// Offsets that anchors from at least [`MIN_SUPPORT`] blocks agree on, most supported first.
fn agree(mut anchors: Vec<Anchor>) -> Vec<f64> {
    anchors.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    let mut agreed: Vec<(usize, f64)> = Vec::new();
    let mut index = 0;
    while index < anchors.len() {
        let first = anchors[index].offset;
        let mut end = index + 1;
        while end < anchors.len()
            && anchors[end].offset - anchors[end - 1].offset <= CHAIN
            && anchors[end].offset - first <= WIDTH
        {
            end += 1;
        }
        let group = &anchors[index..end];
        let mut blocks: Vec<usize> = group.iter().map(|anchor| anchor.block).collect();
        blocks.sort_unstable();
        blocks.dedup();
        if blocks.len() >= MIN_SUPPORT {
            agreed.push((blocks.len(), group[group.len() / 2].offset));
        }
        index = end;
    }
    agreed.sort_by_key(|&(support, _)| std::cmp::Reverse(support));
    agreed.truncate(MAX_OFFSETS);
    agreed.into_iter().map(|(_, offset)| offset).collect()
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
            let (mut best, mut source) = (totals[state], state);
            for other in 0..count {
                let step = if other == state {
                    continue;
                } else if (offsets[other] - offsets[state]).abs() <= DRIFT_LIMIT {
                    DRIFT
                } else {
                    JUMP
                };
                if totals[other] + step < best {
                    (best, source) = (totals[other] + step, other);
                }
            }
            next[state] = best + row[state].cost();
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
    loop {
        let all = segments(states, offsets);
        let unopposed = |(first, end): (usize, usize), state: usize| {
            (first..end)
                .all(|block| matches!(evidence[block][state], Evidence::Plain | Evidence::Absent))
        };
        let mut change = None;
        for (index, &(first, end)) in all.iter().enumerate() {
            let before = (index > 0).then(|| states[first - 1]);
            let after = (end < states.len()).then(|| states[end]);
            let matched = (first..end)
                .filter(|&block| evidence[block][states[block]].matched())
                .count();
            change = if matched < MIN_SUPPORT {
                match before.or(after) {
                    Some(state) => Some((first, end, state)),
                    None => return false,
                }
            } else {
                [before, after]
                    .into_iter()
                    .flatten()
                    .find(|&state| unopposed((first, end), state))
                    .map(|state| (first, end, state))
            };
            if change.is_some() {
                break;
            }
        }
        let Some((first, end, state)) = change else {
            return true;
        };
        states[first..end].fill(state);
    }
}

/// Gives every candidate frame its offset and status, and finds where each change of offset falls.
fn place(
    reference: &Reference,
    candidate: &Track,
    states: &[usize],
    evidence: &[Vec<Evidence>],
    offsets: &[f64],
) -> Alignment {
    let mut alignment = Alignment {
        offset: vec![0.0; candidate.len()],
        status: vec![Status::Unknown; candidate.len()],
        ..Alignment::default()
    };
    let chosen: Vec<Evidence> = states
        .iter()
        .zip(evidence)
        .map(|(&state, row)| row[state])
        .collect();
    for item in &chosen {
        if let Evidence::Found { correlation, .. } = item {
            alignment.compared += 1;
            alignment.matched += usize::from(*correlation >= MATCH);
        }
    }
    let all = segments(states, offsets);
    for &(first, end) in &all {
        let measured: Vec<(usize, f64)> = (first..end)
            .filter_map(|block| match chosen[block] {
                Evidence::Found {
                    correlation,
                    offset,
                } if correlation >= MATCH => Some((block, offset)),
                _ => None,
            })
            .collect();
        let smoothed: Vec<f64> = (first..end)
            .map(|block| {
                let near: Vec<f64> = measured
                    .iter()
                    .filter(|(other, _)| other.abs_diff(block) <= 3)
                    .map(|&(_, offset)| offset)
                    .collect();
                if near.is_empty() {
                    measured
                        .iter()
                        .min_by_key(|(other, _)| other.abs_diff(block))
                        .map_or(offsets[states[block]], |&(_, offset)| offset)
                } else {
                    median(near)
                }
            })
            .collect();
        let mut run = 0;
        while run < smoothed.len() {
            let mut stop = run + 1;
            while stop < smoothed.len() && (smoothed[stop] - smoothed[run]).abs() <= DRIFT_STEP {
                stop += 1;
            }
            let offset = (median(smoothed[run..stop].to_vec()) * 100.0).round() / 100.0;
            let frames = (first + run) * BLOCK..(first + stop) * BLOCK;
            alignment.offset[frames].fill(offset);
            run = stop;
        }
        for block in first..end {
            let status = match chosen[block] {
                Evidence::Found { correlation, .. } if correlation >= MATCH => Status::Matched,
                Evidence::Found { .. } => Status::Mismatched,
                _ => Status::Unknown,
            };
            alignment.status[block * BLOCK..(block + 1) * BLOCK].fill(status);
        }
        let start = first * BLOCK;
        let close = if end == states.len() {
            candidate.len()
        } else {
            end * BLOCK
        };
        alignment.segments.push(Segment {
            first: start,
            end: close,
            evidence: 0,
        });
    }
    let tail = states.len() * BLOCK;
    if tail > 0 && tail < candidate.len() {
        let last = alignment.offset[tail - 1];
        alignment.offset[tail..].fill(last);
    }
    // Frames to judge one by one: around each change of offset and each mismatched block.
    let mut zone = vec![false; candidate.len()];
    for index in 1..all.len() {
        let frames = refine(reference, candidate, &mut alignment, index);
        zone[frames].fill(true);
    }
    for (block, item) in chosen.iter().enumerate() {
        if matches!(item, Evidence::Found { correlation, .. } if *correlation < MATCH) {
            let frames =
                block.saturating_sub(1) * BLOCK..((block + 2) * BLOCK).min(candidate.len());
            zone[frames].fill(true);
        }
    }
    sharpen(reference, candidate, &mut alignment, &zone);
    for segment in &mut alignment.segments {
        segment.evidence = alignment.status[segment.first..segment.end]
            .iter()
            .filter(|&&status| status == Status::Matched)
            .count();
    }
    alignment
}

/// Moves the change of offset between a segment and the one before it to the frame where the
/// sound agrees best, within the block on each side. Returns the frames it searched.
fn refine(
    reference: &Reference,
    candidate: &Track,
    alignment: &mut Alignment,
    index: usize,
) -> std::ops::Range<usize> {
    let boundary = alignment.segments[index].first;
    let (first, end) = (boundary - BLOCK, (boundary + BLOCK).min(candidate.len()));
    let offsets = [alignment.offset[boundary - 1], alignment.offset[boundary]];
    let shifts = offsets.map(|offset| (offset * FPS as f64).round() as i64);
    let local: Vec<[f32; 2]> = (first..end)
        .map(|frame| shifts.map(|shift| local(reference, candidate, frame, shift).unwrap_or(0.0)))
        .collect();
    let mut score: f32 = local.iter().map(|scores| scores[1]).sum();
    let (mut split, mut top) = (0, score);
    for (index, scores) in local.iter().enumerate() {
        score += scores[0] - scores[1];
        if score > top {
            (split, top) = (index + 1, score);
        }
    }
    alignment.offset[first..first + split].fill(offsets[0]);
    alignment.offset[first + split..end].fill(offsets[1]);
    alignment.segments[index - 1].end = first + split;
    alignment.segments[index].first = first + split;
    first..end
}

/// The correlation of the second of sound around a candidate frame, `shift` frames on.
fn local(reference: &Reference, candidate: &Track, frame: usize, shift: i64) -> Option<f32> {
    if candidate.level[frame] < SILENT {
        return None;
    }
    let start = frame.saturating_sub(LOCAL);
    let length = (frame + LOCAL).min(candidate.len()) - start;
    similarity(reference, candidate, start, length, shift)
}

/// Judges each frame in `zone` by whether most sounding frames within [`LOCAL`] of it match at
/// their offsets.
fn sharpen(reference: &Reference, candidate: &Track, alignment: &mut Alignment, zone: &[bool]) {
    let votes: Vec<Option<bool>> = (0..candidate.len())
        .map(|frame| {
            if !zone[frame] {
                return None;
            }
            let score = local(reference, candidate, frame, alignment.shift(frame));
            score.map(|score| score >= LOCAL_MATCH)
        })
        .collect();
    for frame in (0..candidate.len()).filter(|&frame| zone[frame]) {
        if candidate.level[frame] < SILENT {
            alignment.status[frame] = Status::Unknown;
            continue;
        }
        let near = &votes[frame.saturating_sub(LOCAL)..(frame + LOCAL + 1).min(votes.len())];
        let matched = near.iter().filter(|&&vote| vote == Some(true)).count();
        let mismatched = near.iter().filter(|&&vote| vote == Some(false)).count();
        if matched + mismatched > 0 {
            alignment.status[frame] = if matched >= mismatched {
                Status::Matched
            } else {
                Status::Mismatched
            };
        }
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}
