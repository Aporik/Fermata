//! Bounded mono decode and power spectra shared by comparison, singing detection and speech
//! recognition.
use crate::process::{Process, command};
use std::f32::consts::PI;
use std::io::{ErrorKind, Read};
use std::ops::Range;
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

/// How often a decode waiting on ffmpeg checks its budget.
const POLL: Duration = Duration::from_millis(100);
#[derive(Debug)]
pub(crate) enum DecodeError {
    Stopped,
    Failed(String),
}

pub(crate) enum Format {
    I16,
    F32,
}

/// Every sample of `source`, in order.
pub(crate) fn stream(
    ffmpeg: &Path,
    source: &Path,
    rate: usize,
    format: Format,
    cancelled: impl Fn() -> bool,
    consume: impl FnMut(&[f32]) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    decode(ffmpeg, source, rate, None, format, cancelled, consume)
}

/// The samples of `seconds` of `source`, fewer where its sound ends before. The same seconds
/// always give the same samples. Another span that holds them too can place them some
/// milliseconds apart, since a decode starts at a packet.
pub(crate) fn span(
    ffmpeg: &Path,
    source: &Path,
    rate: usize,
    seconds: Range<f64>,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<f32>, DecodeError> {
    let mut samples = Vec::new();
    let seconds = Some(seconds);
    decode(
        ffmpeg,
        source,
        rate,
        seconds,
        Format::F32,
        cancelled,
        |read| {
            samples.extend_from_slice(read);
            Ok(())
        },
    )?;
    Ok(samples)
}

fn decode(
    ffmpeg: &Path,
    source: &Path,
    rate: usize,
    seconds: Option<Range<f64>>,
    format: Format,
    cancelled: impl Fn() -> bool,
    mut consume: impl FnMut(&[f32]) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    let codec = match format {
        Format::I16 => "s16le",
        Format::F32 => "f32le",
    };
    let mut decode = command(ffmpeg);
    decode.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    if let Some(seconds) = seconds {
        let length = seconds.end - seconds.start;
        decode.args(["-ss", &seconds.start.to_string()]);
        decode.args(["-t", &length.to_string()]);
    }
    decode
        .arg("-i")
        .arg(source)
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1"])
        // Pads a stream that starts late, and fills timestamp gaps, so a sample's position is
        // its time in the file.
        .args(["-af", &format!("aresample={rate}:async=1:first_pts=0")])
        .args(["-f", codec, "pipe:1"])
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
        let _ = (&mut stderr).take(65536).read_to_string(&mut text);
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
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
    let mut pending = Vec::new();
    let mut samples = Vec::new();
    loop {
        if cancelled() {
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
        pending.extend_from_slice(&bytes);
        let tail = match format {
            Format::I16 => {
                let (pairs, rest) = pending.as_chunks::<2>();
                samples.extend(
                    pairs
                        .iter()
                        .map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0),
                );
                rest.len()
            }
            Format::F32 => {
                let (words, rest) = pending.as_chunks::<4>();
                samples.extend(words.iter().map(|&b| f32::from_le_bytes(b)));
                rest.len()
            }
        };
        pending.drain(..pending.len() - tail);
        if let Err(error) = consume(&samples) {
            process.stop();
            return Err(error);
        }
    }
    // ffmpeg can close its output and go on running, so it has until its error output closes,
    // which it does as it exits, within the budget.
    let errors = loop {
        match errors.recv_timeout(POLL) {
            Ok(text) => break text,
            Err(RecvTimeoutError::Timeout) if cancelled() => {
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
    if !pending.is_empty() {
        return Err(DecodeError::Failed("partial audio sample".into()));
    }
    Ok(())
}
/// A radix-2 FFT of one fixed size.
pub(crate) struct Fft {
    twiddles: Vec<(f32, f32)>,
    reversed: Vec<usize>,
    buffer: Vec<(f32, f32)>,
    power: Vec<f32>,
}

impl Fft {
    pub(crate) fn new(size: usize) -> Self {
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
    pub(crate) fn power(&mut self, samples: &[f32], window: &[f32]) -> &[f32] {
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
