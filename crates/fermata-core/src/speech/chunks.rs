//! The chunks of a file: its seconds, cut at quiet points near a fixed grid, so a chunk is the
//! same wherever the work starts.

use std::ops::{Range, RangeInclusive};

use super::{HOP, RATE};

/// Seconds between the grid's points.
const GRID: u32 = 26;
/// How far from its grid point a cut may lie, in seconds.
const REACH: f64 = 2.0;
/// Seconds that a block decodes on each side of its stretch of the grid, which hold the windows
/// of its first and last cut.
const MARGIN: f64 = 3.0;
/// How many chunks are decoded together.
const CHUNKS: u32 = 4;
/// The quiet stretch whose middle is a cut: 0.3 s, in frames of 10 ms.
const QUIET: usize = 30;

/// The longest file that is cut, in seconds: 30 days. A damaged file can claim any length.
const LONGEST: f64 = 30.0 * 86_400.0;

/// Whether `length` can be the seconds of a real file.
pub fn is_length(length: f64) -> bool {
    length > 0.0 && length <= LONGEST
}

/// The grid point `index`, in seconds.
fn grid(index: u32) -> f64 {
    f64::from(index) * f64::from(GRID)
}

/// How many chunks a file of `length` seconds has. A cut exists only where its whole window is
/// inside the file.
pub fn count(length: f64) -> u32 {
    (((length - REACH) / f64::from(GRID)).max(0.0) as u32).saturating_add(1)
}

/// The chunks of a file of `length` seconds that can hold any of `seconds`, wherever their cuts
/// fall.
pub(crate) fn chunks_within(seconds: Range<f64>, length: f64) -> RangeInclusive<u32> {
    let last = count(length) - 1;
    let at = |second: f64| ((second / f64::from(GRID)).max(0.0) as u32).min(last);
    at(seconds.start - REACH)..=at(seconds.end + REACH)
}

/// The seconds of `chunk`, as near as the grid alone tells. The last one ends with the file.
pub(crate) fn nominal(chunk: u32) -> Range<f64> {
    grid(chunk)..grid(chunk + 1)
}

/// The block that owns `chunk`.
pub fn block(chunk: u32) -> u32 {
    chunk / CHUNKS
}

/// The seconds of a file of `length` seconds that `block` decodes.
fn span(block: u32, length: f64) -> Range<f64> {
    let start = (grid(block * CHUNKS) - MARGIN).max(0.0);
    start..(grid((block + 1) * CHUNKS) + MARGIN).min(length)
}

/// A chunk's samples in its block.
struct Chunk {
    index: u32,
    samples: Range<usize>,
}

/// The samples of up to four chunks, decoded in one span. Both cuts of each chunk come from these
/// samples, so no chunk mixes two decodes.
pub struct Block {
    /// The file's second of the first sample.
    start: f64,
    samples: Vec<f32>,
    chunks: Vec<Chunk>,
}

impl Block {
    /// Cuts block `index` of a file of `length` seconds. `decode` gives the samples of the asked
    /// seconds. Silence stands in for what the sound lacks.
    pub fn cut<E>(
        index: u32,
        length: f64,
        decode: impl FnOnce(Range<f64>) -> Result<Vec<f32>, E>,
    ) -> Result<Self, E> {
        let span = span(index, length);
        let start = span.start;
        let size = ((span.end - start).max(0.0) * RATE as f64).round() as usize;
        let mut samples = decode(span)?;
        samples.resize(size, 0.0);
        let count = count(length);
        let edge = |chunk: u32| {
            if chunk == 0 {
                0
            } else if chunk == count {
                size
            } else {
                let from = ((grid(chunk) - REACH - start) * RATE as f64) as usize;
                let window = from..from + (2.0 * REACH) as usize * RATE;
                from + quietest(&samples[window])
            }
        };
        let first = index * CHUNKS;
        let chunks = (first..(first + CHUNKS).min(count))
            .map(|chunk| Chunk {
                index: chunk,
                samples: edge(chunk)..edge(chunk + 1),
            })
            .collect();
        Ok(Self {
            start,
            samples,
            chunks,
        })
    }

    /// The file's second where `chunk` starts, and its samples. `None` for another block's chunk.
    pub fn chunk(&self, chunk: u32) -> Option<(f64, &[f32])> {
        let chunk = self.chunks.iter().find(|own| own.index == chunk)?;
        let start = self.start + chunk.samples.start as f64 / RATE as f64;
        Some((start, &self.samples[chunk.samples.clone()]))
    }
}

/// The middle of the quietest 0.3 s of `audio`, the first of equals.
fn quietest(audio: &[f32]) -> usize {
    let energy: Vec<f64> = (audio.as_chunks::<HOP>().0.iter())
        .map(|frame| frame.iter().map(|&v| f64::from(v).powi(2)).sum())
        .collect();
    let (frame, _) = (energy.windows(QUIET).enumerate())
        .map(|(frame, window)| (frame, window.iter().sum::<f64>()))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("a window is longer than the quiet stretch");
    (frame + QUIET / 2) * HOP
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::LIMIT;

    /// Steady sound of `length` seconds, silent for 0.3 s around each of `quiet`.
    fn audio(length: f64, quiet: &[f64]) -> Vec<f32> {
        let sample = |second: f64| (second * RATE as f64).round() as usize;
        let mut audio = vec![0.5; sample(length)];
        for &middle in quiet {
            audio[sample(middle - 0.15)..sample(middle + 0.15)].fill(0.0);
        }
        audio
    }

    fn cut(index: u32, length: f64, audio: &[f32]) -> Block {
        let sample = |second: f64| ((second * RATE as f64).round() as usize).min(audio.len());
        Block::cut(index, length, |span| {
            Ok::<_, ()>(audio[sample(span.start)..sample(span.end)].to_vec())
        })
        .unwrap()
    }

    /// Each chunk's index, start and end in the file's seconds.
    fn chunks(block: &Block) -> Vec<(u32, f64, f64)> {
        (block.chunks.iter())
            .map(|chunk| {
                let (start, samples) = block.chunk(chunk.index).unwrap();
                let end = start + samples.len() as f64 / RATE as f64;
                (chunk.index, start, end)
            })
            .collect()
    }

    fn near(found: &[(u32, f64, f64)], expected: &[(u32, f64, f64)]) {
        assert_eq!(found.len(), expected.len(), "{found:?}");
        for (found, expected) in found.iter().zip(expected) {
            let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
            assert!(
                found.0 == expected.0 && close(found.1, expected.1) && close(found.2, expected.2),
                "{found:?} is not {expected:?}"
            );
        }
    }

    #[test]
    fn a_file_is_cut_at_the_quietest_point_near_each_grid_point() {
        // Quieter points out of reach of the grid change nothing.
        let quiet = [10.0, 24.15, 53.85, 78.0, 104.5, 128.2, 150.0];
        let length = 160.0;
        let audio = audio(length, &quiet);
        near(
            &chunks(&cut(0, length, &audio)),
            &[
                (0, 0.0, 24.15),
                (1, 24.15, 53.85),
                (2, 53.85, 78.0),
                (3, 78.0, 104.5),
            ],
        );
        // The next block finds the cut it shares in its own samples.
        near(
            &chunks(&cut(1, length, &audio)),
            &[(4, 104.5, 128.2), (5, 128.2, 154.15), (6, 154.15, 160.0)],
        );
        assert!(cut(1, length, &audio).chunk(3).is_none());
    }

    #[test]
    fn every_chunk_but_the_last_is_22_to_30_seconds_long() {
        let length = 470.0;
        // The cuts as near and as far from each other as they can be.
        let quiet: Vec<f64> = (1..18)
            .map(|k| grid(k) + if k % 2 == 0 { 1.85 } else { -1.85 })
            .collect();
        let audio = audio(length, &quiet);
        let count = count(length);
        let all: Vec<_> = (0..=block(count - 1))
            .flat_map(|index| chunks(&cut(index, length, &audio)))
            .collect();
        assert_eq!(all.len(), count as usize);
        assert_eq!((all[0].1, all.last().unwrap().2), (0.0, length));
        for (chunk, next) in all.iter().zip(&all[1..]) {
            assert!((22.0..=30.0).contains(&(chunk.2 - chunk.1)), "{chunk:?}");
            assert!((chunk.2 - next.1).abs() < 1e-6, "{chunk:?} {next:?}");
        }
    }

    #[test]
    fn equally_quiet_points_give_the_first() {
        let length = 60.0;
        let all = chunks(&cut(0, length, &vec![0.5; 60 * RATE]));
        near(
            &all,
            &[(0, 0.0, 24.15), (1, 24.15, 50.15), (2, 50.15, 60.0)],
        );
    }

    #[test]
    fn the_last_chunk_ends_with_the_file() {
        for (length, expected) in [(0.01, 1), (27.9, 1), (28.0, 2), (53.9, 2), (54.0, 3)] {
            assert_eq!(count(length), expected, "{length}");
            let all = chunks(&cut(0, length, &audio(length, &[])));
            assert_eq!(all.len(), expected as usize);
            assert!((all.last().unwrap().2 - length).abs() < 1e-4);
            let samples = |chunk: &(u32, f64, f64)| ((chunk.2 - chunk.1) * RATE as f64) as usize;
            assert!(all.iter().all(|chunk| samples(chunk) <= LIMIT));
        }
    }

    #[test]
    fn a_length_that_no_file_has_is_told_apart_and_counts_without_overflow() {
        let day = 86_400.0;
        for length in [0.01, 300.0, 30.0 * day] {
            assert!(is_length(length), "{length}");
        }
        let garbage = [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MAX,
            30.0 * day + 1.0,
            0.0,
            -5.0,
        ];
        for length in garbage {
            assert!(!is_length(length), "{length}");
            assert!(count(length) >= 1, "{length}");
        }
        assert_eq!(count(f64::MAX), u32::MAX);
    }

    #[test]
    fn silence_fills_what_the_sound_lacks() {
        let length = 60.0;
        let block = cut(0, length, &audio(30.0, &[26.0]));
        near(
            &chunks(&block),
            &[(0, 0.0, 26.0), (1, 26.0, 50.15), (2, 50.15, 60.0)],
        );
        let (_, last) = block.chunk(2).unwrap();
        assert!(last.iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn seconds_belong_to_every_chunk_that_a_cut_can_give_them() {
        let within = |start, end| chunks_within(start..end, 70.0);
        assert_eq!(within(0.0, 23.9), 0..=0);
        assert_eq!(within(0.0, 24.0), 0..=1);
        assert_eq!(within(27.9, 49.9), 0..=1);
        assert_eq!(within(28.0, 70.0), 1..=2);
        assert_eq!([0, 3, 4, 9].map(block), [0, 0, 1, 2]);
    }
}
