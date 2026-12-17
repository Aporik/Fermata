//! Proves that the post-live replay holds the recording by broadcast time, without aligning.
//!
//! Assumed until the P17 study measures it: the replay is not byte-identical to the recording,
//! but its time 0 is the broadcast's start, so its own time is broadcast time. The proof then
//! asks four things of the decoded sound:
//!
//! - every recorded span lies inside the replay;
//! - the replay reaches the recording's end within [`END_TOLERANCE`];
//! - sparse clips of the replay match the recording at the same broadcast times;
//! - no range of [`MIN_SILENCE`] or more is silent in the replay while the recording sounds.
//!
//! A replay that fails any of them is aligned as any other candidate is.

use std::path::Path;

use super::audio::Track;
use super::reference::{Reference, SILENT, runs};
use super::sound::{MATCH, best, informative};
use super::{FPS, Part, Range, frames, time};
use crate::archive::Span;

/// How far a recorded span's start may fall outside the replay, in seconds.
const CONTAINED: f64 = 0.5;
/// How much sooner than the recording the replay may end, in seconds.
pub(super) const END_TOLERANCE: f64 = 5.0;
/// Where clips are taken in each recorded span, as shares of its length.
const CLIPS: [f64; 5] = [0.05, 0.25, 0.5, 0.75, 0.95];
/// Frames in a clip.
const CLIP: usize = 5 * FPS;
/// Frames a clip may move to match, for timestamps that round differently.
const CLIP_RADIUS: i64 = 3;
/// A replay frame this many dB quieter than the recording's, after their usual difference, is
/// silenced.
const QUIETER: f32 = 20.0;
/// The shortest silenced range that fails the proof, in seconds.
const MIN_SILENCE: f64 = 2.0;
/// Silenced ranges closer than this merge, in seconds.
const SILENCE_GAP: f64 = 1.0;

/// HOOK(P17): proves the replay from the media segments both files share, before any decoding,
/// once the study shows whether YouTube serves the recording's segments unchanged after the end.
/// Until then it proves nothing.
pub(super) fn segments_prove(_representative: &[Part], _candidate: &Path) -> bool {
    false
}

/// Whether `replay` holds everything `reference` recorded at the same broadcast times.
pub(super) fn proves(reference: &Reference, replay: &Track) -> bool {
    let ranges = reference.ranges();
    let Some(last) = ranges.last() else {
        return false;
    };
    let length = replay.length();
    if ranges.iter().any(|range| range.start > length + CONTAINED) {
        return false;
    }
    if length + END_TOLERANCE < last.end {
        return false;
    }
    clips_match(reference, replay, &ranges) && !silenced(reference, replay)
}

/// The replay's map when it proves: its own time is broadcast time.
pub(super) fn map(replay: &Track) -> Vec<Span> {
    vec![Span {
        at: 0.0,
        broadcast: 0.0,
        length: replay.length(),
        estimated: false,
    }]
}

/// Every informative clip matches, and at least one was informative.
fn clips_match(reference: &Reference, replay: &Track, ranges: &[Range]) -> bool {
    let mut compared = 0;
    for range in ranges {
        for share in CLIPS {
            let center = range.start + share * range.length();
            let Ok(start) = usize::try_from(frames(center) - (CLIP / 2) as i64) else {
                continue;
            };
            if start + CLIP > replay.len() || !informative(replay, start, CLIP) {
                continue;
            }
            match best(reference, replay, start, CLIP, 0, CLIP_RADIUS) {
                Some((score, _)) if score >= MATCH => compared += 1,
                // Too little of the recording is there to compare.
                None => {}
                Some(_) => return false,
            }
        }
    }
    compared > 0
}

/// Whether the replay is silent, or far quieter than usual, for [`MIN_SILENCE`] where the
/// recording sounds.
fn silenced(reference: &Reference, replay: &Track) -> bool {
    let audible: Vec<usize> = (0..reference.len().min(replay.len()))
        .filter(|&frame| reference.audible(frame) && replay.level[frame] >= SILENT)
        .collect();
    let mut differences: Vec<f32> = audible
        .iter()
        .map(|&frame| replay.level[frame] - reference.track.level[frame])
        .collect();
    differences.sort_by(f32::total_cmp);
    let usual = differences
        .get(differences.len() / 2)
        .copied()
        .unwrap_or(0.0);
    let flags: Vec<bool> = (0..reference.len())
        .map(|frame| {
            reference.audible(frame)
                && replay.level.get(frame).is_some_and(|&level| {
                    level < SILENT || level < reference.track.level[frame] + usual - QUIETER
                })
        })
        .collect();
    let mut runs = runs(&flags).map(|(first, end)| (time(first), time(end)));
    let Some(mut current) = runs.next() else {
        return false;
    };
    for (start, end) in runs {
        if start - current.1 < SILENCE_GAP {
            current.1 = end;
            continue;
        }
        if current.1 - current.0 >= MIN_SILENCE {
            return true;
        }
        current = (start, end);
    }
    current.1 - current.0 >= MIN_SILENCE
}
