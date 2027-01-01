//! Offline Haas-ja-v1.5 recognition. The desktop supplies the three ONNX graphs.
mod chunks;
mod mel;
#[cfg(test)]
mod tests;
mod text;

use crate::captions::file::Cue;
use crate::import::Cancel;
use crate::{pcm, process::bundled};
pub use chunks::{Block, block, count, is_length};
pub(crate) use chunks::{chunks_within, nominal};
use mel::{BANDS, Mel};
use serde::Deserialize;
use std::{fs::File, path::Path};
use text::Vocabulary;

/// Samples in a second.
pub const RATE: usize = 16_000;
const HOP: usize = 160;
/// The most samples the model takes at once.
const LIMIT: usize = 30 * RATE;
/// Milliseconds of an encoder frame.
const FRAME: usize = 80;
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
    /// How many seconds the labels come late.
    timestamp_lag: f64,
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
    pub fn load(folder: &Path, model: M) -> Result<Self, Error> {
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
            lag_ms: (config.timestamp_lag * 1000.0).round() as usize,
            model,
        })
    }

    /// The cues of one chunk of 16 kHz mono samples, on the chunk's own seconds. A chunk too
    /// short for the model has none.
    pub fn recognize(&mut self, audio: &[f32], cancel: &Cancel) -> Result<Vec<Cue>, Error> {
        let tokens = self.labels(audio, cancel)?;
        Ok(self.cues(&tokens, audio.len()))
    }

    /// The labels that [`Self::recognize`] makes its cues of.
    pub fn labels(&mut self, audio: &[f32], cancel: &Cancel) -> Result<Vec<Token>, Error> {
        check(cancel)?;
        if audio.len() > LIMIT || audio.iter().any(|sample| !sample.is_finite()) {
            return Err(Error::Decode);
        }
        if audio.len() < 2 * HOP {
            return Ok(Vec::new());
        }
        let features = self.mel.features(audio, cancel)?;
        self.decode(&features, cancel)
    }

    /// The cues of `tokens`, which [`Self::decode`] read from a chunk of `samples` samples.
    pub fn cues(&self, tokens: &[Token], samples: usize) -> Vec<Cue> {
        (self.vocab).cues(tokens, samples / (RATE / 1000), self.lag_ms)
    }

    /// The labels of a chunk from its normalized log-mel, 128 bands of frames.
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
}

/// Decodes block `index` of `file`, which is `length` seconds long, and cuts it. It ends soon
/// after `cancelled` holds.
pub fn decode_block(
    tools: &Path,
    file: &Path,
    length: f64,
    index: u32,
    cancelled: impl Fn() -> bool,
) -> Result<Block, Error> {
    let ffmpeg = bundled(tools, "ffmpeg").ok_or(Error::Decode)?;
    Block::cut(index, length, |seconds| {
        pcm::span(&ffmpeg, file, RATE, seconds, cancelled).map_err(|error| match error {
            pcm::DecodeError::Stopped => Error::Cancelled,
            pcm::DecodeError::Failed(_) => Error::Decode,
        })
    })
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
            tokens.push(Token {
                id,
                ms: time * FRAME,
            });
            label = Some(id);
            symbols += 1;
        }
        // A frame that spends its labels without advancing gives way to the next one. The last
        // label stays the input there.
        if duration > 0 || id == BLANK || symbols == MAX_SYMBOLS {
            time += duration.max(1);
            symbols = 0;
        }
    }
    check(cancel)?;
    Ok(tokens)
}
