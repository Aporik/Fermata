//! A single interruptible consumer, independent of the acquisition queue.
#[cfg(test)]
#[path = "detection_tests.rs"]
mod tests;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fermata_core::archive::{ItemId, Live, VersionId};
use fermata_core::import::Cancel;
use fermata_core::index::{AudioInput, AudioResult};
use fermata_core::music::detection::analyze;
use fermata_core::youtube::download::Status;
use fermata_core::youtube::setlists::suggests_singing;
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};

use super::{DAY, RETRY, model, package};
use crate::account::Signing;
use crate::media::{Library, Opened, blocking, lock};
use crate::tools::{YtDlp, bundled_folder};
use crate::youtube::download::Downloads;

pub struct Detection {
    folder: PathBuf,
    fetch: Mutex<Option<(Instant, thread::JoinHandle<()>)>>,
    // A missing package must not spend every saved broadcast's one automatic attempt.
    available: Arc<AtomicBool>,
    backing_off: Arc<AtomicBool>,
    jobs: Mutex<VecDeque<Job>>,
}

struct Job {
    input: AudioInput,
    status: SingingJob,
    cancel: Cancel,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SingingJob {
    item: ItemId,
    version: Option<VersionId>,
    title: String,
    duration: Option<u32>,
    stage: SingingStage,
}

#[derive(Clone, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
enum SingingStage {
    Queued,
    Preparing,
    Fetching { fraction: Option<f64> },
    Running { seconds: f64 },
    Done { songs: u32 },
    Failed,
    Cancelled,
}
impl SingingStage {
    fn ended(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Failed | Self::Cancelled)
    }
}

impl Detection {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            fetch: Mutex::default(),
            available: Arc::default(),
            backing_off: Arc::default(),
            jobs: Mutex::default(),
        }
    }
    pub fn prefetch(&self, library: &Library) {
        if lock(&library.workspace)
            .automatic_detection()
            .unwrap_or(false)
        {
            self.fetch(false)
        }
    }

    // Never wait for a package server on the acquisition thread or during shutdown.
    fn fetch(&self, manual: bool) {
        let mut fetch = lock(&self.fetch);
        let interval = if self.available.load(Ordering::Acquire) {
            DAY
        } else {
            RETRY
        };
        if fetch
            .as_ref()
            .is_some_and(|(at, task)| !task.is_finished() || (!manual && at.elapsed() < interval))
        {
            return;
        }
        let folder = self.folder.clone();
        let available = self.available.clone();
        let backing_off = self.backing_off.clone();
        *fetch = Some((
            Instant::now(),
            thread::spawn(move || {
                model::lower_priority();
                loop {
                    backing_off.store(false, Ordering::Release);
                    let result = package::refresh(&folder);
                    let ready = package::available(&folder);
                    available.store(ready, Ordering::Release);
                    if let Err(error) = &result {
                        use fermata_core::diagnostics::{Event, Tool, ToolOutcome};
                        crate::diagnostics::emit(Event::Tool(Tool::Check {
                            manual,
                            channel: "detector".into(),
                            outcome: ToolOutcome::Failed,
                            tag: None,
                            failure: Some(super::failure_kind(error.as_ref()).into()),
                        }));
                    }
                    if ready || Arc::strong_count(&available) == 1 {
                        break;
                    }
                    let delay = match result {
                        Err(error) => super::asset::retry_delay(&folder, error.as_ref()),
                        Ok(()) => super::asset::wait(&folder, false).unwrap_or(RETRY),
                    };
                    backing_off.store(true, Ordering::Release);
                    super::sleep_until_retry(delay);
                    if Arc::strong_count(&available) == 1 {
                        break;
                    }
                }
            }),
        ));
    }

    fn enqueue(
        &self,
        library: &Library,
        item: ItemId,
        input: AudioInput,
        manual: bool,
    ) -> Result<(), String> {
        let (title, duration) = {
            let archive = lock(&library.archive);
            let record = &archive
                .catalog()
                .items
                .get(&item)
                .ok_or("missing item")?
                .record;
            (record.title.clone(), record.duration)
        };
        let mut jobs = lock(&self.jobs);
        if jobs
            .iter()
            .any(|j| j.status.item == item && !j.status.stage.ended())
        {
            return Err("analysis already queued".into());
        }
        let mut workspace = lock(&library.workspace);
        if !manual
            && !(workspace.automation().unwrap_or(false)
                && workspace.automatic_detection().unwrap_or(false))
        {
            return Ok(());
        }
        self.fetch(manual);
        if !manual && !self.available.load(Ordering::Acquire) {
            return Ok(());
        }
        if !workspace
            .begin_audio(&input, manual)
            .map_err(|e| e.to_string())?
        {
            return Ok(());
        }
        drop(workspace);
        let version = match &input {
            AudioInput::Local(id) => Some(*id),
            AudioInput::Remote { .. } => None,
        };
        jobs.retain(|j| j.status.item != item);
        jobs.push_back(Job {
            input,
            cancel: Cancel::default(),
            status: SingingJob {
                item,
                version,
                title,
                duration,
                stage: SingingStage::Queued,
            },
        });

        Ok(())
    }

    fn update(&self, item: ItemId, stage: SingingStage) {
        let mut jobs = lock(&self.jobs);
        let ended = stage.ended();
        if let Some(job) = jobs.iter_mut().find(|j| j.status.item == item) {
            job.status.stage = stage;
        }
        if ended
            && jobs.iter().filter(|job| job.status.stage.ended()).count() > 20
            && let Some(i) = jobs.iter().position(|j| j.status.stage.ended())
        {
            jobs.remove(i);
        }
    }

    fn next(&self, stop: &Cancel) -> Option<(ItemId, AudioInput, Cancel)> {
        let mut jobs = lock(&self.jobs);
        let job = jobs
            .iter_mut()
            .find(|j| matches!(j.status.stage, SingingStage::Queued))?;
        job.status.stage = SingingStage::Preparing;
        job.cancel = stop.child();
        Some((job.status.item, job.input.clone(), job.cancel.clone()))
    }
}

fn automatic(library: &Library) -> Option<(ItemId, AudioInput)> {
    if !library.connected() {
        return None;
    }
    let pending = {
        let workspace = lock(&library.workspace);
        if !workspace.automation().ok()? || !workspace.automatic_detection().ok()? {
            return None;
        }
        workspace.pending_audio().ok()?
    };
    let archive = lock(&library.archive);
    let catalog = archive.catalog();
    pending.into_iter().find_map(|item| {
        let entry = catalog.items.get(&item)?;
        let record = &entry.record;
        let tagged = catalog
            .music
            .setlists
            .get(&item)
            .and_then(|s| s.singing)
            .unwrap_or_else(|| suggests_singing(&record.title));
        if !tagged || record.live == Some(Live::Provisional) {
            return None;
        }
        let version = record.representative()?.id;
        let input = AudioInput::Local(version);
        (!entry.missing.contains(&version)).then_some((item, input))
    })
}

struct Worker {
    library: Arc<Library>,
    downloads: Arc<Downloads>,
    tool: Arc<YtDlp>,
    account: Signing,
}

pub fn start(app: &AppHandle, library: &Arc<Library>) {
    let worker = Worker {
        library: library.clone(),
        downloads: app.state::<Arc<Downloads>>().inner().clone(),
        tool: app.state::<Arc<YtDlp>>().inner().clone(),
        account: Signing::new(app),
    };
    let stop = Cancel::default();
    library.jobs.spawn(stop.clone(), move || worker.run(stop));
}

impl Worker {
    fn run(&self, stop: Cancel) {
        model::lower_priority();
        let jobs = &self.library.detection;
        let mut scan = None;
        while !stop.is_cancelled() {
            if let Some((item, input, cancel)) = jobs.next(&stop) {
                let result = self.analyze(item, &input, &cancel);
                let stage = if cancel.is_cancelled() {
                    SingingStage::Cancelled
                } else if let Some(result) = result
                    && lock(&self.library.workspace)
                        .save_audio(&input, &result)
                        .is_ok()
                {
                    SingingStage::Done {
                        songs: result.audio.spans.len() as u32,
                    }
                } else {
                    SingingStage::Failed
                };
                jobs.update(item, stage);
                scan = None;
            } else if scan.is_none_or(|at: Instant| at.elapsed() >= Duration::from_secs(10)) {
                scan = Some(Instant::now());
                if let Some((item, input)) = automatic(&self.library) {
                    let _ = jobs.enqueue(&self.library, item, input, false);
                }
            } else {
                thread::park_timeout(Duration::from_millis(200))
            }
        }
    }

    fn analyze(&self, item: ItemId, input: &AudioInput, cancel: &Cancel) -> Option<AudioResult> {
        let library = &self.library;
        let jobs = &library.detection;
        while !jobs.available.load(Ordering::Acquire)
            && !jobs.backing_off.load(Ordering::Acquire)
            && lock(&jobs.fetch)
                .as_ref()
                .is_some_and(|(_, task)| !task.is_finished())
        {
            if cancel.is_cancelled() {
                return None;
            }
            thread::park_timeout(Duration::from_millis(100));
        }
        let Ok((mut model, model_version)) = package::open(&jobs.folder) else {
            jobs.available.store(false, Ordering::Release);
            return None;
        };
        if cancel.is_cancelled() {
            return None;
        }
        let scratch;
        let path = match input {
            AudioInput::Local(version) => {
                crate::media::stream::locate(&lock(&library.archive), item, *version)?.0
            }
            AudioInput::Remote { video, .. } => {
                std::fs::create_dir_all(&library.temp).ok()?;
                scratch = tempfile::tempdir_in(&library.temp).ok()?;
                let tool = self.tool.resolve()?;
                jobs.update(item, SingingStage::Fetching { fraction: None });
                library
                    .downloader
                    .temporary_audio(
                        &tool.path,
                        video,
                        scratch.path(),
                        &self.account,
                        cancel,
                        |status| {
                            if let Status::Downloading {
                                received,
                                size: Some(size),
                                ..
                            } = status
                                && *size > 0
                            {
                                jobs.update(
                                    item,
                                    SingingStage::Fetching {
                                        fraction: Some(*received as f64 / *size as f64),
                                    },
                                );
                            }
                        },
                    )
                    .ok()??
            }
        };
        let audio = analyze(
            &bundled_folder(),
            &path,
            &mut model,
            cancel,
            |seconds| jobs.update(item, SingingStage::Running { seconds }),
            || self.downloads.writing(),
        )
        .ok()?;
        Some(AudioResult {
            model_version,
            audio,
        })
    }
}

#[path = "detection_commands.rs"]
mod commands;
pub use commands::*;
