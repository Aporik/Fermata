//! The speech model, downloaded on first demand.
pub(crate) mod commands;
#[cfg(test)]
mod goldens;
pub(crate) mod jobs;
mod model;
#[cfg(test)]
mod tests;
pub(crate) mod transcript;

use crate::asset::{
    self, Result,
    demand::{Fetch, OnDemand, check_space, exclusive},
    package::{Manifest, Spec, Transfer},
    runtime,
};
use fermata_core::diagnostics::MusicAsset;
use ort::{environment::Environment, session::Session};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

const FILES: &[&str] = &[
    "onnxruntime.dll",
    "encoder.onnx",
    "encoder_weights.bin",
    "decoder_step.onnx",
    "decoder_joint.onnx",
    "tokenizer.json",
    "vocab.json",
    "mel_filterbank.f32",
    "mel_window.f32",
    "config.json",
    "Haas-LICENSE",
    "Haas-NOTICE.txt",
    "onnxruntime-LICENSE",
    "onnxruntime-ThirdPartyNotices.txt",
];

static SPEECH: Spec = spec();

const fn spec() -> Spec {
    Spec {
        kind: "speech",
        asset: MusicAsset::Speech,
        first_version: 1,
        files: FILES,
        limit: 900_000_000,
        member_limit: 800_000_000,
        check_space,
        readers: Mutex::new(()),
    }
}

#[derive(serde::Deserialize)]
struct Config {
    model: String,
    format: u32,
    precision: String,
    language: String,
    timestamp_lag: f64,
}

fn config(path: &Path, manifest: &Manifest) -> Result<Config> {
    let config: Config = serde_json::from_reader(File::open(path.join("config.json"))?)?;
    if config.format != 1
        || config.language != "ja"
        || config.model.trim().is_empty()
        || manifest.model.as_ref() != Some(&config.model)
        || !(0.0..=30.0).contains(&config.timestamp_lag)
        || (manifest.version == 1
            && (config.model != "Haas-ja-v1.5"
                || config.precision != "int8"
                || config.timestamp_lag != 0.24))
    {
        return Err("unsupported speech config".into());
    }
    Ok(config)
}

fn validate(path: &Path, manifest: &Manifest) -> Result<File> {
    manifest.check_runtime()?;
    config(path, manifest)?;
    let env = runtime::environment(path)?;
    for graph in ["encoder.onnx", "decoder_step.onnx", "decoder_joint.onnx"] {
        Session::builder(&env)?.commit_from_file(path.join(graph))?;
    }
    exclusive(path.parent().expect("package under speech folder"))
}

pub(crate) struct Opened {
    pub path: PathBuf,
    pub version: u32,
    pub model: String,
    pub timestamp_lag: f64,
    pub environment: Environment,
    _lease: File,
}

pub(crate) struct Speech(OnDemand);

impl std::ops::Deref for Speech {
    type Target = OnDemand;
    fn deref(&self) -> &OnDemand {
        &self.0
    }
}

impl Speech {
    pub(crate) fn start(folder: PathBuf) -> Self {
        Self(OnDemand::start(folder, "speech", "speech-v1", refresh))
    }

    pub(crate) fn open(&self) -> Result<Opened> {
        self.0.open(|gate| {
            let (path, manifest) = SPEECH.installed(&self.folder, &asset::pinned_key())?;
            manifest.check_runtime()?;
            let config = config(&path, &manifest)?;
            Ok(Opened {
                version: manifest.version,
                model: config.model,
                timestamp_lag: config.timestamp_lag,
                environment: runtime::environment(&path)?,
                path,
                _lease: gate,
            })
        })
    }
}

fn refresh(
    folder: &Path,
    key: &ed25519_dalek::VerifyingKey,
    fetch: Fetch<'_>,
    ready: &AtomicBool,
    transfer: &Transfer,
) -> (Duration, bool) {
    let mut status = None;
    let report = |current: Option<(&Path, &Manifest)>| {
        let available =
            current.is_some_and(|(path, m)| m.check_runtime().is_ok() && config(path, m).is_ok());
        ready.store(available, Ordering::Release);
        (current.is_some(), available)
    };
    let result = SPEECH.update_with_status(folder, key, fetch, validate, transfer, |current| {
        status = Some(report(current))
    });
    // Even if the writer lock or cleanup failed, an intact install can still run.
    let (installed, available) = status.unwrap_or_else(|| {
        let installed = SPEECH.installed(folder, key).ok();
        report(installed.as_ref().map(|(path, m)| (path.as_path(), m)))
    });
    let delay = result.unwrap_or_else(|error| {
        asset::failed_download(MusicAsset::Speech, folder, installed, error.as_ref())
    });
    (delay, available)
}
