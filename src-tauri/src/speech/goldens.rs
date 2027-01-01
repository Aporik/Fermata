//! Checks with the real model, which need its unpacked folder in `FERMATA_SPEECH_PACKAGE`.
//! `tools/speech/README.md` says how to run them.

use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use fermata_core::MediaKind;
use fermata_core::archive::{Archive, Channel as Maker, Item, Origin};
use fermata_core::captions::file::Cue;
use fermata_core::diagnostics::{Event, RecognitionOutcome};
use fermata_core::import::{Cancel, MediaTool};
use fermata_core::music::On;
use fermata_core::speech::{RATE, block, count, decode_block};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::ipc::{Channel, InvokeResponseBody};

use super::commands::WantedRecognition;
use super::package::tests::install;
use super::package::{Opened, spec};
use super::recognizer::{Others, Parts, Recognizer, on_file};
use crate::asset;
use crate::media::captions::caption_track;
use crate::media::{Library, lock};
use crate::tools::bundled_folder;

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

/// `FERMATA_SPEECH_SPANS` is a JSON list of `set`, `file`, and the seconds `from` and `to` of it.
/// Writes what the product makes of each chunk that overlaps a stretch into
/// `FERMATA_SPEECH_OUTPUT`: `<set>/chunks.json` with where it lies, and `timed.jsonl` with its text,
/// labels and cues.
#[test]
#[ignore = "needs FERMATA_SPEECH_PACKAGE, FERMATA_SPEECH_SPANS and FERMATA_SPEECH_OUTPUT"]
fn stretches_of_files_are_recognized_as_the_product_does() {
    #[derive(Deserialize)]
    struct Stretch {
        set: String,
        file: PathBuf,
        from: f64,
        to: f64,
    }
    let output = path("FERMATA_SPEECH_OUTPUT");
    let stretches: Vec<Stretch> =
        serde_json::from_slice(&fs::read(path("FERMATA_SPEECH_SPANS")).unwrap()).unwrap();
    assert!(!stretches.is_empty());
    let tools = bundled_folder();
    let prober = MediaTool::in_folder(&tools).unwrap();
    let opened = open();
    let mut recognizer = opened.recognizer().unwrap();
    let mut lines = String::new();
    for Stretch {
        set,
        file,
        from,
        to,
    } in stretches
    {
        let length = prober.facts(&file).unwrap().length.unwrap();
        // A cut lies within 2 s of its grid point, so these hold every chunk that overlaps.
        let chunks = (0..count(length)).filter(|&chunk| {
            let start = f64::from(chunk * 26);
            start + 28.0 > from && start - 2.0 < to
        });
        let mut held = None;
        let mut placed = Vec::new();
        for chunk in chunks {
            let index = block(chunk);
            if held.as_ref().is_none_or(|(kept, _)| *kept != index) {
                let block = decode_block(&tools, &file, length, index, || false).unwrap();
                held = Some((index, block));
            }
            let (_, block) = held.as_ref().unwrap();
            let (start, audio) = block.chunk(chunk).unwrap();
            let end = start + audio.len() as f64 / RATE as f64;
            if end <= from || start >= to {
                continue;
            }
            let tokens = recognizer.labels(audio, &Cancel::default()).unwrap();
            let cues = on_file(start, recognizer.cues(&tokens, audio.len()));
            let bumps = tokens.chunk_by(|a, b| a.ms == b.ms);
            let name = format!("{set}/{chunk:04}");
            let line = json!({
                "file": name,
                "text": text(&cues),
                "ids": tokens.iter().map(|token| token.id).collect::<Vec<_>>(),
                "frames": tokens.iter().map(|token| token.ms / 80).collect::<Vec<_>>(),
                "bumps": bumps.filter(|frame| frame.len() == 10).count(),
                "cues": cues,
            });
            writeln!(lines, "{line}").unwrap();
            placed.push(json!({"k": chunk, "file": name, "start": start, "end": end}));
        }
        let folder = output.join(&set);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("chunks.json"), json!(placed).to_string()).unwrap();
    }
    fs::write(output.join("timed.jsonl"), lines).unwrap();
}

/// Captions the file `FERMATA_SPEECH_MEDIA` from each second of `FERMATA_SPEECH_STARTS`, which
/// commas part, each time in a fresh Workspace. Writes the rows of each run, by chunk, to
/// `rows-<start>.jsonl` in `FERMATA_SPEECH_OUTPUT`, and the cues that the player shows of them to
/// `shown-<start>.jsonl`.
#[test]
#[ignore = "needs FERMATA_SPEECH_PACKAGE, _MEDIA, _STARTS and _OUTPUT"]
fn the_rows_are_the_same_wherever_the_work_starts() {
    let media = path("FERMATA_SPEECH_MEDIA");
    let output = path("FERMATA_SPEECH_OUTPUT");
    let starts = std::env::var("FERMATA_SPEECH_STARTS").expect("set FERMATA_SPEECH_STARTS");
    fs::create_dir_all(&output).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let runs: Vec<_> = (starts.split(','))
        .map(|start| {
            let folder = dir.path().join(start);
            let (rows, shown) = caption(&media, start.parse().unwrap(), &folder);
            fs::write(output.join(format!("rows-{start}.jsonl")), &rows).unwrap();
            fs::write(output.join(format!("shown-{start}.jsonl")), shown).unwrap();
            (start, rows)
        })
        .collect();
    for (start, rows) in &runs[1..] {
        assert!(*rows == runs[0].1, "the rows from {start} differ");
    }
    eprintln!(
        "{} equal runs of {} chunks",
        runs.len(),
        runs[0].1.lines().count()
    );
}

/// The rows that the worker saves of `media`, asked for at second `start`, and the cues that the
/// player shows of them, as lines of JSON.
fn caption(media: &Path, start: f64, folder: &Path) -> (String, String) {
    fs::create_dir(folder).unwrap();
    let archive = Archive::create(folder.join("archive")).unwrap();
    let library = Library::new(archive, &folder.join("workspaces")).unwrap();
    let item = Item::new("Talk", None);
    {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let maker = Maker::new("Fixture", vec![]);
        let _ = archive.create_channel(&maker, &mut workspace).unwrap();
        let staged = (archive.stage_media(MediaKind::Audio, Origin::Import)).unwrap();
        fs::copy(media, staged.path()).unwrap();
        let _ = archive
            .create_item(maker.id(), &item, Some(&staged), &[], &mut workspace)
            .unwrap();
    }
    // The installed package is a small fake, and the model comes from the unpacked folder.
    let speech = Arc::new(install(&folder.join("speech")));
    let parts = Parts {
        load: Box::new(|_| Ok(Box::new(open().recognizer()?))),
        ..Parts::real()
    };
    let others = Others {
        writing: Box::new(|| false),
        translating: Box::new(|| false),
        recording: Box::new(|_| false),
    };
    let recognizer = Recognizer::with(speech, parts, others);
    let states: Arc<Mutex<Vec<Value>>> = Arc::default();
    let heard = states.clone();
    recognizer.listen(Channel::new(move |body| {
        if let InvokeResponseBody::Json(body) = body {
            let event: Value = serde_json::from_str(&body).unwrap();
            lock(&heard).extend(event.get("state").cloned());
        }
        Ok(())
    }));
    recognizer.ask(&library, item.id()).unwrap();
    recognizer.want(Some(WantedRecognition {
        item: item.id(),
        alone: None,
        at: start,
    }));
    let stop = Cancel::default();
    let events = thread::scope(|scope| {
        let thread =
            scope.spawn(|| crate::diagnostics::capture(|| recognizer.run(&library, &stop)));
        while !thread.is_finished() && !ended(&lock(&states)) {
            thread::park_timeout(std::time::Duration::from_millis(50));
        }
        stop.cancel();
        thread.join().unwrap()
    });
    let [Event::Recognition(round)] = &*events else {
        panic!("{events:?}");
    };
    eprintln!("{}", serde_json::to_string(round).unwrap());
    assert_eq!(round.outcome, RecognitionOutcome::Done);
    let id = lock(&library.archive).id();
    let database = folder.join(format!("workspaces/{id}.sqlite"));
    let database = rusqlite::Connection::open(database).unwrap();
    let mut rows = database
        .prepare("SELECT chunk, cues FROM recognized_captions ORDER BY chunk")
        .unwrap();
    let rows = rows.query_map([], |row| {
        let (chunk, cues): (u32, String) = (row.get(0)?, row.get(1)?);
        Ok(format!("{{\"chunk\":{chunk},\"cues\":{cues}}}\n"))
    });
    let rows: String = rows.unwrap().map(Result::unwrap).collect();
    assert_eq!(rows.lines().count() as u32, round.chunks);
    let track = caption_track(&library, item.id(), On::Item, None, None).unwrap();
    let shown = (track.cues.iter())
        .map(|cue| serde_json::to_string(cue).unwrap() + "\n")
        .collect();
    (rows, shown)
}

/// Whether the work rested or failed after it began.
fn ended(states: &[Value]) -> bool {
    let is = |state: &Value, name: &str| state["state"] == name;
    states.len() > 1
        && (states.last()).is_some_and(|state| is(state, "idle") || is(state, "failed"))
}
