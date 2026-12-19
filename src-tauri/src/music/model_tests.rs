use std::f64::consts::TAU;
use std::path::Path;

use fermata_core::import::Cancel;
use fermata_core::music::detection::analyze;

use super::Detector;

// A synthetic voiced source with changing pitch, vowel resonances and optional backing.
// Speech uses short bursts at irregular intervals instead of held notes.
fn synth(path: &Path, speech: bool, backing: bool) {
    let mut phase = 0.0;
    let mut wav = Vec::new();
    let samples = 16000_u32 * 43;
    wav.extend(b"RIFF");
    wav.extend((36 + samples * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for value in [16, 65537, 16000, 32000, 1048578] {
        wav.extend(u32::to_le_bytes(value))
    }
    wav.extend(b"data");
    wav.extend((samples * 2).to_le_bytes());
    for i in 0..samples {
        let t = f64::from(i) / 16000.0;
        let note = (t * 2.0) as usize;
        let beat = t * 2.0 - note as f64;
        let pitch = [261.63, 293.66, 329.63, 392.0, 440.0, 392.0, 329.63, 293.66][note % 8];
        let hz = if speech {
            170.0 + 33.0 * (17.1 * t).sin() + 15.0 * (5.7 * t).cos()
        } else {
            pitch * (1.0 + 0.017 * (TAU * 5.4 * t).sin())
        };
        phase += hz * TAU / 16000.0;
        let mut sample = 0.0;
        for h in 1..=12 {
            let harmonic = f64::from(h);
            let frequency = harmonic * hz;
            let formant = |center: f64| (-((frequency - center) / 180.0).powi(2)).exp();
            let gain = 1.0
                + 3.0 * formant(if note.is_multiple_of(2) { 740.0 } else { 490.0 })
                + 2.0 * formant(1350.0);
            sample += (phase * harmonic).sin() * gain / harmonic;
        }
        sample *= if speech {
            (t * 18.0).sin().max(0.0) * (t * 3.4).sin().abs()
        } else {
            (beat * 30.0).min(1.0) * ((1.0 - beat) * 20.0).min(1.0)
        };
        if backing {
            for ratio in [0.5, 0.75, 1.25] {
                sample += 0.35 * (TAU * pitch * t * ratio).sin() * (-2.0 * beat).exp()
            }
        }
        wav.extend(((sample * 5000.0) as i16).to_le_bytes());
    }
    std::fs::write(path, wav).unwrap();
}
#[test]
fn synthetic_voiced_audio() {
    let Some(folder) = std::env::var_os("FERMATA_DETECTOR_MODELS") else {
        return;
    };
    let mut detector = Detector::load(Path::new(&folder)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("input.wav");
    for (speech, backing) in [(false, false), (false, true), (true, true)] {
        synth(&file, speech, backing);
        let result = analyze(
            &crate::tools::bundled_folder(),
            &file,
            &mut detector,
            &Cancel::default(),
            |_| {},
            &mut Default::default(),
            || false,
        )
        .unwrap();
        eprintln!("speech {speech}, backing {backing}: {result:?}");
        assert_eq!(result.duration, 43.0);
        if speech {
            assert!(result.spans.is_empty());
        } else {
            assert_eq!(result.spans.len(), 1);
            assert_eq!((result.spans[0].start, result.spans[0].end), (0.0, 43.0));
        }
    }
}
