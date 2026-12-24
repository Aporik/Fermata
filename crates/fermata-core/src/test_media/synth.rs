//! Generated sound for the promotion corpus and other checks by sound. Every sound comes from a
//! seed, so the same seed renders the same samples wherever it plays. Nothing is downloaded or
//! copied.

use std::f32::consts::TAU;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use super::cache;

/// Samples per second of generated sound. ffmpeg resamples it when it encodes.
pub(crate) const RATE: usize = 8000;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Sound {
    /// Voiced syllables in phrases, unique to the seed.
    Talk(u64),
    /// A melody with bass and drums. Its sections repeat inside it, as a chorus does.
    Song(u64),
    /// Breathy syllables near -50 dB under full scale.
    Whisper(u64),
    Silence,
    /// A steady 440 Hz sine 20 dB under full scale, which is the same at every offset.
    Hum,
    /// The live study's stream: a tone that changes every second, picked by a hash of the
    /// second, and the same six-second melody at 20 s in every 30 s.
    Tones,
    /// A song 16 dB under a voice.
    Over {
        song: u64,
        voice: u64,
    },
}

/// Renders sounds one after another, each for its seconds.
pub(crate) fn render(script: &[(Sound, f64)]) -> Vec<f32> {
    let mut samples = Vec::new();
    for &(sound, seconds) in script {
        let length = (seconds * RATE as f64).round() as usize;
        samples.extend(match sound {
            Sound::Talk(seed) => talk(seed, length, false),
            Sound::Song(seed) => song(seed, length),
            Sound::Whisper(seed) => talk(seed, length, true),
            Sound::Silence => vec![0.0; length],
            Sound::Hum => (0..length)
                .map(|index| 0.1 * (TAU * 440.0 * index as f32 / RATE as f32).sin())
                .collect(),
            Sound::Tones => tones(samples.len(), length),
            Sound::Over { song: tune, voice } => {
                let mut mixed = talk(voice, length, false);
                for (sample, other) in mixed.iter_mut().zip(song(tune, length)) {
                    *sample += 0.16 * other;
                }
                mixed
            }
        });
    }
    samples
}

/// SplitMix64.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    fn pick(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }
}

/// Phrases of syllables. A whisper excites its formants with noise instead of harmonics.
fn talk(seed: u64, length: usize, whisper: bool) -> Vec<f32> {
    let mut random = Random(seed ^ 0x7a1c);
    let mut samples = vec![0.0; length];
    let mut at = (random.range(0.05, 0.3) * RATE as f32) as usize;
    while at < length {
        for _ in 0..4 + random.pick(9) {
            let duration = (random.range(0.12, 0.32) * RATE as f32) as usize;
            let formants = [
                random.range(300.0, 850.0),
                random.range(850.0, 2400.0),
                random.range(2400.0, 3300.0),
            ];
            let loudness = random.range(0.08, 0.2);
            if random.unit() < 0.4 {
                let burst = (0.04 * RATE as f32) as usize;
                let mut previous = 0.0;
                for index in 0..burst.min(length.saturating_sub(at)) {
                    let noise = random.range(-1.0, 1.0);
                    samples[at + index] += 0.4 * loudness * (noise - previous);
                    previous = noise;
                }
                at = (at + burst).min(length);
            }
            let end = (at + duration).min(length);
            if whisper {
                breath(&mut samples[at..end], &formants, 0.006, &mut random);
            } else {
                let pitch = random.range(110.0, 240.0);
                let glide = random.range(-0.25, 0.25);
                voice(&mut samples[at..end], pitch, glide, &formants, loudness);
            }
            at = end + (random.range(0.04, 0.25) * RATE as f32) as usize;
            if at >= length {
                break;
            }
        }
        at += (random.range(0.4, 1.1) * RATE as f32) as usize;
    }
    samples
}

/// Harmonics near the formants, with a short attack and release.
fn voice(samples: &mut [f32], pitch: f32, glide: f32, formants: &[f32; 3], loudness: f32) {
    let count = samples.len();
    let length = count as f32;
    let mut partials: Vec<(f32, f32)> = (1..)
        .map(|harmonic| harmonic as f32)
        .take_while(|harmonic| harmonic * pitch < 3600.0)
        .map(|harmonic| {
            let frequency = harmonic * pitch;
            let weight: f32 = formants
                .iter()
                .map(|formant| (-((frequency - formant) / 160.0).powi(2)).exp())
                .sum::<f32>()
                + if harmonic == 1.0 { 0.3 } else { 0.0 };
            (harmonic, weight)
        })
        .filter(|&(_, weight)| weight > 0.05)
        .collect();
    let total: f32 = partials.iter().map(|(_, weight)| weight).sum();
    for (_, weight) in &mut partials {
        *weight *= loudness / total.max(1.0);
    }
    let mut phases = vec![0.0f32; partials.len()];
    for (index, sample) in samples.iter_mut().enumerate() {
        let progress = index as f32 / length;
        let frequency = pitch * (1.0 + glide * progress);
        let envelope = envelope(index, count, 0.015, 0.04);
        let mut value = 0.0;
        for ((harmonic, weight), phase) in partials.iter().zip(&mut phases) {
            *phase = (*phase + harmonic * frequency / RATE as f32).fract();
            value += weight * (TAU * *phase).sin();
        }
        *sample += envelope * value;
    }
}

/// Noise through resonators at the formants.
fn breath(samples: &mut [f32], formants: &[f32; 3], loudness: f32, random: &mut Random) {
    let mut filters: Vec<Resonator> = formants
        .iter()
        .map(|&formant| Resonator::new(formant, 200.0))
        .collect();
    let length = samples.len();
    for (index, sample) in samples.iter_mut().enumerate() {
        let noise = random.range(-1.0, 1.0);
        let value: f32 = filters.iter_mut().map(|filter| filter.next(noise)).sum();
        *sample += loudness * envelope(index, length, 0.03, 0.06) * value;
    }
}

/// A two-pole band pass.
struct Resonator {
    a1: f32,
    a2: f32,
    gain: f32,
    history: [f32; 2],
}

impl Resonator {
    fn new(frequency: f32, width: f32) -> Self {
        let radius = (-std::f32::consts::PI * width / RATE as f32).exp();
        Self {
            a1: 2.0 * radius * (TAU * frequency / RATE as f32).cos(),
            a2: -radius * radius,
            gain: 1.0 - radius,
            history: [0.0; 2],
        }
    }

    fn next(&mut self, input: f32) -> f32 {
        let output = self.gain * input + self.a1 * self.history[0] + self.a2 * self.history[1];
        self.history = [output, self.history[0]];
        output
    }
}

/// Linear attack and release, in seconds.
fn envelope(index: usize, length: usize, attack: f32, release: f32) -> f32 {
    let time = index as f32 / RATE as f32;
    let left = (length - index) as f32 / RATE as f32;
    (time / attack).min(left / release).min(1.0)
}

/// `length` samples of [`Sound::Tones`] from sample `from` of the script, so the sound follows the
/// stream clock wherever it plays.
fn tones(from: usize, length: usize) -> Vec<f32> {
    (from..from + length)
        .map(|index| {
            let time = index as f64 / RATE as f64;
            let second = time.floor();
            let within = time % 30.0;
            if (20.0..26.0).contains(&within) {
                let note = ((within - 20.0) * 2.0).floor();
                let step = (note * 5.0) % 12.0 - 5.0;
                let frequency = 440.0 * 2f64.powf(step / 12.0);
                return (0.5
                    * (TAU as f64 * frequency * time).sin()
                    * (std::f64::consts::PI * (within * 2.0).fract()).sin())
                    as f32;
            }
            let hash = ((second * 12.9898).sin().abs() * 43_758.545_3).fract();
            let frequency = 220.0 * 2f64.powf((25.0 * hash).floor() / 12.0);
            let envelope = (std::f64::consts::PI * (time - second)).sin();
            (0.4 * envelope
                * ((TAU as f64 * frequency * time).sin()
                    + 0.5 * (1.5 * TAU as f64 * frequency * time).sin())) as f32
        })
        .collect()
}

/// Sections of eight-beat bars, as verse, chorus, verse, chorus, bridge, chorus.
fn song(seed: u64, length: usize) -> Vec<f32> {
    let mut random = Random(seed ^ 0x50a9);
    let beat = (60.0 / random.range(96.0, 132.0) * RATE as f32) as usize;
    let root = random.range(196.0, 330.0);
    let scale = [0, 2, 4, 7, 9, 12, 14, 16, 19, 21];
    let mut sections: Vec<Vec<(usize, usize)>> = Vec::new();
    for _ in 0..3 {
        // Notes as (scale step, beats), filling 4 bars of 8 half beats.
        let mut notes = Vec::new();
        let mut filled = 0;
        while filled < 32 {
            let beats = [1, 1, 2, 2, 4][random.pick(5)].min(32 - filled);
            notes.push((random.pick(scale.len()), beats));
            filled += beats;
        }
        sections.push(notes);
    }
    let order = [0, 1, 0, 1, 2, 1];
    let bass: Vec<usize> = (0..4).map(|_| random.pick(5)).collect();
    let mut samples = vec![0.0; length];
    let half = beat / 2;
    let mut at = 0;
    'song: for section in order.iter().cycle() {
        for (bar, &(step, beats)) in sections[*section].iter().enumerate() {
            let end = (at + beats * half).min(length);
            let frequency = root * 2f32.powf(scale[step] as f32 / 12.0);
            tone(&mut samples[at..end], frequency, 0.09, 4);
            let low = root / 2.0 * 2f32.powf(scale[bass[bar % 4]] as f32 / 12.0);
            tone(&mut samples[at..end], low, 0.06, 2);
            at = end;
            if at >= length {
                break 'song;
            }
        }
    }
    let mut noise = Random(seed ^ 0xd2a1);
    for start in (0..length).step_by(half) {
        let kick = start % beat == 0;
        let end = (start + if kick { 800 } else { 200 }).min(length);
        let mut previous = 0.0;
        for (index, sample) in samples[start..end].iter_mut().enumerate() {
            let decay = 1.0 - index as f32 / (end - start) as f32;
            *sample += if kick {
                0.12 * decay * (TAU * 55.0 * index as f32 / RATE as f32).sin()
            } else {
                let value = noise.range(-1.0, 1.0);
                let high = value - previous;
                previous = value;
                0.03 * decay * high
            };
        }
    }
    samples
}

/// A note with `harmonics` partials that fade with their number, and a decaying envelope.
fn tone(samples: &mut [f32], frequency: f32, loudness: f32, harmonics: usize) {
    let length = samples.len();
    for (index, sample) in samples.iter_mut().enumerate() {
        let time = index as f32 / RATE as f32;
        let level = loudness * envelope(index, length, 0.01, 0.03) * (-1.5 * time).exp();
        let value: f32 = (1..=harmonics)
            .map(|harmonic| (TAU * harmonic as f32 * frequency * time).sin() / harmonic as f32)
            .sum();
        *sample += level * value;
    }
}

/// How a corpus file is encoded.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Encoding {
    pub(crate) codec: &'static str,
    pub(crate) bitrate: &'static str,
    /// Adds a small video stream of this height, which decoding must skip.
    pub(crate) video: Option<u32>,
}

/// What a live recording holds: AAC, as HLS serves it.
pub(crate) const RECORDING: Encoding = Encoding {
    codec: "aac",
    bitrate: "64k",
    video: None,
};
/// What a processed archive holds: Opus.
pub(crate) const VOD: Encoding = Encoding {
    codec: "libopus",
    bitrate: "96k",
    video: None,
};

/// Encodes `samples` into `path`, in stereo at 48 kHz. Tests that ask for the same encoding of the
/// same samples share one run of ffmpeg, and each gets a file of its own.
pub(crate) fn encode(ffmpeg: &Path, samples: &[f32], encoding: Encoding, path: &Path) {
    let mut command = Command::new(ffmpeg);
    command
        .args(["-v", "error", "-y", "-f", "f32le", "-ar"])
        .arg(RATE.to_string())
        .args(["-ac", "1", "-i", "pipe:0"]);
    if let Some(height) = encoding.video {
        let size = format!("color=c=gray:size={}x{height}:rate=2", height * 16 / 9);
        command.args(["-f", "lavfi", "-i", &size]);
        command.args(["-map", "0:a", "-map", "1:v", "-c:v", "mpeg4", "-shortest"]);
    }
    command
        .args([
            "-ac",
            "2",
            "-ar",
            "48000",
            "-c:a",
            encoding.codec,
            "-b:a",
            encoding.bitrate,
        ])
        .stdin(Stdio::piped());
    // Filled in place, which an unoptimized build does faster than it collects bytes.
    let mut input = vec![0; samples.len() * 4];
    for (bytes, sample) in input.as_chunks_mut().0.iter_mut().zip(samples) {
        *bytes = sample.clamp(-1.0, 1.0).to_le_bytes();
    }

    let program = fs::metadata(ffmpeg).expect("ffmpeg is bundled");
    let mut hasher = DefaultHasher::new();
    (ffmpeg, program.len(), program.modified().unwrap()).hash(&mut hasher);
    command.get_args().for_each(|arg| arg.hash(&mut hasher));
    input.hash(&mut hasher);
    // ffmpeg picks the container by the extension.
    let extension = path.extension().unwrap().display();
    let name = format!("{:016x}.{extension}", hasher.finish());
    let shared = cache::file(&name, |path| run(command.arg(path), input));
    // Written anew, because a copy would keep the time of the shared file.
    fs::write(path, fs::read(shared).unwrap()).unwrap();
}

/// Runs `command` with `input` as its standard input.
fn run(command: &mut Command, input: Vec<u8>) {
    let mut child = command.spawn().expect("ffmpeg starts");
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let writer = thread::spawn(move || stdin.write_all(&input));
    let status = child.wait().expect("ffmpeg runs");
    writer
        .join()
        .expect("the writer does not panic")
        .expect("ffmpeg reads its input");
    assert!(status.success(), "{command:?} failed");
}
