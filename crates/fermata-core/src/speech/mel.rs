use super::{Cancel, Error, HOP, check};
use crate::pcm::Fft;
use std::{fs, path::Path};

const FFT: usize = 512;
const BINS: usize = FFT / 2 + 1;
pub(super) const BANDS: usize = 128;

pub(super) struct Mel {
    fft: Fft,
    window: [f32; FFT],
    filters: Vec<Vec<(usize, f32)>>,
}

fn weights(path: &Path, count: usize) -> Result<Vec<f32>, Error> {
    let bytes = fs::read(path).map_err(|_| Error::Model)?;
    if bytes.len() != count * 4 {
        return Err(Error::Model);
    }
    let values: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect();
    if values.iter().any(|x| !x.is_finite()) {
        return Err(Error::Model);
    }
    Ok(values)
}

impl Mel {
    pub(super) fn load(folder: &Path) -> Result<Self, Error> {
        let mut window = [0.0; FFT];
        let left = (FFT - 400) / 2;
        window[left..left + 400].copy_from_slice(&weights(&folder.join("mel_window.f32"), 400)?);
        let bank = weights(&folder.join("mel_filterbank.f32"), BANDS * BINS)?;
        let filters = bank
            .as_chunks::<BINS>()
            .0
            .iter()
            .map(|band| {
                band.iter()
                    .copied()
                    .enumerate()
                    .filter(|&(_, w)| w != 0.0)
                    .collect()
            })
            .collect();
        Ok(Self {
            fft: Fft::new(FFT),
            window,
            filters,
        })
    }

    pub(super) fn features(&mut self, audio: &[f32], cancel: &Cancel) -> Result<Vec<f32>, Error> {
        let frames = audio.len() / HOP;
        let mut signal = vec![0.0; audio.len() + FFT];
        let mut previous = 0.0;
        for (out, &sample) in signal[FFT / 2..].iter_mut().zip(audio) {
            *out = sample - 0.97 * previous;
            previous = sample;
        }
        let mut mel = vec![0.0; BANDS * frames];
        for t in 0..frames {
            if t % 32 == 0 {
                check(cancel)?;
            }
            let power = self.fft.power(&signal[t * HOP..], &self.window);
            for (band, filter) in self.filters.iter().enumerate() {
                let energy: f32 = filter
                    .iter()
                    .map(|&(bin, weight)| power[bin] * weight)
                    .sum();
                mel[band * frames + t] = (energy + 2.0_f32.powi(-24)).ln();
            }
        }
        // Haas uses the sample standard deviation, accumulating both moments in f64.
        for band in mel.chunks_exact_mut(frames) {
            let mean = band.iter().map(|&v| f64::from(v)).sum::<f64>() / frames as f64;
            let sum = band
                .iter()
                .map(|&v| (f64::from(v) - mean).powi(2))
                .sum::<f64>();
            let scale = (sum / (frames - 1) as f64).sqrt() + 1e-5;
            for v in band {
                *v = ((f64::from(*v) - mean) / scale) as f32;
            }
        }
        Ok(mel)
    }
}
