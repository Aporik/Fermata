//! Runs both summary passes on a local caption file with the real runtime and model:
//!
//! ```text
//! FERMATA_SUMMARY_CAPTIONS=<caption file> FERMATA_SUMMARY_MODEL=<model.gguf> \
//!   node tools/dev/run.mjs cargo test -p fermata language::harness -- --ignored --nocapture
//! ```
//!
//! Set `FERMATA_SUMMARY_DEVICE=cpu` to skip Vulkan. It reads both files and writes nothing. The output
//! holds generated text and row numbers, so keep it out of commits, issues and logs.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fermata_core::archive::summary::{Passage, Row, RowId, Snapshot, Source};
use fermata_core::archive::{Attachment, AttachmentKind};
use fermata_core::import::Cancel;
use fermata_core::language::{Model, Request};
use fermata_core::summaries::{self, Progress, Rejections};
use fermata_core::transcripts::captions;
use serde_json::Value;

use super::{Device, Result, Runtime, Session};

fn path(variable: &str) -> PathBuf {
    let path = std::env::var_os(variable).unwrap_or_else(|| panic!("set {variable}"));
    std::path::absolute(path).unwrap()
}

fn snapshot(file: &Path) -> Snapshot {
    let name = file.file_name().unwrap().to_str().unwrap().to_owned();
    let bytes = std::fs::read(file).unwrap();
    let kind = if name.starts_with("automatic_captions") {
        AttachmentKind::AutomaticCaptions("ja".into())
    } else {
        AttachmentKind::Subtitles(Some("ja".into()))
    };
    let attachment = Attachment {
        file: name.clone(),
        kind,
        chat: None,
    };
    let cues = captions::cues(&attachment, &bytes).expect("a caption file Fermata reads");
    // Assume every cue plays, as one passage. The app also splits at gaps and skipped singing.
    let rows = (cues.into_iter().enumerate())
        .filter(|(_, cue)| !cue.text.trim().is_empty())
        .map(|(at, cue)| Row {
            id: RowId::Cue(NonZeroUsize::new(at + 1).unwrap()),
            start: cue.start,
            end: cue.end,
            text: cue.text,
        })
        .collect();
    let input = "00000000-0000-0000-0000-000000000001".parse().unwrap();
    Snapshot {
        item: "00000000-0000-0000-0000-000000000002".parse().unwrap(),
        input,
        source: Source::Caption {
            name,
            // Generation never reads it.
            sha256: "0".repeat(64),
        },
        songs: vec![],
        skipped: vec![],
        passages: vec![Passage {
            version: input,
            rows,
        }],
    }
}

/// Counts how many rows each extraction proposal asked for, by attempt.
struct Recorder<'a, M> {
    model: &'a mut M,
    spans: BTreeMap<(&'static str, i64), usize>,
}

impl<M: Model> Model for Recorder<'_, M> {
    fn tokens(&mut self, prompt: &str) -> Result<usize> {
        self.model.tokens(prompt)
    }

    fn generate(&mut self, request: &Request<'_>) -> Result<Value> {
        let reply = self.model.generate(request)?;
        let extraction = request.json_schema["items"]["properties"]["first"].is_object();
        if extraction && let Some(values) = reply.as_array() {
            let attempt = if request.prompt.contains("Retry") {
                "retry"
            } else {
                "first"
            };
            for value in values {
                let rows = match (value["first"].as_i64(), value["last"].as_i64()) {
                    (Some(first), Some(last)) => last - first + 1,
                    _ => 0,
                };
                *self.spans.entry((attempt, rows)).or_default() += 1;
            }
        }
        Ok(reply)
    }
}

#[test]
#[ignore = "needs a local caption file and model"]
fn summarize_a_local_caption_file() {
    let snapshot = snapshot(&path("FERMATA_SUMMARY_CAPTIONS"));
    let model = path("FERMATA_SUMMARY_MODEL");
    let rows = &snapshot.passages[0].rows;
    let seconds: f64 = rows.iter().map(|row| row.end - row.start).sum();
    let letters: usize = rows.iter().map(|row| row.text.chars().count()).sum();
    println!(
        "prompt v{}, {} rows, {:.1} s and {:.1} letters per row",
        summaries::PROMPT_VERSION,
        rows.len(),
        seconds / rows.len() as f64,
        letters as f64 / rows.len() as f64,
    );
    let runtime = Runtime::bundled().unwrap();
    let cancel = Cancel::default();
    let device = match std::env::var("FERMATA_SUMMARY_DEVICE").as_deref() {
        Ok("cpu") => Device::Cpu,
        _ => runtime.device(&cancel).unwrap(),
    };
    let start = Instant::now();
    let server = (runtime.start(&model, summaries::CONTEXT_TOKENS, &cancel, device)).unwrap();
    let mut session = Session {
        server,
        context: summaries::CONTEXT_TOKENS,
    };
    session.verify().unwrap();
    println!("{device:?} loaded in {:.0?}", start.elapsed());
    let mut recorder = Recorder {
        model: &mut session,
        spans: BTreeMap::new(),
    };
    let (mut chunks, mut accepted) = (0, 0);
    let mut total = Rejections::default();
    let complete = summaries::generate_with_progress(&snapshot, &mut recorder, |progress| {
        if let Progress::Chunk {
            accepted: chunk_accepted,
            rejections,
        } = progress
        {
            chunks += 1;
            accepted += chunk_accepted;
            total += rejections;
            println!("chunk {chunks}: accepted {chunk_accepted}, {rejections:?}");
        }
    });
    println!(
        "chunks {chunks}, accepted {accepted}, rejected {}",
        total.total()
    );
    println!("{total:?}");
    println!("rows per proposal (attempt, rows): {:?}", recorder.spans);
    println!("{device:?} done in {:.0?}", start.elapsed());
    for claim in complete.unwrap().claims() {
        let ids: Vec<_> = claim.evidence.rows.iter().map(|row| row.id).collect();
        println!(
            "{:>8.1}-{:<8.1} {ids:?} {}",
            claim.evidence.start, claim.evidence.end, claim.text
        );
        for row in &claim.evidence.rows {
            println!("{:>20} {}", "", row.text.replace('\n', " "));
        }
    }
}
