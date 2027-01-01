use super::*;
use crate::test_media;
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

/// Noise with one quietest point near each cut, at 0.5 s after each 26 s.
fn noise(seconds: u32, output: &str, target: &Path) {
    let dips = "volume='min(1,0.01+2*abs(mod(t,26)-0.5))':eval=frame";
    let source = format!("anoisesrc=d={seconds}:a=0.3:seed=7:r=48000,{dips}");
    test_media::run(&format!("-f lavfi -i {source} {output}"), target);
}

fn milliseconds(a: f64, b: f64) -> f64 {
    (a - b).abs() * 1000.0
}

/// A block decoded twice has the same samples, and a cut that two blocks share, or that a full
/// decode gives, is the same quiet point.
fn blocks_agree(file: &Path) {
    let (tools, length) = (crate::test_tools(), test_media::duration(file));
    let decode = |index| decode_block(&tools, file, length, index, || false).unwrap();
    let mut all = Vec::new();
    let ffmpeg = test_media::ffmpeg();
    let keep = |samples: &[f32]| {
        all.extend_from_slice(samples);
        Ok(())
    };
    pcm::stream(&ffmpeg, file, RATE, pcm::Format::F32, || false, keep).unwrap();

    let count = count(length);
    let mut before: Option<f64> = None;
    for index in 0..=block(count - 1) {
        let (found, again) = (decode(index), decode(index));
        let full = Block::cut(index, length, |seconds| {
            let at = |second: f64| ((second * RATE as f64) as usize).min(all.len());
            Ok::<_, Error>(all[at(seconds.start)..at(seconds.end)].to_vec())
        })
        .unwrap();
        for chunk in (0..count).filter(|chunk| block(*chunk) == index) {
            let (start, samples) = found.chunk(chunk).unwrap();
            assert_eq!(again.chunk(chunk), Some((start, samples)));
            let (expected, _) = full.chunk(chunk).unwrap();
            let name = file.display();
            assert!(
                milliseconds(start, expected) <= 150.0,
                "{name} {chunk}: {start} is not {expected}"
            );
            assert!(
                before.is_none_or(|end| milliseconds(start, end) <= 150.0),
                "{name} {chunk}: {start} is not {before:?}"
            );
            before = Some(start + samples.len() as f64 / RATE as f64);
        }
    }
    assert!(milliseconds(before.unwrap(), length) < 1.0);
}

#[test]
fn blocks_of_opus_in_matroska_agree() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sound.mka");
    noise(215, "-c:a libopus -b:a 64k", &file);
    blocks_agree(&file);
}

#[test]
fn blocks_of_aac_in_mp4_agree() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sound.mp4");
    noise(215, "-c:a aac -b:a 96k", &file);
    blocks_agree(&file);
}

#[test]
fn blocks_of_aac_remuxed_from_a_transport_stream_agree() {
    let dir = tempfile::tempdir().unwrap();
    let [stream, remuxed] = ["sound.ts", "remuxed.mkv"].map(|name| dir.path().join(name));
    noise(215, "-c:a aac -b:a 96k", &stream);
    let source = stream.to_str().unwrap();
    test_media::run(&format!("-i {source} -c copy"), &remuxed);
    blocks_agree(&remuxed);
}

#[test]
fn blocks_of_sound_that_starts_late_agree() {
    let dir = tempfile::tempdir().unwrap();
    let [sound, late] = ["sound.mka", "late.mkv"].map(|name| dir.path().join(name));
    noise(209, "-c:a libopus -b:a 64k", &sound);
    let sound = sound.to_str().unwrap();
    let video = "-f lavfi -i color=size=16x16:rate=1:duration=215";
    test_media::run(
        &format!("{video} -itsoffset 1.2 -i {sound} -map 0:v -map 1:a -c:v mpeg4 -c:a copy"),
        &late,
    );
    blocks_agree(&late);
    let tools = crate::test_tools();
    let block = decode_block(&tools, &late, 215.0, 0, || false).unwrap();
    let (start, samples) = block.chunk(0).unwrap();
    assert_eq!(start, 0.0);
    assert!(samples[..RATE].iter().all(|&sample| sample == 0.0));
    assert!(milliseconds(block.chunk(1).unwrap().0, 27.7) <= 150.0);
}

#[test]
fn a_block_that_is_no_longer_wanted_stops_decoding() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sound.mka");
    test_media::sound(&file, 0);
    let tools = crate::test_tools();
    let stopped = decode_block(&tools, &file, 4.0, 0, || true);
    assert_eq!(stopped.err(), Some(Error::Cancelled));
    let missing = decode_block(&tools, &dir.path().join("none.mka"), 4.0, 0, || false);
    assert_eq!(missing.err(), Some(Error::Decode));
}
