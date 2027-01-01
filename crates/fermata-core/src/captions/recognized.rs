//! Captions recognized on this PC: which items can get them, which chunks come first, and where
//! their cues show. Each row counts the seconds of one version's file, and the bar says which
//! version is heard when.

use std::collections::{HashMap, HashSet};

use super::file::Cue;
use super::original::{CaptionCue, Track, spoken};
use crate::archive::{Attachment, Item, VersionId};
use crate::music::On;
use crate::music::tracks::Bar;
use crate::speech;

/// The one language that the model recognizes.
const LANGUAGE: &str = "ja";

/// A cue stays until the next one when that starts at most this many seconds after its end, so
/// that no shorter blank flashes between them.
const BRIDGED: f64 = 1.0;

/// The seconds of each version on a bar whose file is there, has sound and tells its length.
pub type Lengths = HashMap<VersionId, f64>;

/// The chunks that are saved of each version.
pub type Done = HashMap<VersionId, HashSet<u32>>;

/// Whether this PC can caption what plays: saved sound in Japanese, in an item that is not being
/// recorded, without a `published` track on `bar`. `read` is as
/// [`published`](super::original::published) takes it.
pub fn recognizable(
    item: &Item,
    recording: bool,
    bar: &Bar,
    lengths: &Lengths,
    published: Option<&Track>,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
) -> bool {
    bar.on == On::Item
        && !recording
        && published.is_none()
        && (bar.pieces.iter()).any(|piece| lengths.contains_key(&piece.version))
        && spoken(item, &read) == LANGUAGE
}

/// A chunk that is not saved yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Missing {
    pub version: VersionId,
    pub chunk: u32,
    /// The seconds from the playhead until it plays. Infinite for one that played before.
    pub ahead: f64,
}

/// A chunk that a piece of the bar plays.
struct Played {
    chunk: (VersionId, u32),
    /// The seconds of the bar that it fills, as near as the grid tells.
    start: f64,
    end: f64,
}

/// The chunks of the sound on `bar`, in the order they play. One that plays twice is there twice.
fn played(bar: &Bar, lengths: &Lengths) -> Vec<Played> {
    (bar.pieces.iter())
        .filter_map(|piece| Some((piece, *lengths.get(&piece.version)?)))
        .flat_map(|(piece, length)| {
            let end = piece.at + (piece.end - piece.start);
            speech::chunks_within(piece.at..end, length).map(move |chunk| {
                let seconds = speech::nominal(chunk);
                let shift = piece.start - piece.at;
                Played {
                    chunk: (piece.version, chunk),
                    start: (seconds.start + shift).max(piece.start),
                    end: (seconds.end + shift).min(piece.end),
                }
            })
        })
        .collect()
}

/// The chunks that are missing: from the one under `playhead`, in seconds of the bar, to the end,
/// then from the start. In a gap the next piece comes first.
pub fn order(bar: &Bar, lengths: &Lengths, done: &Done, playhead: f64) -> Vec<Missing> {
    let mut played = played(bar, lengths);
    let first = (played.iter().position(|played| played.end > playhead)).unwrap_or(0);
    played.rotate_left(first);
    let mut seen = HashSet::new();
    (played.into_iter())
        .filter(|played| !is_done(done, &played.chunk) && seen.insert(played.chunk))
        .map(|played| Missing {
            version: played.chunk.0,
            chunk: played.chunk.1,
            ahead: if played.end > playhead {
                (played.start - playhead).max(0.0)
            } else {
                f64::INFINITY
            },
        })
        .collect()
}

/// How much of the sound on `bar` is done. 0 only when nothing is, and 100 only when all is.
pub fn percent(bar: &Bar, lengths: &Lengths, done: &Done) -> u8 {
    let all: HashSet<_> = (played(bar, lengths).into_iter())
        .map(|played| played.chunk)
        .collect();
    let made = all.iter().filter(|chunk| is_done(done, chunk)).count();
    if made == 0 {
        0
    } else if made == all.len() {
        100
    } else {
        (made * 100 / all.len()).clamp(1, 99) as u8
    }
}

fn is_done(done: &Done, (version, chunk): &(VersionId, u32)) -> bool {
    (done.get(version)).is_some_and(|chunks| chunks.contains(chunk))
}

/// The cues of `rows` where `bar` plays their seconds. Each cue stays until its version's next one
/// starts, or goes at its own end when that comes more than [`BRIDGED`] later. A piece's first cue
/// is parted from the one before.
pub fn cues_on(bar: &Bar, rows: &[(VersionId, Vec<Cue>)]) -> Track {
    let mut track = Track::default();
    for piece in &bar.pieces {
        let Some((_, cues)) = rows.iter().find(|(version, _)| *version == piece.version) else {
            continue;
        };
        let shift = piece.start - piece.at;
        let mut first = true;
        for (index, cue) in cues.iter().enumerate() {
            let next = (cues.get(index + 1))
                .map(|next| next.start)
                .filter(|&next| next <= cue.end + BRIDGED);
            let start = (cue.start + shift).max(piece.start);
            let end = (next.unwrap_or(cue.end) + shift).min(piece.end);
            if start < end {
                track.parted.push(first && !track.cues.is_empty());
                track.cues.push(CaptionCue {
                    start,
                    end,
                    text: cue.text.clone(),
                });
                first = false;
            }
        }
    }
    track
}

#[cfg(test)]
#[path = "recognized_tests.rs"]
mod tests;
