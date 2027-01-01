use super::*;
use std::fs;

struct Decoder<F>(F);

impl<F: FnMut(Option<usize>) -> (usize, usize)> Model for Decoder<F> {
    fn encode(&mut self, _: &[f32]) -> Result<Vec<Frame>, Error> {
        unreachable!()
    }
    fn predict(&mut self, _: &Frame, label: Option<usize>) -> Result<(usize, usize), Error> {
        Ok(self.0(label))
    }
}

#[test]
fn blanks_reuse_the_projection_and_zero_duration_cannot_run_forever() {
    let mut calls = [
        (Some(BLANK), BLANK, 0),
        (None, 1, 2),
        (Some(1), BLANK, 1),
        (None, 2, 4),
    ]
    .into_iter();
    let mut model = Decoder(|label| {
        let (expected, id, duration) = calls.next().unwrap();
        assert_eq!(label, expected);
        (id, duration)
    });
    let frames = [[0.0; 640]; 5];
    let cancel = Cancel::default();
    assert_eq!(
        greedy(&mut model, &frames, &cancel).unwrap(),
        [Token { id: 1, ms: 80 }, Token { id: 2, ms: 320 }]
    );
}

#[test]
fn a_frame_gives_way_after_ten_labels_and_the_last_one_stays_the_input() {
    let mut labels = Vec::new();
    let mut model = Decoder(|label| {
        labels.push(label);
        match labels.len() {
            n @ 1..=10 => (n, 0),
            11 => (11, 2),
            _ => (BLANK, 1),
        }
    });
    let tokens = greedy(&mut model, &[[0.0; 640]; 4], &Cancel::default()).unwrap();
    let expected: Vec<_> = (1..=11)
        .map(|id| Token {
            id,
            ms: if id == 11 { 80 } else { 0 },
        })
        .collect();
    assert_eq!(tokens, expected);
    assert_eq!(labels[9..], [Some(9), Some(10), Some(11)]);

    // A decoder that never advances still ends, with ten labels for each frame.
    let mut stuck = Decoder(|_| (1, 0));
    let tokens = greedy(&mut stuck, &[[0.0; 640]; 5], &Cancel::default()).unwrap();
    assert_eq!(tokens.len(), 5 * MAX_SYMBOLS);
}

#[test]
fn cancellation_between_two_predictions_discards_the_chunk() {
    let cancel = Cancel::default();
    let mut count = 0;
    let mut model = Decoder(|_| {
        count += 1;
        if count == 3 {
            cancel.cancel();
        }
        (1, 0)
    });
    assert_eq!(
        greedy(&mut model, &[[0.0; 640]; 10], &cancel),
        Err(Error::Cancelled)
    );
    assert_eq!(count, 3);
}

/// The references are the log-mel of Haas-ASR b4c7a4f. Speech is Open JTalk synthesis. Music is a
/// decaying C major chord with noise.
#[test]
#[ignore = "needs FERMATA_SPEECH_PACKAGE, the folder of the unpacked speech model"]
fn log_mel_matches_the_official_runner() {
    let package = std::env::var_os("FERMATA_SPEECH_PACKAGE").unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/speech/fixtures");
    let mut mel = Mel::load(Path::new(&package)).unwrap();
    for name in ["speech", "silence", "music"] {
        let wav = fs::read(fixtures.join(name).with_extension("wav")).unwrap();
        // Each fixture has a canonical 44-byte PCM16 WAV header.
        let samples: Vec<_> = (wav[44..].as_chunks::<2>().0.iter())
            .map(|&bytes| f32::from(i16::from_le_bytes(bytes)) / 32768.0)
            .collect();
        let features = mel.features(&samples, &Cancel::default()).unwrap();
        let reference = fs::read(fixtures.join(name).with_extension("f32")).unwrap();
        let reference = reference.as_chunks::<4>().0;
        assert_eq!(features.len(), reference.len());
        for (value, &bytes) in features.iter().zip(reference) {
            assert!((value - f32::from_le_bytes(bytes)).abs() <= 1e-3, "{name}");
        }
    }
}
