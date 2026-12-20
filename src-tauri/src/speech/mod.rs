//! App-wide, lazy download. A run never holds a lease while waiting for an install.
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
    package::{Manifest, Spec, Transfer},
    runtime,
};
use crate::media::lock;
use fermata_core::diagnostics::MusicAsset;
use ort::{environment::Environment, session::Session};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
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

#[cfg(windows)]
fn check_space(folder: &Path, required: u64) -> io::Result<()> {
    use windows::{Win32::Storage::FileSystem::GetDiskFreeSpaceExW, core::HSTRING};
    let path = HSTRING::from(folder.as_os_str());
    let mut free = 0;
    // SAFETY: the path and the output variable live through the call.
    unsafe { GetDiskFreeSpaceExW(&path, Some(&mut free), None, None) }.map_err(io::Error::other)?;
    if free < required {
        return Err(io::ErrorKind::StorageFull.into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn check_space(_: &Path, _: u64) -> io::Result<()> {
    // The Windows package is only installed on Windows. Writes still fail closed.
    Ok(())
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

fn exclusive(folder: &Path) -> Result<File> {
    let gate = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("runs.lock"))?;
    gate.lock()?;
    Ok(gate)
}

fn lease(folder: &Path) -> Result<File> {
    let path = folder.join("runs.lock");
    let gate = match File::open(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?,
        other => other?,
    };
    gate.lock_shared()?;
    Ok(gate)
}

pub(crate) struct Opened {
    pub path: PathBuf,
    pub version: u32,
    pub model: String,
    pub timestamp_lag: f64,
    pub environment: Environment,
    _lease: File,
}

pub(crate) struct Speech {
    folder: PathBuf,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    ready: Arc<AtomicBool>,
    /// Not installed, and waiting to retry the download.
    retrying: Arc<AtomicBool>,
    transfer: Arc<Transfer>,
}

impl Speech {
    pub(crate) fn start(folder: PathBuf) -> Self {
        let resume = folder.join("active").is_file() || folder.join("writer.lock").is_file();
        let speech = Self {
            folder,
            worker: Mutex::default(),
            ready: Arc::default(),
            retrying: Arc::default(),
            transfer: Arc::default(),
        };
        if resume {
            speech.request();
        }
        speech
    }

    /// Called for either kind of transcript request. Repeated requests respect backoff.
    pub(crate) fn request(&self) {
        let mut worker = lock(&self.worker);
        if worker.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let folder = self.folder.clone();
        let ready = self.ready.clone();
        let retrying = self.retrying.clone();
        let transfer = self.transfer.clone();
        *worker = thread::Builder::new()
            .name("speech".into())
            .spawn(move || {
                runtime::lower_priority();
                let key = asset::pinned_key();
                // The body timeout covers the entire transfer, including slow connections.
                let fetch = asset::github("speech-v1", asset::DAY);
                while Arc::strong_count(&ready) > 1 {
                    retrying.store(false, Ordering::Release);
                    let (delay, available) = refresh(&folder, &key, &fetch, &ready, &transfer);
                    retrying.store(!available, Ordering::Release);
                    asset::sleep_until_retry(delay, || {
                        Arc::strong_count(&ready) > 1 && ready.load(Ordering::Acquire) == available
                    });
                }
            })
            .ok();
    }

    pub(crate) fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub(crate) fn retrying(&self) -> bool {
        self.retrying.load(Ordering::Acquire)
    }

    pub(crate) fn open(&self) -> Result<Opened> {
        self.open_installed().inspect_err(|_| {
            if self.ready.swap(false, Ordering::AcqRel)
                && let Some(task) = lock(&self.worker).as_ref()
            {
                task.thread().unpark();
            }
        })
    }

    fn open_installed(&self) -> Result<Opened> {
        let gate = lease(&self.folder)?;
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
    }
}

fn refresh(
    folder: &Path,
    key: &ed25519_dalek::VerifyingKey,
    fetch: impl Fn(&str) -> Result<Box<dyn Read>>,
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
