//! CED-Mini features and b-mini2 singing ranges. Only completed spans grow with duration.
mod mel;
#[cfg(test)]
mod tests;

use crate::import::Cancel;
use crate::pcm;
use crate::process::bundled;
use mel::{MARGIN, Mel, WINDOW};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
use std::time::{Duration, Instant};

const RATE: usize = 16000;
const GROUP: usize = 7680;
const KEEP: usize = 15;
const BATCH: usize = 4;
const STEP: usize = BATCH * KEEP * GROUP;
const WIDTH: usize = 1024;
const CONTEXT: usize = 33;
const TOKENS: usize = 252 * 256;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Analysis {
    pub duration: f64,
    pub spans: Vec<Range>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Range {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Cancelled,
    Decode,
    Model,
}

pub trait Model {
    /// [batch, 64, 1008] to [batch, 252, 256], frequency before time.
    fn encode(&mut self, windows: &[f32]) -> Result<Vec<f32>, Error>;
    /// [batch, 67, 1024] to one logit per center group.
    fn score(&mut self, contexts: &[f32]) -> Result<Vec<f32>, Error>;
}

#[derive(Default)]
pub struct Progress {
    pub seconds: f64,
    pub paused: Duration,
}

/// Yield as long as the last inference took while acquisition writes.
pub fn rest(busy: Duration, cancel: &Cancel) -> Duration {
    let pause = Instant::now();
    let until = pause + busy;
    while !cancel.is_cancelled() && Instant::now() < until {
        std::thread::park_timeout(
            until
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50)),
        );
    }
    pause.elapsed()
}

pub fn analyze(
    tools: &Path,
    file: &Path,
    model: &mut impl Model,
    cancel: &Cancel,
    progress: impl Fn(f64),
    stats: &mut Progress,
    writing: impl Fn() -> bool,
) -> Result<Analysis, Error> {
    let ffmpeg = bundled(tools, "ffmpeg").ok_or(Error::Decode)?;
    let mut stream = Stream::new(&writing, stats);
    let mut failure = None;
    pcm::stream(
        &ffmpeg,
        file,
        RATE,
        pcm::Format::F32,
        || cancel.is_cancelled(),
        |samples| {
            if let Err(error) = stream.push(samples, model, cancel) {
                failure = Some(error);
                return Err(pcm::DecodeError::Stopped);
            }
            progress(stream.stats.seconds);
            Ok(())
        },
    )
    .map_err(|e| match e {
        pcm::DecodeError::Stopped => failure.unwrap_or(Error::Cancelled),
        pcm::DecodeError::Failed(_) => Error::Decode,
    })?;
    stream.finish(model, cancel)
}

struct Stream<'a> {
    writing: &'a dyn Fn() -> bool,
    stats: &'a mut Progress,
    mel: Mel,
    samples: Vec<f32>,
    count: usize,
    // Offset of the first retained group in the sample buffer.
    offset: usize,
    head: Head,
}

impl<'a> Stream<'a> {
    fn new(writing: &'a dyn Fn() -> bool, stats: &'a mut Progress) -> Self {
        Self {
            writing,
            stats,
            mel: Mel::new(),
            samples: Vec::new(),
            count: 0,
            offset: 0,
            head: Head::default(),
        }
    }

    fn push(
        &mut self,
        samples: &[f32],
        model: &mut impl Model,
        cancel: &Cancel,
    ) -> Result<(), Error> {
        for chunk in samples.chunks(GROUP) {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            self.count += chunk.len();
            self.stats.seconds = self.count as f64 / RATE as f64;
            self.samples.extend_from_slice(chunk);
            if self.samples.len() >= self.offset + STEP + MARGIN {
                self.batch(BATCH * KEEP, model, cancel)?;
                self.samples.drain(..self.offset + STEP - MARGIN);
                self.offset = MARGIN;
            }
        }
        Ok(())
    }

    fn batch(
        &mut self,
        groups: usize,
        model: &mut impl Model,
        cancel: &Cancel,
    ) -> Result<(), Error> {
        let start = Instant::now();
        let windows = groups.div_ceil(KEEP);
        let mut mel = vec![0.0; windows * WINDOW];
        for (i, out) in mel.as_chunks_mut::<WINDOW>().0.iter_mut().enumerate() {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let first = (self.offset + i * KEEP * GROUP) as isize - (3 * GROUP) as isize;
            self.mel.window(&self.samples, first, out);
        }
        let tokens = model.encode(&mel)?;
        if tokens.len() != windows * TOKENS {
            return Err(Error::Model);
        }
        for i in 0..groups {
            let start = (i / KEEP) * TOKENS;
            self.head
                .add(pool(&tokens[start..start + TOKENS], i % KEEP + 3));
        }
        self.head.flush(model, cancel, false)?;
        // Yield once per inference batch, including the final short batch. A busy disk
        // never puts the acquisition thread to sleep or delays cancellation past one poll.
        if (self.writing)() {
            self.stats.paused += rest(start.elapsed(), cancel);
        }
        Ok(())
    }

    fn finish(mut self, model: &mut impl Model, cancel: &Cancel) -> Result<Analysis, Error> {
        if self.count == 0 {
            return Err(Error::Decode);
        }
        let mut groups = (self.samples.len() - self.offset).div_ceil(GROUP);
        while groups > 0 {
            let take = groups.min(BATCH * KEEP);
            self.batch(take, model, cancel)?;
            self.offset += take * GROUP;
            groups -= take;
        }
        self.head.flush(model, cancel, true)?;
        Ok(self.head.runs.finish(self.count))
    }
}

fn pool(tokens: &[f32], group: usize) -> Vec<f32> {
    let mut feature = vec![0.0; WIDTH];
    for (f, band) in feature.as_chunks_mut::<256>().0.iter_mut().enumerate() {
        let start = (f * 63 + group * 3) * 256;
        for (j, x) in band.iter_mut().enumerate() {
            *x = (tokens[start + j] + tokens[start + 256 + j] + tokens[start + 512 + j]) / 3.0;
        }
    }
    let norm = feature.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    for x in &mut feature {
        *x /= norm
    }
    feature
}

#[derive(Default)]
struct Head {
    groups: VecDeque<Vec<f32>>,
    runs: Runs,
}

impl Head {
    fn add(&mut self, feature: Vec<f32>) {
        if self.groups.is_empty() {
            self.groups
                .extend(std::iter::repeat_n(feature.clone(), CONTEXT))
        }
        self.groups.push_back(feature);
    }

    fn flush(&mut self, model: &mut impl Model, cancel: &Cancel, last: bool) -> Result<(), Error> {
        if last && let Some(edge) = self.groups.back().cloned() {
            self.groups.extend(std::iter::repeat_n(edge, CONTEXT));
        }
        let mut inputs = Vec::with_capacity(BATCH * (2 * CONTEXT + 1) * WIDTH);
        loop {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let n = self.groups.len().saturating_sub(2 * CONTEXT).min(BATCH);
            if n == 0 || (!last && n < BATCH) {
                return Ok(());
            }
            inputs.clear();
            for _ in 0..n {
                for group in self.groups.iter().take(2 * CONTEXT + 1) {
                    inputs.extend_from_slice(group)
                }
                self.groups.pop_front();
            }
            let logits = model.score(&inputs)?;
            if logits.len() != n || logits.iter().any(|x| !x.is_finite()) {
                return Err(Error::Model);
            }
            for score in logits {
                self.runs.push(score)
            }
        }
    }
}

#[derive(Default)]
struct Runs {
    at: usize,
    open: Option<(usize, usize)>,
    spans: Vec<Range>,
}

impl Runs {
    fn push(&mut self, logit: f32) {
        if logit > 0.0 {
            if let Some((_, end)) = self.open
                && self.at - end > 5 * RATE
            {
                self.close(self.at);
            }
            self.open.get_or_insert((self.at, 0)).1 = self.at + GROUP;
        }
        self.at += GROUP;
    }
    fn close(&mut self, count: usize) {
        if let Some((start, end)) = self.open.take() {
            let end = end.min(count);
            if end >= start + 30 * RATE {
                self.spans.push(Range {
                    start: start as f64 / RATE as f64,
                    end: end as f64 / RATE as f64,
                });
            }
        }
    }
    fn finish(mut self, count: usize) -> Analysis {
        self.close(count);
        Analysis {
            duration: count as f64 / RATE as f64,
            spans: self.spans,
        }
    }
}
