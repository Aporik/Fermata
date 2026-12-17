//! Decodes a version's first audio stream through ffmpeg into frames of level and band energy.

use std::f32::consts::PI;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::Budget;
use crate::process::{Process, command};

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
/// How often a decode waiting on ffmpeg checks its budget.
const POLL: Duration = Duration::from_millis(100);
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

pub(super) enum DecodeError {
    Stopped,
    Failed(String),
}

/// Decodes `source` through `ffmpeg`. Calls `progress` with the seconds decoded so far, and stops
/// ffmpeg when the budget runs out.
pub(super) fn decode(
    ffmpeg: &Path,
    source: &Path,
    budget: &Budget,
    progress: &dyn Fn(f64),
) -> Result<Track, DecodeError> {
    let mut decode = command(ffmpeg);
    decode
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(source)
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1"])
        // Pads a stream that starts late, and fills timestamp gaps, so a sample's position is
        // its time in the file.
        .args(["-af", &format!("aresample={RATE}:async=1:first_pts=0")])
        .args(["-f", "s16le", "-c:a", "pcm_s16le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut process =
        Process::spawn(decode).map_err(|error| DecodeError::Failed(error.to_string()))?;
    let mut stdout = process.stdout().expect("stdout is piped");
    let mut stderr = process.stderr().expect("stderr is piped");
    let (sender, errors) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        let _ = sender.send(text);
    });
    // Reads on its own thread, so a stalled ffmpeg cannot outlast the budget.
    let (sender, chunks) = mpsc::sync_channel(4);
    thread::spawn(move || {
        loop {
            let mut bytes = vec![0; 1 << 16];
            let read = match stdout.read(&mut bytes) {
                Ok(0) => return,
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return;
                }
            };
            bytes.truncate(read);
            if sender.send(Ok(bytes)).is_err() {
                return;
            }
        }
    });
    let mut features = Features::new();
    let mut track = Track::default();
    let mut carry = None;
    let mut samples = Vec::new();
    loop {
        if budget.exhausted() {
            process.stop();
            return Err(DecodeError::Stopped);
        }
        let bytes = match chunks.recv_timeout(POLL) {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(error)) => {
                process.stop();
                return Err(DecodeError::Failed(error.to_string()));
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        samples.clear();
        let mut chunk = &bytes[..];
        if let Some(low) = carry.take()
            && let Some((&high, rest)) = chunk.split_first()
        {
            samples.push(f32::from(i16::from_le_bytes([low, high])) / 32768.0);
            chunk = rest;
        }
        let (pairs, rest) = chunk.as_chunks::<2>();
        carry = rest.first().copied();
        samples.extend(
            pairs
                .iter()
                .map(|&pair| f32::from(i16::from_le_bytes(pair)) / 32768.0),
        );
        features.push(&samples, &mut track);
        progress(track.length());
    }
    // ffmpeg can close its output and go on running, so it has until its error output closes,
    // which it does as it exits, within the budget.
    let errors = loop {
        match errors.recv_timeout(POLL) {
            Ok(text) => break text,
            Err(RecvTimeoutError::Timeout) if budget.exhausted() => {
                process.stop();
                return Err(DecodeError::Stopped);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break String::new(),
        }
    };
    let status = process
        .wait()
        .map_err(|error| DecodeError::Failed(error.to_string()))?;
    if !status.success() {
        let message = errors.trim();
        return Err(DecodeError::Failed(if message.is_empty() {
            format!("ffmpeg exited with {status}")
        } else {
            message.to_owned()
        }));
    }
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

/// A radix-2 FFT of one fixed size.
struct Fft {
    twiddles: Vec<(f32, f32)>,
    reversed: Vec<usize>,
    buffer: Vec<(f32, f32)>,
    power: Vec<f32>,
}

impl Fft {
    fn new(size: usize) -> Self {
        assert!(size.is_power_of_two());
        let bits = size.trailing_zeros();
        Self {
            twiddles: (0..size / 2)
                .map(|index| {
                    let angle = -2.0 * PI * index as f32 / size as f32;
                    (angle.cos(), angle.sin())
                })
                .collect(),
            reversed: (0..size)
                .map(|index| index.reverse_bits() >> (usize::BITS - bits))
                .collect(),
            buffer: vec![(0.0, 0.0); size],
            power: vec![0.0; size / 2 + 1],
        }
    }

    /// Squared magnitudes of the windowed samples' bins up to half the rate.
    fn power(&mut self, samples: &[f32], window: &[f32]) -> &[f32] {
        let size = self.buffer.len();
        for (index, &target) in self.reversed.iter().enumerate() {
            self.buffer[target] = (samples[index] * window[index], 0.0);
        }
        let mut length = 2;
        while length <= size {
            let stride = size / length;
            for start in (0..size).step_by(length) {
                for offset in 0..length / 2 {
                    let (wr, wi) = self.twiddles[offset * stride];
                    let (ar, ai) = self.buffer[start + offset];
                    let (br, bi) = self.buffer[start + offset + length / 2];
                    let (tr, ti) = (br * wr - bi * wi, br * wi + bi * wr);
                    self.buffer[start + offset] = (ar + tr, ai + ti);
                    self.buffer[start + offset + length / 2] = (ar - tr, ai - ti);
                }
            }
            length *= 2;
        }
        for (power, &(real, imaginary)) in self.power.iter_mut().zip(&self.buffer) {
            *power = real * real + imaginary * imaginary;
        }
        &self.power
    }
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
