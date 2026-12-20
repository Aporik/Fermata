//! Offline Haas-ja-v1.5 recognition. The desktop supplies the three ONNX graphs.
mod chunks;
mod mel;
#[cfg(test)]
mod tests;
mod text;

use crate::archive::{Segment, VersionId};
use crate::import::Cancel;
use crate::music::detection::Range;
use crate::{pcm, process::bundled};
use chunks::{Chunks, LIMIT};
use mel::{BANDS, Mel};
use serde::Deserialize;
use std::{fs::File, path::Path};
use text::Vocabulary;

const RATE: usize = 16_000;
const HOP: usize = 160;
const BLANK: usize = 3072;
const MAX_SYMBOLS: usize = 10;
pub type Frame = [f32; 640];

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("speech recognition cancelled")]
    Cancelled,
    #[error("audio decode failed")]
    Decode,
    #[error("speech model failed")]
    Model,
}

fn check(cancel: &Cancel) -> Result<(), Error> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

pub trait Model {
    /// [1, 128, frames] to the valid projected encoder frames.
    fn encode(&mut self, mel: &[f32]) -> Result<Vec<Frame>, Error>;
    /// Start with zero state and the blank label. After a nonblank, advance the
    /// prediction network. After a blank, reuse its projection in the joint graph.
    /// Returns the label and duration in encoder frames.
    fn predict(&mut self, frame: &Frame, label: Option<usize>) -> Result<(usize, usize), Error>;
}

#[derive(Deserialize)]
struct Config {
    sample_rate: usize,
    subsampling: usize,
    blank_id: usize,
    durations: Vec<usize>,
    max_symbols: usize,
    punctuation: Vec<char>,
}

pub struct Recognizer<M> {
    mel: Mel,
    model: M,
    vocab: Vocabulary,
    lag_ms: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Token {
    pub id: usize,
    /// Time from the start of this chunk, before lag correction.
    pub ms: usize,
}

impl<M: Model> Recognizer<M> {
    pub fn load(folder: &Path, timestamp_lag: f64, model: M) -> Result<Self, Error> {
        let file = File::open(folder.join("config.json")).map_err(|_| Error::Model)?;
        let config: Config = serde_json::from_reader(file).map_err(|_| Error::Model)?;
        if config.sample_rate != RATE
            || config.subsampling != 8
            || config.blank_id != BLANK
            || config.durations != [0, 1, 2, 3, 4]
            || config.max_symbols != MAX_SYMBOLS
        {
            return Err(Error::Model);
        }
        Ok(Self {
            mel: Mel::load(folder)?,
            vocab: Vocabulary::load(folder, config.punctuation)?,
            lag_ms: (timestamp_lag * 1000.0).round() as usize,
            model,
        })
    }

    /// One contiguous chunk of 16 kHz mono samples.
    pub fn features(&mut self, audio: &[f32], cancel: &Cancel) -> Result<Vec<f32>, Error> {
        check(cancel)?;
        if !(2 * HOP..=LIMIT).contains(&audio.len()) || audio.iter().any(|x| !x.is_finite()) {
            return Err(Error::Decode);
        }
        self.mel.features(audio, cancel)
    }

    pub fn decode(&mut self, features: &[f32], cancel: &Cancel) -> Result<Vec<Token>, Error> {
        check(cancel)?;
        if !features.len().is_multiple_of(BANDS)
            || !(2..=LIMIT / HOP).contains(&(features.len() / BANDS))
        {
            return Err(Error::Model);
        }
        let frames = self.model.encode(features)?;
        if frames.len() != (features.len() / BANDS).div_ceil(8) {
            return Err(Error::Model);
        }
        greedy(&mut self.model, &frames, cancel)
    }

    /// Spans are on the input version's clock. The job places them through the
    /// current map at save time. Report completed audio seconds excluding skips.
    pub fn transcribe(
        &mut self,
        tools: &Path,
        file: &Path,
        version: VersionId,
        skipped: &[Range],
        cancel: &Cancel,
        mut progress: impl FnMut(f64, std::time::Duration),
    ) -> Result<Vec<Segment>, Error> {
        let ffmpeg = bundled(tools, "ffmpeg").ok_or(Error::Decode)?;
        let mut chunks = Chunks::new(skipped);
        let mut segments = Vec::new();
        let mut completed = 0;
        let mut recognize = |offset: usize, audio: &[f32]| {
            let start = std::time::Instant::now();
            let features = self.features(audio, cancel)?;
            let tokens = self.decode(&features, cancel)?;
            let samples_per_ms = RATE / 1000;
            segments.extend(self.vocab.segments(
                &tokens,
                version,
                offset / samples_per_ms,
                audio.len() / samples_per_ms,
                self.lag_ms,
            ));
            completed += audio.len();
            progress(completed as f64 / RATE as f64, start.elapsed());
            check(cancel)
        };
        let mut failure = None;
        pcm::stream(
            &ffmpeg,
            file,
            RATE,
            pcm::Format::F32,
            || cancel.is_cancelled(),
            |audio| {
                chunks.push(audio, &mut recognize).map_err(|error| {
                    failure = Some(error);
                    pcm::DecodeError::Stopped
                })
            },
        )
        .map_err(|e| match e {
            pcm::DecodeError::Stopped => failure.unwrap_or(Error::Cancelled),
            pcm::DecodeError::Failed(_) => Error::Decode,
        })?;
        chunks.finish(recognize)?;
        check(cancel)?;
        Ok(segments)
    }
}

fn greedy(model: &mut impl Model, frames: &[Frame], cancel: &Cancel) -> Result<Vec<Token>, Error> {
    let mut tokens = Vec::new();
    let mut label = Some(BLANK);
    let mut time = 0;
    let mut symbols = 0;
    while time < frames.len() {
        check(cancel)?;
        let (id, duration) = model.predict(&frames[time], label)?;
        if id > BLANK || duration > 4 {
            return Err(Error::Model);
        }
        if id == BLANK {
            label = None;
        } else {
            tokens.push(Token { id, ms: time * 80 });
            label = Some(id);
            symbols += 1;
        }
        // Stop this chunk if the decoder exhausts its symbol budget without
        // advancing. A normal chunk can contain many more than ten labels.
        if symbols == MAX_SYMBOLS && duration == 0 {
            break;
        }
        if duration > 0 || id == BLANK {
            time += duration.max(1);
            symbols = 0;
        }
    }
    check(cancel)?;
    Ok(tokens)
}
