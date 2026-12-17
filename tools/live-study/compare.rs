//! Compares saved versions of a live study broadcast with its recording by sound, with the
//! promotion comparator. Run it through `node tools/dev/run.mjs`, which sets `FERMATA_TOOLS`.
//!
//! `<request.json>` holds `{"parts": [{"path", "map": [Span]}], "candidates": {"<name>": path}}`.
//! Prints `{"<name>": Comparison}` as JSON.

use std::collections::BTreeMap;
use std::env::{self, args};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fermata_core::archive::Span;
use fermata_core::promotion::{Comparator, Comparison, Part};
use serde::Deserialize;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Request {
    parts: Vec<RequestPart>,
    candidates: BTreeMap<String, PathBuf>,
}

#[derive(Deserialize)]
struct RequestPart {
    path: PathBuf,
    map: Vec<Span>,
}

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    let [request] = &args[..] else {
        return Err("usage: live-study-compare <request.json>".into());
    };
    let request: Request = serde_json::from_slice(&fs::read(request)?)?;
    let tools = PathBuf::from(
        env::var_os("FERMATA_TOOLS")
            .ok_or("run through `node tools/dev/run.mjs`, which sets FERMATA_TOOLS")?,
    );
    let comparator = Comparator::in_folder(&tools).ok_or("the bundled ffmpeg is missing")?;
    let parts: Vec<Part> = request
        .parts
        .iter()
        .map(|part| Part {
            path: &part.path,
            map: &part.map,
        })
        .collect();
    let cancel = AtomicBool::new(false);
    let results: BTreeMap<&str, Comparison> = request
        .candidates
        .iter()
        .map(|(name, path)| {
            eprintln!("comparing {name}");
            (
                name.as_str(),
                comparator.compare(&parts, Path::new(path), &cancel),
            )
        })
        .collect();
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}
