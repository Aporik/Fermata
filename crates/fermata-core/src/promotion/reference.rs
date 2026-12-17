//! The representative on the broadcast clock.

use super::audio::{BAND_FLOOR, BANDS, Track, ZERO_LEVEL};
use super::{Range, frames, time};
use crate::archive::Span;

/// A candidate frame below this level in dB under full scale is digital silence.
pub(super) const SILENT: f32 = -70.0;
/// A representative frame at or above this level is audible.
pub(super) const AUDIBLE: f32 = -60.0;

/// The representative's frames, one per tenth of a second from the broadcast's start.
pub(super) struct Reference {
    pub(super) track: Track,
    /// Whether a part holds the frame.
    pub(super) present: Vec<bool>,
}

impl Reference {
    /// Places each part's frames where its map says. Where parts overlap, an audible frame
    /// replaces an inaudible one, so a dropout in one part does not hide another part's sound.
    /// `None` when the maps reach past `limit` seconds, which no real broadcast does.
    pub(super) fn new(parts: &[Track], maps: &[&[Span]], limit: f64) -> Option<Self> {
        let end = parts
            .iter()
            .zip(maps)
            .flat_map(|(part, map)| {
                map.iter()
                    .map(|span| span.broadcast + span.length.min(part.length() - span.at))
            })
            .fold(0.0, f64::max);
        if end > limit {
            return None;
        }
        let length = usize::try_from(frames(end)).unwrap_or(0);
        let mut track = Track {
            level: vec![ZERO_LEVEL; length],
            bands: vec![[BAND_FLOOR; BANDS]; length],
        };
        let mut present = vec![false; length];
        for (part, map) in parts.iter().zip(maps) {
            for span in map.iter() {
                let first = usize::try_from(frames(span.at)).unwrap_or(0);
                let end = usize::try_from(frames(span.at + span.length)).unwrap_or(0);
                for frame in first..end.min(part.len()) {
                    let Ok(at) = usize::try_from(frames(span.broadcast + time(frame) - span.at))
                    else {
                        continue;
                    };
                    let louder = present.get(at).is_some_and(|&present| {
                        !present
                            || (track.level[at] < AUDIBLE && part.level[frame] > track.level[at])
                    });
                    if louder {
                        present[at] = true;
                        track.level[at] = part.level[frame];
                        track.bands[at] = part.bands[frame];
                    }
                }
            }
        }
        Some(Self { track, present })
    }

    pub(super) fn len(&self) -> usize {
        self.present.len()
    }

    /// Recorded seconds, with overlap between parts counted once.
    pub(super) fn recorded(&self) -> f64 {
        time(self.present.iter().filter(|&&present| present).count())
    }

    pub(super) fn audible(&self, frame: usize) -> bool {
        self.present[frame] && self.track.level[frame] >= AUDIBLE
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
