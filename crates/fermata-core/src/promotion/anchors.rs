//! Proposes offsets: each informative block of the candidate is an anchor, searched for over the
//! whole representative, and only offsets that several anchors agree on count.

use super::Budget;
use super::align::BLOCK;
use super::audio::{BANDS, Track};
use super::reference::Reference;
use super::sound::{MATCH, best};

/// Fine frames in a coarse frame. Pairs of bands merge into a coarse band.
const COARSE: usize = 5;
const COARSE_BANDS: usize = BANDS / 2;
const COARSE_BLOCK: usize = BLOCK / COARSE;
/// Coarse correlation at or above which a position is refined.
const COARSE_MIN: f32 = 0.3;
/// Positions refined per anchor, at least this many coarse frames apart.
const PEAKS: usize = 4;
const PEAK_RADIUS: usize = 4;
/// Fine frames searched on each side of a coarse position.
const REFINE: i64 = 7;
/// Anchors whose offsets differ by at most `CHAIN` seconds chain into one offset at most `WIDTH`
/// wide, which needs anchors from `MIN_SUPPORT` blocks.
const CHAIN: f64 = 0.3;
const WIDTH: f64 = 1.0;
pub(super) const MIN_SUPPORT: usize = 2;
const MAX_OFFSETS: usize = 48;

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

/// Offsets that anchors from at least [`MIN_SUPPORT`] blocks agree on, most supported first.
/// `None` when the budget ran out.
pub(super) fn offsets(
    reference: &Reference,
    candidate: &Track,
    plain: &[bool],
    budget: &Budget,
) -> Option<Vec<f64>> {
    Some(agree(search(reference, candidate, plain, budget)?))
}

/// Searches the whole representative for each informative block.
fn search(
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
    // Each position's root sum of squares around its band means.
    let deviation: Vec<Option<f32>> = (0..positions)
        .map(|position| {
            let end = position + COARSE_BLOCK;
            if missing[end] != missing[position] {
                return None;
            }
            let mean_squares: f64 = (0..COARSE_BANDS)
                .map(|band| (sums[end][band] - sums[position][band]).powi(2))
                .sum::<f64>()
                / COARSE_BLOCK as f64;
            let squared = squares[end] - squares[position] - mean_squares;
            (squared > 1e-3).then(|| squared.sqrt() as f32)
        })
        .collect();
    let mut anchors = Vec::new();
    let mut scores = vec![f32::NEG_INFINITY; positions];
    for block in (0..plain.len()).filter(|&block| !plain[block]) {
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
            *score = deviation[position].map_or(f32::NEG_INFINITY, |deviation| {
                let product: f32 = pattern
                    .iter()
                    .zip(&theirs.values[position..position + COARSE_BLOCK])
                    .map(|(a, b)| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>())
                    .sum();
                product / (norm * deviation)
            });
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
            let near =
                position.saturating_sub(PEAK_RADIUS)..(position + PEAK_RADIUS + 1).min(positions);
            scores[near].fill(f32::NEG_INFINITY);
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
