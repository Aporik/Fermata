//! The speech model on this PC: one signed package, which only the person downloads and deletes.
//! Nothing looks for another version of it.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ed25519_dalek::VerifyingKey;
use fermata_core::diagnostics::MusicAsset;
use fermata_core::import::Cancel;
use ort::{environment::Environment, session::Session};
use serde::Deserialize;

use crate::asset::hub::check_space;
use crate::asset::package::{Manifest, Spec, Transfer};
use crate::asset::{self, Result, runtime};
use crate::language::models::{Download, Presence};
use crate::media::lock;

pub(super) const NAME: &str = "Haas-ja v1.5";
/// Bytes of the download.
pub(super) const SIZE: u64 = 604_981_901;
/// Bytes in use while the model is loaded.
pub(super) const MEMORY: u64 = 1_200_000_000;

const RELEASE: &str = "speech-v1";

pub(super) const FILES: &[&str] = &[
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

/// The encoder, the decoder's step and its joint network.
pub(super) const GRAPHS: [&str; 3] = ["encoder.onnx", "decoder_step.onnx", "decoder_joint.onnx"];

pub(super) const fn spec() -> Spec {
    Spec {
        kind: "speech",
        asset: MusicAsset::Speech,
        versions: 1..=1,
        files: FILES,
        limit: 900_000_000,
        member_limit: 800_000_000,
        check_space,
        readers: Mutex::new(()),
    }
}

/// What says which package this is. The recognizer reads the rest.
#[derive(Deserialize)]
struct Config {
    model: String,
    format: u32,
    precision: String,
    language: String,
}

fn check_config(path: &Path) -> Result<()> {
    let config: Config = serde_json::from_slice(&fs::read(path.join("config.json"))?)?;
    if config.format != 1
        || config.model != "Haas-ja-v1.5"
        || config.precision != "int8"
        || config.language != "ja"
    {
        return Err("unsupported speech config".into());
    }
    Ok(())
}

/// Whether this app can run a package whose files are intact.
fn validate(path: &Path, manifest: &Manifest) -> Result<()> {
    manifest.check_runtime()?;
    check_config(path)?;
    let environment = runtime::environment(path)?;
    for graph in GRAPHS {
        Session::builder(&environment)?.commit_from_file(path.join(graph))?;
    }
    Ok(())
}

type Fetch = dyn Fn(&str) -> Result<Box<dyn Read>> + Send + Sync;

/// Where the package comes from and how it is checked.
pub(super) struct Source {
    pub(super) spec: Spec,
    pub(super) key: VerifyingKey,
    pub(super) fetch: Box<Fetch>,
    pub(super) validate: fn(&Path, &Manifest) -> Result<()>,
}

pub(crate) struct Speech {
    shared: Arc<Shared>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}

struct Shared {
    folder: PathBuf,
    source: Source,
    transfer: Transfer,
    state: Mutex<State>,
    /// The install whose files were hashed in this launch.
    verified: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct State {
    /// The person asked for a download that has not ended.
    wanted: bool,
    /// The last attempt failed. The next one comes by itself.
    retrying: bool,
    /// The person deleted the model during an attempt, which may still have finished it.
    removed: bool,
    /// The worker runs, and alone changes the files of a download.
    working: bool,
    /// Ends the running attempt.
    cancel: Cancel,
}

/// The installed model, ready for its sessions.
pub(crate) struct Opened {
    pub path: PathBuf,
    pub environment: Environment,
}

impl Opened {
    pub(super) fn load(path: PathBuf) -> Result<Self> {
        Ok(Self {
            environment: runtime::environment(&path)?,
            path,
        })
    }
}

impl Speech {
    pub(crate) fn start(folder: PathBuf) -> Self {
        let source = Source {
            spec: spec(),
            key: asset::pinned_key(),
            // The body timeout covers the entire transfer, including slow connections.
            fetch: Box::new(asset::github(RELEASE, asset::DAY)),
            validate,
        };
        Self::with(folder, source)
    }

    /// Deletes what an earlier launch left unfinished or could not delete.
    pub(super) fn with(folder: PathBuf, source: Source) -> Self {
        let speech = Self {
            shared: Arc::new(Shared {
                folder,
                source,
                transfer: Transfer::default(),
                state: Mutex::default(),
                verified: Mutex::default(),
            }),
            worker: Mutex::default(),
        };
        speech.shared.tidy();
        speech
    }

    pub(crate) fn presence(&self) -> Presence {
        let state = lock(&self.shared.state);
        if state.wanted {
            Presence::Downloading(Download {
                retrying: state.retrying,
                percent: self.shared.transfer.percent(),
            })
        } else if self.shared.installed().is_some() {
            Presence::Installed
        } else {
            Presence::Absent
        }
    }

    /// Downloads the model, or tries again without waiting for its turn.
    pub(crate) fn download(&self) -> Result<()> {
        let shared = &self.shared;
        let mut state = lock(&shared.state);
        if !state.wanted && shared.installed().is_some() {
            return Ok(());
        }
        // A running attempt writes its own schedule.
        if !state.working || state.retrying {
            asset::skip_wait(&shared.folder)?;
        }
        state.wanted = true;
        state.retrying = false;
        let mut worker = lock(&self.worker);
        if state.working {
            if let Some(worker) = worker.as_ref() {
                worker.thread().unpark();
            }
            return Ok(());
        }
        let shared = shared.clone();
        let spawned = thread::Builder::new()
            .name("speech model".into())
            .spawn(move || shared.run());
        state.wanted = spawned.is_ok();
        state.working = spawned.is_ok();
        *worker = Some(spawned?);
        Ok(())
    }

    /// Cancels the download. One that has finished by then stays installed.
    pub(crate) fn cancel(&self) {
        self.end(&mut lock(&self.shared.state));
    }

    /// Deletes the model, which counts as absent from then on. Files that a session maps stay
    /// until the next launch.
    pub(crate) fn remove(&self) -> Result<()> {
        let shared = &self.shared;
        let mut state = lock(&shared.state);
        self.end(&mut state);
        shared.deactivate()?;
        if state.working {
            state.removed = true;
        } else {
            shared.tidy();
        }
        Ok(())
    }

    fn end(&self, state: &mut State) {
        state.wanted = false;
        state.retrying = false;
        state.cancel.cancel();
        if let Some(worker) = lock(&self.worker).as_ref() {
            worker.thread().unpark();
        }
    }

    /// The folder of the installed model. Another install has another one.
    pub(super) fn installed(&self) -> Option<PathBuf> {
        self.shared.installed()
    }

    /// Deletes what Windows kept of a deleted model. Call it once its sessions are gone.
    pub(super) fn tidy(&self) {
        let state = lock(&self.shared.state);
        if !state.working {
            self.shared.tidy();
        }
    }

    /// The installed model. Its files are hashed on the first call of a launch. Damaged ones are
    /// deleted, so the person can download the model again.
    pub(crate) fn open(&self) -> Result<Opened> {
        Opened::load(self.shared.verify()?)
    }

    #[cfg(test)]
    pub(super) fn verify(&self) -> Result<PathBuf> {
        self.shared.verify()
    }
}

#[cfg(test)]
impl Drop for Speech {
    /// Waits for the worker, so nothing keeps a test's folder open.
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        }
    }
}

impl Shared {
    /// The folder that `active` names, if it is there. Reads no more than that.
    fn installed(&self) -> Option<PathBuf> {
        let path = self.source.spec.current(&self.folder).ok()?;
        path.is_dir().then_some(path)
    }

    fn verify(&self) -> Result<PathBuf> {
        let mut verified = lock(&self.verified);
        let path = self.installed().ok_or("no installed model")?;
        if verified.as_ref() == Some(&path) {
            return Ok(path);
        }
        let checked = self.source.spec.verify(&path, &self.source.key);
        if let Err(error) = checked {
            // A file that cannot be read now says nothing about the install.
            let unread = asset::is_unread(error.as_ref());
            let state = lock(&self.state);
            if !unread && !state.working && self.installed().as_ref() == Some(&path) {
                self.deactivate()?;
                self.tidy();
            }
            return Err(error);
        }
        *verified = Some(path.clone());
        Ok(path)
    }

    fn deactivate(&self) -> io::Result<()> {
        match fs::remove_file(self.folder.join("active")) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Deletes everything but the install, as far as Windows lets go of it. Another process that
    /// downloads into the folder keeps it. Call it only while no worker runs, or from the worker.
    fn tidy(&self) {
        if !self.folder.is_dir() {
            return;
        }
        {
            let Ok(_lock) = asset::writer(&self.folder) else {
                return;
            };
            let Ok(active) = asset::active(&self.folder) else {
                return;
            };
            let _ = self.source.spec.collect(&self.folder, active);
        }
        if self.installed().is_none() {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    fn run(&self) {
        runtime::lower_priority();
        while let Some(cancel) = self.next() {
            let result = self.attempt(&cancel);
            if let Some(wait) = self.settle(&cancel, result) {
                asset::sleep_until_retry(wait, || lock(&self.state).retrying);
            }
        }
    }

    /// Begins an attempt, or ends the worker when none is wanted.
    fn next(&self) -> Option<Cancel> {
        let mut state = lock(&self.state);
        // A delete since the last attempt ended has nothing of a later one to undo.
        state.removed = false;
        if !state.wanted {
            self.tidy();
            state.working = false;
            return None;
        }
        if state.cancel.is_cancelled() {
            // The last attempt counted as failed. One asked for since must not wait for that.
            let _ = asset::skip_wait(&self.folder);
        }
        state.retrying = false;
        state.cancel = Cancel::default();
        Some(state.cancel.clone())
    }

    fn attempt(&self, cancel: &Cancel) -> Result<Duration> {
        let fetch = |name: &str| -> Result<Box<dyn Read>> {
            let input = (self.source.fetch)(name)?;
            let cancel = cancel.clone();
            Ok(Box::new(Stoppable { input, cancel }))
        };
        let validate = |path: &Path, manifest: &Manifest| {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            (self.source.validate)(path, manifest)?;
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            Ok(())
        };
        let Source { spec, key, .. } = &self.source;
        spec.update(&self.folder, key, fetch, validate, &self.transfer)
    }

    /// Takes in how an attempt ended. Returns the wait before the next one, if one comes.
    fn settle(&self, cancel: &Cancel, result: Result<Duration>) -> Option<Duration> {
        let wait = match result {
            _ if cancel.is_cancelled() => None,
            Ok(_) if self.installed().is_some() => None,
            Ok(wait) => Some(wait),
            Err(error) => {
                let asset = self.source.spec.asset;
                let error = error.as_ref();
                Some(asset::failed_download(asset, &self.folder, false, error))
            }
        };
        let mut state = lock(&self.state);
        if std::mem::take(&mut state.removed) {
            let _ = self.deactivate();
        }
        if cancel.is_cancelled() {
            return None;
        }
        state.retrying = wait.is_some();
        state.wanted = wait.is_some();
        wait
    }
}

/// Ends a transfer with an error once it is cancelled.
struct Stoppable<R> {
    input: R,
    cancel: Cancel,
}

impl<R: Read> Read for Stoppable<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        self.input.read(buf)
    }
}

#[cfg(test)]
#[path = "package_tests.rs"]
pub(super) mod tests;
