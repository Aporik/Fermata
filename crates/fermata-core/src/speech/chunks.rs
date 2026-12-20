use super::{Error, HOP, RATE};
use crate::music::detection::Range;

pub(super) const LIMIT: usize = 30 * RATE;

// Match Haas's 10 ms energy grid, searching only before the hard limit.
fn cut(audio: &[f32]) -> usize {
    let start = LIMIT - 5 * RATE;
    let energy: Vec<f64> = audio[start..LIMIT]
        .as_chunks::<HOP>()
        .0
        .iter()
        .map(|frame| frame.iter().map(|&v| f64::from(v).powi(2)).sum())
        .collect();
    let (offset, _) = energy
        .windows(10)
        .enumerate()
        .map(|(i, window)| (i, window.iter().sum::<f64>()))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    start + (offset + 5) * HOP
}

pub(super) struct Chunks {
    skipped: std::vec::IntoIter<std::ops::Range<usize>>,
    position: usize,
    pending: Vec<f32>,
}

impl Chunks {
    pub(super) fn new(skipped: &[Range]) -> Self {
        let samples = |s: f64| (s * RATE as f64).round() as usize;
        let mut spans: Vec<_> = skipped
            .iter()
            .map(|r| samples(r.start)..samples(r.end))
            .filter(|r| !r.is_empty())
            .collect();
        spans.sort_unstable_by_key(|r| r.start);
        Self {
            skipped: spans.into_iter(),
            position: 0,
            pending: Vec::new(),
        }
    }

    pub(super) fn push(
        &mut self,
        mut audio: &[f32],
        mut emit: impl FnMut(usize, &[f32]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        while !audio.is_empty() {
            let mut take = audio.len();
            if let Some(span) = self.skipped.as_slice().first() {
                if self.position >= span.end {
                    self.skipped.next();
                    continue;
                }
                if self.position >= span.start {
                    let skip = (span.end - self.position).min(take);
                    self.flush(&mut emit)?;
                    self.position += skip;
                    audio = &audio[skip..];
                    continue;
                }
                take = take.min(span.start - self.position);
            }

            // One sample of lookahead keeps an exactly 30 s final chunk intact.
            take = take.min(LIMIT + 1 - self.pending.len());
            self.pending.extend_from_slice(&audio[..take]);
            self.position += take;
            audio = &audio[take..];
            if self.pending.len() > LIMIT {
                let end = cut(&self.pending);
                emit(self.position - self.pending.len(), &self.pending[..end])?;
                self.pending.drain(..end);
            }
        }
        Ok(())
    }

    fn flush(
        &mut self,
        mut emit: impl FnMut(usize, &[f32]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        // Haas needs two mel frames for sample normalization.
        if self.pending.len() >= 2 * HOP {
            emit(self.position - self.pending.len(), &self.pending)?;
        }
        self.pending.clear();
        Ok(())
    }

    pub(super) fn finish(
        mut self,
        emit: impl FnMut(usize, &[f32]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.position == 0 {
            return Err(Error::Decode);
        }
        self.flush(emit)
    }
}
