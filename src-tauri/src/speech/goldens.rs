//! Checks with the real model, which need its unpacked folder in `FERMATA_SPEECH_PACKAGE`.
//! `tools/speech/README.md` says how to run them.

use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use fermata_core::captions::file::Cue;
use fermata_core::import::Cancel;
use serde::Deserialize;
use serde_json::json;

use super::package::{Opened, spec};
use crate::asset;

fn path(variable: &str) -> PathBuf {
    std::env::var_os(variable)
        .unwrap_or_else(|| panic!("set {variable}"))
        .into()
}

fn open() -> Opened {
    let folder = path("FERMATA_SPEECH_PACKAGE");
    let manifest = spec().verify(&folder, &asset::pinned_key()).unwrap();
    manifest.check_runtime().unwrap();
    Opened::load(folder).unwrap()
}

fn text(cues: &[Cue]) -> String {
    cues.iter().map(|cue| cue.text.as_str()).collect()
}

fn bare(text: &str) -> String {
    text.split_whitespace().collect()
}

fn floats(path: &Path) -> Vec<f32> {
    let bytes = fs::read(path).unwrap();
    let (values, rest) = bytes.as_chunks::<4>();
    assert!(rest.is_empty());
    values.iter().copied().map(f32::from_le_bytes).collect()
}

/// The references are of Haas-ASR b4c7a4f, `OnnxTranscriber` on the CPU, verbatim.
#[test]
#[ignore = "needs FERMATA_SPEECH_PACKAGE"]
fn synthetic_sound_gives_the_labels_and_text_of_the_official_runner() {
    #[derive(Deserialize)]
    struct Expected {
        ids: Vec<usize>,
        ms: Vec<usize>,
        text: String,
    }
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/fermata-core/src/speech/fixtures");
    let opened = open();
    let mut recognizer = opened.recognizer().unwrap();
    for name in ["speech", "silence", "music"] {
        let wav = fs::read(fixtures.join(name).with_extension("wav")).unwrap();
        // Each fixture has a canonical 44-byte PCM16 WAV header.
        let samples: Vec<_> = (wav[44..].as_chunks::<2>().0.iter())
            .map(|&bytes| f32::from(i16::from_le_bytes(bytes)) / 32768.0)
            .collect();
        let expected = fs::read(fixtures.join(name).with_extension("json")).unwrap();
        let expected: Expected = serde_json::from_slice(&expected).unwrap();
        let mel = floats(&fixtures.join(name).with_extension("f32"));
        let tokens = recognizer.decode(&mel, &Cancel::default()).unwrap();
        let (ids, ms): (Vec<_>, Vec<_>) = tokens.iter().map(|token| (token.id, token.ms)).unzip();
        assert_eq!((ids, ms), (expected.ids, expected.ms), "{name}");
        let cues = recognizer.recognize(&samples, &Cancel::default()).unwrap();
        assert_eq!(text(&cues), expected.text, "{name}");
        if name == "speech" {
            assert_eq!((cues.len(), cues[0].start), (1, 0.4));
        }
    }
}

/// `FERMATA_SPEECH_REFERENCE` holds `index.json`, with the key, text and labels of each chunk, and
/// the log-mel that the official runner made of it in `mel/<key>.mel`.
#[test]
#[ignore = "needs FERMATA_SPEECH_PACKAGE and FERMATA_SPEECH_REFERENCE"]
fn log_mel_decodes_to_the_text_of_the_official_runner() {
    #[derive(Deserialize)]
    struct Index {
        chunks: Vec<Chunk>,
    }
    #[derive(Deserialize)]
    struct Chunk {
        key: String,
        samples: usize,
        text: String,
        ids: Vec<usize>,
    }
    let folder = path("FERMATA_SPEECH_REFERENCE");
    let index = fs::read(folder.join("index.json")).unwrap();
    let index: Index = serde_json::from_slice(&index).unwrap();
    let opened = open();
    let mut recognizer = opened.recognizer().unwrap();
    let (mut texts, mut labels) = (0, 0);
    for chunk in &index.chunks {
        let mel = floats(&folder.join("mel").join(format!("{}.mel", chunk.key)));
        let tokens = recognizer.decode(&mel, &Cancel::default()).unwrap();
        let cues = recognizer.cues(&tokens, chunk.samples);
        texts += usize::from(bare(&text(&cues)) == bare(&chunk.text));
        labels += usize::from(
            tokens
                .iter()
                .map(|token| token.id)
                .eq(chunk.ids.iter().copied()),
        );
    }
    let count = index.chunks.len();
    eprintln!("equal texts {texts} of {count}, equal labels {labels} of {count}");
    assert!(count > 0);
    assert_eq!(texts, count);
}

/// Writes the text of each `<key>.f32` in `FERMATA_SPEECH_CHUNKS`, which holds 16 kHz mono
/// samples, as a line of JSON to `FERMATA_SPEECH_OUTPUT`, for a scorer to read.
#[test]
#[ignore = "needs FERMATA_SPEECH_PACKAGE, FERMATA_SPEECH_CHUNKS and FERMATA_SPEECH_OUTPUT"]
fn recognized_texts_are_written_for_a_scorer() {
    let (chunks, output) = (path("FERMATA_SPEECH_CHUNKS"), path("FERMATA_SPEECH_OUTPUT"));
    let mut files: Vec<_> = (fs::read_dir(chunks).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|file| file.extension().is_some_and(|extension| extension == "f32"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let opened = open();
    let mut recognizer = opened.recognizer().unwrap();
    let mut lines = String::new();
    for file in &files {
        let cues = (recognizer.recognize(&floats(file), &Cancel::default())).unwrap();
        let key = file.file_stem().unwrap().to_str().unwrap();
        writeln!(lines, "{}", json!({"file": key, "text": text(&cues)})).unwrap();
    }
    fs::write(output, lines).unwrap();
    eprintln!("{} chunks", files.len());
}
