//! Decodes a version's first audio stream through ffmpeg into frames of level and band energy.

use super::Budget;
use crate::pcm::{self, Fft};
use std::f32::consts::PI;
use std::path::Path;

/// Samples per second that ffmpeg decodes to, in one channel.
const RATE: usize = 8000;
/// Frames per second. One frame is [`HOP`] samples.
pub(super) const FPS: usize = 10;
const HOP: usize = RATE / FPS;
/// Samples in each band energy's window, which ends where its frame ends.
const WINDOW: usize = 1024;
pub(super) const BANDS: usize = 16;
/// Band edges are spaced evenly in pitch between these, in Hz.
const LOWEST: f32 = 150.0;
const HIGHEST: f32 = 3800.0;
/// Band energies below this many dB under full scale read as this, so codec noise in pauses
/// matches digital silence.
pub(super) const BAND_FLOOR: f32 = -80.0;
/// The level of a frame of digital zeros.
pub(super) const ZERO_LEVEL: f32 = -120.0;

/// Frames of one decoded file, in order from its time 0.
#[derive(Clone, Default)]
pub(super) struct Track {
    /// Power of each frame's samples in dB under full scale.
    pub(super) level: Vec<f32>,
    /// Power of each frame's bands in dB under full scale, floored.
    pub(super) bands: Vec<[f32; BANDS]>,
}

impl Track {
    pub(super) fn len(&self) -> usize {
        self.level.len()
    }

    /// Seconds.
    pub(super) fn length(&self) -> f64 {
        self.len() as f64 / FPS as f64
    }

    #[cfg(test)]
    pub(super) fn from_samples(samples: &[f32]) -> Self {
        let mut features = Features::new();
        let mut track = Self::default();
        features.push(samples, &mut track);
        track
    }
}

pub(super) use pcm::DecodeError;
/// Decodes `source` through `ffmpeg`. Calls `progress` with the seconds decoded so far, and stops
/// ffmpeg when the budget runs out.
pub(super) fn decode(
    ffmpeg: &Path,
    source: &Path,
    budget: &Budget,
    progress: &dyn Fn(f64),
) -> Result<Track, DecodeError> {
    let mut features = Features::new();
    let mut track = Track::default();
    pcm::stream(
        ffmpeg,
        source,
        RATE,
        pcm::Format::I16,
        || budget.exhausted(),
        |samples| {
            features.push(samples, &mut track);
            progress(track.length());
            Ok(())
        },
    )?;
    if track.len() == 0 {
        return Err(DecodeError::Failed("no audio".into()));
    }
    Ok(track)
}

/// Turns a stream of samples into frames.
struct Features {
    /// Decoded samples, with at least [`WINDOW`] before the frame being filled.
    samples: Vec<f32>,
    /// Where the frame being filled starts in `samples`.
    next: usize,
    hann: Vec<f32>,
    /// Scales a band's summed squared magnitudes to its power.
    scale: f32,
    /// Each band's first and last FFT bin.
    edges: [(usize, usize); BANDS],
    fft: Fft,
}

impl Features {
    fn new() -> Self {
        let hann: Vec<f32> = (0..WINDOW)
            .map(|index| 0.5 - 0.5 * (2.0 * PI * index as f32 / WINDOW as f32).cos())
            .collect();
        let energy: f32 = hann.iter().map(|weight| weight * weight).sum();
        let bin = RATE as f32 / WINDOW as f32;
        let ratio = (HIGHEST / LOWEST).powf(1.0 / BANDS as f32);
        let edges = std::array::from_fn(|band| {
            let low = LOWEST * ratio.powi(band as i32);
            let first = (low / bin).round() as usize;
            let last = ((low * ratio / bin).round() as usize).max(first + 1) - 1;
            (first, last)
        });
        Self {
            samples: vec![0.0; WINDOW],
            next: WINDOW,
            hann,
            scale: 2.0 / (WINDOW as f32 * energy),
            edges,
            fft: Fft::new(WINDOW),
        }
    }

    fn push(&mut self, samples: &[f32], track: &mut Track) {
        self.samples.extend_from_slice(samples);
        while self.samples.len() - self.next >= HOP {
            self.next += HOP;
            self.frame(track);
        }
        if self.next > 8 * WINDOW {
            self.samples.drain(..self.next - WINDOW);
            self.next = WINDOW;
        }
    }

    /// Adds the frame that ends at `next`.
    fn frame(&mut self, track: &mut Track) {
        let window = &self.samples[self.next - WINDOW..self.next];
        let recent = &window[WINDOW - HOP..];
        let power = recent.iter().map(|sample| sample * sample).sum::<f32>() / HOP as f32;
        track.level.push(decibels(power).max(ZERO_LEVEL));
        let spectrum = self.fft.power(window, &self.hann);
        track.bands.push(std::array::from_fn(|band| {
            let (first, last) = self.edges[band];
            let sum: f32 = spectrum[first..=last].iter().sum();
            decibels(sum * self.scale).max(BAND_FLOOR)
        }));
    }
}

fn decibels(power: f32) -> f32 {
    10.0 * power.max(1e-14).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frequency: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .map(|index| amplitude * (2.0 * PI * frequency * index as f32 / RATE as f32).sin())
            .collect()
    }

    #[test]
    fn a_full_scale_tone_reads_near_minus_three_decibels_in_its_band() {
        let track = Track::from_samples(&tone(1000.0, 1.0, 1.0));
        assert_eq!(track.len(), FPS);
        let last = track.bands[FPS - 1];
        let loudest = last.iter().copied().fold(f32::MIN, f32::max);
        assert!((loudest + 3.0).abs() < 1.5, "{last:?}");
        assert!((track.level[FPS - 1] + 3.0).abs() < 0.1);
        assert!(last.iter().filter(|&&band| band > -40.0).count() <= 2);
    }

    #[test]
    fn digital_silence_reads_at_the_floors() {
        let track = Track::from_samples(&[0.0; RATE]);
        assert!(track.level.iter().all(|&level| level == ZERO_LEVEL));
        assert!(track.bands.iter().flatten().all(|&band| band == BAND_FLOOR));
    }
}
