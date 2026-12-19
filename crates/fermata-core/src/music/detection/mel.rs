use super::{GROUP, RATE};
use crate::pcm::Fft;
use std::f32::consts::TAU;

const N: usize = 512;
const HOP: usize = 160;
pub(super) const BANDS: usize = 64;
pub(super) const FRAMES: usize = 1008;
pub(super) const WINDOW: usize = BANDS * FRAMES;
pub(super) const MARGIN: usize = 3 * GROUP + N / 2;

pub(super) struct Mel {
    fft: Fft,
    hann: [f32; N],
    filters: [Vec<(usize, f32)>; BANDS],
}

impl Mel {
    pub(super) fn new() -> Self {
        // HTK mel scale, triangular weights on the positive FFT bins.
        let edges: [f64; BANDS + 2] = std::array::from_fn(|i| {
            700.0 * ((1.0 + 8000.0 / 700.0_f64).powf(i as f64 / (BANDS + 1) as f64) - 1.0)
        });
        let filters = std::array::from_fn(|i| {
            let (l, m, r) = (edges[i], edges[i + 1], edges[i + 2]);
            (0..=N / 2)
                .filter_map(|k| {
                    let hz = k as f64 * RATE as f64 / N as f64;
                    let weight = ((hz - l) / (m - l)).min((r - hz) / (r - m));
                    (weight > 0.0).then_some((k, weight as f32))
                })
                .collect()
        });
        Self {
            fft: Fft::new(N),
            hann: std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / N as f32).cos()),
            filters,
        }
    }

    // Reflect only at real signal edges. Missing groups outside the recording are silence.
    pub(super) fn window(&mut self, samples: &[f32], first: isize, out: &mut [f32]) {
        let mut reflected = [0.0; N];
        let mut peak = -100.0_f32;
        out.fill(peak);
        let len = samples.len() as isize;
        for t in 0..FRAMES {
            let center = first + (t * HOP) as isize;
            if center < 0 || center >= len {
                continue;
            }
            let start = center - (N / 2) as isize;
            let frame = if start >= 0 && start + N as isize <= len {
                &samples[start as usize..][..N]
            } else {
                let period = 2 * (len - 1).max(1);
                for (i, x) in reflected.iter_mut().enumerate() {
                    let pos = (start + i as isize).rem_euclid(period);
                    *x = samples[pos.min(period - pos).min(len - 1) as usize];
                }
                &reflected
            };
            let power = self.fft.power(frame, &self.hann);
            for (band, filter) in self.filters.iter().enumerate() {
                let energy: f32 = filter.iter().map(|&(k, w)| power[k] * w).sum();
                let db = 10.0 * energy.max(1e-10).log10();
                peak = peak.max(db);
                out[band * FRAMES + t] = db;
            }
        }
        for x in out {
            *x = x.max(peak - 120.0)
        }
    }
}
