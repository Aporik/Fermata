use super::Opened;
use fermata_core::import::Cancel;
use std::{fs, path::Path};

#[derive(serde::Deserialize)]
struct Expected {
    ids: Vec<usize>,
    ms: Vec<usize>,
    text: String,
}

// Haas-ASR b4c7a4f, OnnxTranscriber (CPU, 4 threads, ONNX decoder, verbatim).
// Speech is Open JTalk synthesis. Music is a decaying C major chord with noise.
pub(super) fn verify(opened: &Opened) {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/fermata-core/src/speech/fixtures");
    let tools = std::env::var_os("FERMATA_TOOLS").unwrap();
    let cancel = Cancel::default();
    let version = "00000000-0000-4000-8000-000000000001".parse().unwrap();
    let mut recognizer = opened.recognizer().unwrap();
    for name in ["speech", "silence", "music"] {
        let file = folder.join(format!("{name}.wav"));
        let wav = fs::read(&file).unwrap();
        // All three fixtures have a canonical 44-byte PCM16 WAV header.
        let samples: Vec<_> = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0)
            .collect();
        let mel = recognizer.features(&samples, &cancel).unwrap();
        let reference = fs::read(file.with_extension("f32")).unwrap();
        assert_eq!(mel.len() * 4, reference.len());
        let mut error = 0.0_f32;
        for (value, &bytes) in mel.iter().zip(reference.as_chunks::<4>().0) {
            let delta = (value - f32::from_le_bytes(bytes)).abs();
            assert!(delta.is_finite());
            error = error.max(delta);
        }
        eprintln!("{name} max feature error {error:e}");
        assert!(error <= 1e-3);
        let expected: Expected =
            serde_json::from_slice(&fs::read(file.with_extension("json")).unwrap()).unwrap();
        let tokens = recognizer.decode(&mel, &cancel).unwrap();
        assert_eq!(
            tokens.iter().map(|t| t.id).collect::<Vec<_>>(),
            expected.ids
        );
        assert_eq!(tokens.iter().map(|t| t.ms).collect::<Vec<_>>(), expected.ms);

        let rows = recognizer
            .transcribe(Path::new(&tools), &file, version, &[], &cancel, |_, _| {})
            .unwrap();
        assert_eq!(
            rows.iter().map(|row| row.text.as_str()).collect::<String>(),
            expected.text
        );
        if name == "speech" {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].span().start(), 0.4);
            assert_eq!(rows[0].span().end(), 1.52);
            assert_eq!(rows[0].span().version(), Some(version));
        } else {
            assert!(rows.is_empty());
        }
    }
}
