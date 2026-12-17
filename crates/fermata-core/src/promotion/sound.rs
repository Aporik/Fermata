//! Measures how alike the candidate's frames are to the representative's at a shift.

use super::FPS;
use super::audio::{BANDS, Track};
use super::reference::{Reference, SILENT};

/// Correlation at or above which a block's sound matches at an offset.
pub(super) const MATCH: f32 = 0.6;
/// Least spread of a block's band energies, in dB, to tell positions apart.
const MIN_SPREAD: f32 = 3.0;
/// Least share of a window's frames that must be compared.
const MIN_COMPARED: f64 = 0.4;
/// Frames on each side of a frame that judge it.
pub(super) const LOCAL: usize = 5;
/// A frame's second of sound matches when it correlates this well, or when its band energies
/// stay within `NEAR` dB of the representative's, as plain sound does that cannot correlate.
const LOCAL_MATCH: f32 = 0.5;
const NEAR: f32 = 4.0;

/// Whether `length` frames from `start` have enough sound, varied enough, to tell positions
/// apart.
pub(super) fn informative(track: &Track, start: usize, length: usize) -> bool {
    let frames: Vec<usize> = (start..start + length)
        .filter(|&frame| track.level[frame] >= SILENT)
        .collect();
    if (frames.len() as f64) < MIN_COMPARED * length as f64 {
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

/// Pairs of a sounding candidate frame and the sounding representative frame `shift` after it.
/// A silent representative frame holds nothing to compare, like one no part holds, so a dropout
/// in the representative does not push the candidate to another offset.
fn pairs(
    reference: &Reference,
    candidate: &Track,
    start: usize,
    length: usize,
    shift: i64,
) -> Vec<(usize, usize)> {
    (start..start + length)
        .filter(|&frame| candidate.level[frame] >= SILENT)
        .filter_map(|frame| Some((frame, reference.at(frame, shift)?)))
        .filter(|&(_, at)| reference.track.level[at] >= SILENT)
        .collect()
}

/// Correlation of the paired frames' band energies after removing each band's mean on each side,
/// so loudness and tilt do not count.
fn correlation(reference: &Reference, candidate: &Track, pairs: &[(usize, usize)]) -> f32 {
    let mut means = [[0.0f32; BANDS]; 2];
    for &(ours, theirs) in pairs {
        for band in 0..BANDS {
            means[0][band] += candidate.bands[ours][band] / pairs.len() as f32;
            means[1][band] += reference.track.bands[theirs][band] / pairs.len() as f32;
        }
    }
    let (mut product, mut ours_squared, mut theirs_squared) = (0.0f32, 0.0f32, 0.0f32);
    for &(ours, theirs) in pairs {
        for band in 0..BANDS {
            let a = candidate.bands[ours][band] - means[0][band];
            let b = reference.track.bands[theirs][band] - means[1][band];
            product += a * b;
            ours_squared += a * a;
            theirs_squared += b * b;
        }
    }
    let scale = (ours_squared * theirs_squared).sqrt();
    if scale > 1e-6 { product / scale } else { 0.0 }
}

/// The root mean square difference of the paired frames' band energies in dB, after removing
/// their mean difference.
fn distance(reference: &Reference, candidate: &Track, pairs: &[(usize, usize)]) -> f32 {
    let differences = || {
        pairs.iter().flat_map(|&(ours, theirs)| {
            candidate.bands[ours]
                .into_iter()
                .zip(reference.track.bands[theirs])
                .map(|(a, b)| a - b)
        })
    };
    let count = (pairs.len() * BANDS) as f32;
    let mean = differences().sum::<f32>() / count;
    (differences().map(|d| (d - mean).powi(2)).sum::<f32>() / count).sqrt()
}

/// Correlation of the candidate's `length` frames from `start` with the representative's frames
/// `shift` later. Silent candidate frames and frames no part holds are left out. `None` when
/// too few remain.
pub(super) fn similarity(
    reference: &Reference,
    candidate: &Track,
    start: usize,
    length: usize,
    shift: i64,
) -> Option<f32> {
    let pairs = pairs(reference, candidate, start, length, shift);
    ((pairs.len() as f64) >= MIN_COMPARED * length as f64 && pairs.len() >= 2)
        .then(|| correlation(reference, candidate, &pairs))
}

/// The best correlation within `radius` frames of `center`, and its offset in seconds,
/// interpolated between frames.
pub(super) fn best(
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

/// The frames within [`LOCAL`] of `frame`, as `(start, length)`.
fn window(candidate: &Track, frame: usize) -> (usize, usize) {
    let start = frame.saturating_sub(LOCAL);
    (start, (frame + LOCAL + 1).min(candidate.len()) - start)
}

/// Whether the second of sound around a sounding candidate frame matches the representative's,
/// `shift` on. `None` for a silent frame, or when too little of the representative is there.
pub(super) fn judge(
    reference: &Reference,
    candidate: &Track,
    frame: usize,
    shift: i64,
) -> Option<bool> {
    if candidate.level[frame] < SILENT {
        return None;
    }
    let (start, length) = window(candidate, frame);
    let pairs = pairs(reference, candidate, start, length, shift);
    if (pairs.len() as f64) < MIN_COMPARED * length as f64 {
        return None;
    }
    Some(
        distance(reference, candidate, &pairs) <= NEAR
            || correlation(reference, candidate, &pairs) >= LOCAL_MATCH,
    )
}
