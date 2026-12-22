//! The analysis lane: one interruptible consumer for detection, transcription and summaries,
//! independent of the acquisition queue. One job runs at a time, manual first, then oldest.
#[cfg(test)]
#[path = "detection_tests.rs"]
mod tests;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fermata_core::archive::{ItemId, Tab, VersionId};
use fermata_core::diagnostics::{
    self, DetectionFailure as Failure, DetectionInput, DetectionOutcome, Event, MusicAsset,
};
use fermata_core::import::Cancel;
use fermata_core::index::{AudioInput, AudioResult};
use fermata_core::music::detection::{Error, Progress, analyze};
use fermata_core::youtube::download::Status;
use fermata_core::youtube::setlists::suggests_singing;
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};

use super::{model, package};
use crate::account::Signing;
use crate::language::{choice::ModelChoice, jobs as summaries, translator::Translator};
use crate::media::{Library, Opened, blocking, lock};
use crate::speech::{self, Speech};
use crate::tools::{YtDlp, bundled_folder};
use crate::youtube::download::Downloads;

pub struct Detection {
    folder: PathBuf,
    fetch: Mutex<Option<thread::JoinHandle<()>>>,
    // A missing package must not spend every saved broadcast's one automatic attempt.
    available: Arc<AtomicBool>,
    backing_off: Arc<AtomicBool>,
    transfer: Arc<crate::asset::package::Transfer>,
    jobs: Mutex<VecDeque<Job>>,
}

struct Job {
    manual: bool,
    /// Microseconds since the Unix epoch.
    queued: i64,
    input: AudioInput,
    status: SingingJob,
    cancel: Cancel,
}

#[derive(Serialize, Type)]
pub struct SingingJobs {
    jobs: Vec<SingingJob>,
    /// A detector transfer with no analysis waiting on it, e.g. during a media save.
    prefetch: Option<u8>,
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
    Model { percent: Option<u8> },
    Preparing,
    Fetching { fraction: Option<f64> },
    Running { seconds: f64 },
    Done { songs: u32 },
    Failed { failure: Failure },
    Cancelled,
}
impl SingingStage {
    fn ended(&self) -> bool {
        matches!(
            self,
            Self::Done { .. } | Self::Failed { .. } | Self::Cancelled
        )
    }
}

impl Detection {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            fetch: Mutex::default(),
            available: Arc::default(),
            backing_off: Arc::default(),
            transfer: Arc::default(),
            jobs: Mutex::default(),
        }
    }
    pub fn prefetch(&self, library: &Library) {
        if lock(&library.workspace)
            .automatic_detection()
            .unwrap_or(false)
        {
            self.fetch()
        }
    }

    // Never wait for a package server on the acquisition thread or during shutdown.
    fn fetch(&self) {
        let mut fetch = lock(&self.fetch);
        if fetch.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let folder = self.folder.clone();
        let available = self.available.clone();
        let backing_off = self.backing_off.clone();
        let transfer = self.transfer.clone();
        *fetch = Some(thread::spawn(move || {
            model::lower_priority();
            maintain(
                &available,
                &backing_off,
                || {
                    let result = package::refresh(&folder, &transfer);
                    let ready = package::availability(&folder);
                    let delay = result.unwrap_or_else(|error| {
                        super::failed_download(
                            MusicAsset::Detector,
                            &folder,
                            ready.is_some(),
                            error.as_ref(),
                        )
                    });
                    (ready.unwrap_or(false), delay)
                },
                |delay| {
                    super::sleep_until_retry(delay, || {
                        Arc::strong_count(&available) > 1 && backing_off.load(Ordering::Acquire)
                    });
                    Arc::strong_count(&available) > 1
                },
            );
        }));
    }

    // Revalidate a previously ready package without waiting for tomorrow's update.
    fn invalidate(&self) {
        if self.available.swap(false, Ordering::AcqRel) {
            self.backing_off.store(false, Ordering::Release);
            if let Some(task) = lock(&self.fetch).as_ref() {
                task.thread().unpark();
            }
        }
    }

    fn waits_for_package(&self) -> bool {
        !self.available.load(Ordering::Acquire)
            && !self.backing_off.load(Ordering::Acquire)
            && lock(&self.fetch)
                .as_ref()
                .is_some_and(|task| !task.is_finished())
    }

    fn snapshot(&self) -> SingingJobs {
        let waiting = self.waits_for_package();
        let percent = self.transfer.percent();
        let mut rows = SingingJobs {
            jobs: Vec::new(),
            prefetch: percent,
        };
        for job in lock(&self.jobs).iter() {
            let mut status = job.status.clone();
            if waiting && matches!(status.stage, SingingStage::Queued | SingingStage::Preparing) {
                status.stage = SingingStage::Model { percent };
                rows.prefetch = None;
            }
            rows.jobs.push(status);
        }
        rows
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
        self.fetch();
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
            manual,
            queued: jiff::Timestamp::now().as_microsecond(),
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

    /// The item and order of the first waiting job outside `held`, manual first, then oldest.
    fn first(&self, held: &HashSet<ItemId>) -> Option<(ItemId, bool, i64)> {
        let jobs = lock(&self.jobs);
        let waiting = jobs.iter().filter(|j| {
            matches!(j.status.stage, SingingStage::Queued) && !held.contains(&j.status.item)
        });
        waiting
            .map(|j| (j.status.item, j.manual, j.queued))
            .min_by_key(|&(_, manual, queued)| (!manual, queued))
    }

    /// Drops waiting automatic jobs of a version that is no longer its item's representative, as
    /// when a VOD replaced the post-live replay. Detection is then due on the new one.
    fn prune(&self, library: &Library) {
        let archive = lock(&library.archive);
        let representative = |item| {
            let entry = archive.catalog().items.get(&item);
            entry.and_then(|entry| entry.record.representative().map(|version| version.id))
        };
        lock(&self.jobs).retain(|j| match (&j.input, &j.status.stage) {
            (AudioInput::Local(version), SingingStage::Queued) if !j.manual => {
                representative(j.status.item) == Some(*version)
            }
            _ => true,
        });
    }

    /// Items whose waiting job the lane may not start now, as their promotion holds them.
    fn held(&self, library: &Library) -> HashSet<ItemId> {
        let waiting: Vec<(ItemId, bool)> = (lock(&self.jobs).iter())
            .filter(|j| matches!(j.status.stage, SingingStage::Queued))
            .map(|j| (j.status.item, j.manual))
            .collect();
        (waiting.into_iter())
            .filter(|&(item, manual)| !library.may_analyze(item, manual))
            .map(|(item, _)| item)
            .collect()
    }

    /// Items with a detection that waits or runs.
    fn unfinished(&self) -> Vec<ItemId> {
        let jobs = lock(&self.jobs);
        let unfinished = jobs.iter().filter(|j| !j.status.stage.ended());
        unfinished.map(|j| j.status.item).collect()
    }

    /// Starts `item`'s waiting job. `None` when it no longer waits.
    fn take(&self, item: ItemId, stop: &Cancel) -> Option<(AudioInput, bool, Cancel)> {
        let mut jobs = lock(&self.jobs);
        let job = (jobs.iter_mut())
            .find(|j| j.status.item == item && matches!(j.status.stage, SingingStage::Queued))?;
        job.status.stage = SingingStage::Preparing;
        job.cancel = stop.child();
        Some((job.input.clone(), job.manual, job.cancel.clone()))
    }
}

// Keep checking after installation. A restart can leave only part of a day to wait.
fn maintain(
    available: &AtomicBool,
    backing_off: &AtomicBool,
    mut refresh: impl FnMut() -> (bool, Duration),
    mut sleep: impl FnMut(Duration) -> bool,
) {
    loop {
        backing_off.store(false, Ordering::Release);
        let (ready, delay) = refresh();
        backing_off.store(true, Ordering::Release);
        available.store(ready, Ordering::Release);
        if !sleep(delay) {
            break;
        }
    }
}

fn automatic(library: &Library) -> Option<(ItemId, AudioInput)> {
    if !library.connected() {
        return None;
    }
    let archive = lock(&library.archive);
    let workspace = lock(&library.workspace);
    if !workspace.automation().ok()? || !workspace.automatic_detection().ok()? {
        return None;
    }
    let pending = workspace.pending_audio().ok()?;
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
        if !tagged || !workspace.analysis_ready(record).ok()? {
            return None;
        }
        let version = record.representative()?.id;
        let input = AudioInput::Local(version);
        (!entry.missing.contains(&version)).then_some((item, input))
    })
}

/// The `singing` broadcasts among `items` whose song detection is due or running, which their
/// transcripts wait for. Reads the tag and the Archive itself, since setlist checks catch up
/// later. Detection is not due while its package waits to retry a download.
fn singing(library: &Library, items: &[ItemId]) -> HashSet<ItemId> {
    let jobs = &library.detection;
    let mut waiting: HashSet<_> = (jobs.unfinished().into_iter())
        .filter(|item| items.contains(item))
        .collect();
    if !jobs.available.load(Ordering::Acquire) && jobs.backing_off.load(Ordering::Acquire) {
        return waiting;
    }
    let archive = lock(&library.archive);
    let workspace = lock(&library.workspace);
    let on = |setting: fermata_core::index::Result<bool>| setting.unwrap_or(false);
    if !on(workspace.automation()) || !on(workspace.automatic_detection()) {
        return waiting;
    }
    let catalog = archive.catalog();
    let live_tab: HashSet<&str> = (catalog.channels.values())
        .flat_map(|channel| channel.record.orders())
        .filter(|order| order.tab == Tab::Live)
        .flat_map(|order| order.videos.iter().map(String::as_str))
        .collect();
    waiting.extend(items.iter().copied().filter(|item| {
        let Some(entry) = catalog.items.get(item) else {
            return false;
        };
        let record = &entry.record;
        let broadcast = (record.youtube_source())
            .is_some_and(|video| record.live.is_some() || live_tab.contains(video.id.as_str()));
        let ready = workspace.analysis_ready(record).unwrap_or(false);
        let tagged = (catalog.music.setlists.get(item))
            .and_then(|setlist| setlist.singing)
            .unwrap_or_else(|| suggests_singing(&record.title));
        let untried = record.representative().is_some_and(|version| {
            !entry.missing.contains(&version.id)
                && !(workspace.audio_attempted(&AudioInput::Local(version.id))).unwrap_or(true)
        });
        broadcast && ready && tagged && untried
    }));
    waiting
}

#[derive(Debug, PartialEq)]
enum Work {
    Detect(ItemId, bool),
    Transcribe(fermata_core::index::TranscriptRequest),
    Summarize(fermata_core::index::SummaryRequest),
}

fn first_ready(
    detection: Option<(ItemId, bool, i64)>,
    transcript: Option<fermata_core::index::TranscriptRequest>,
    summary: Option<fermata_core::index::SummaryRequest>,
) -> Option<Work> {
    [
        detection.map(|(item, manual, queued)| (manual, queued, Work::Detect(item, manual))),
        transcript.map(|t| (t.manual, t.queued, Work::Transcribe(t))),
        summary.map(|s| (s.manual, s.queued, Work::Summarize(s))),
    ]
    .into_iter()
    .flatten()
    .min_by_key(|(manual, queued, _)| (!manual, *queued))
    .map(|(_, _, work)| work)
}

struct Worker {
    library: Arc<Library>,
    speech: Arc<Speech>,
    summary: Arc<ModelChoice>,
    translator: Arc<Translator>,
    downloads: Arc<Downloads>,
    tool: Arc<YtDlp>,
    account: Signing,
}

pub fn start(app: &AppHandle, library: &Arc<Library>) {
    let worker = Worker {
        library: library.clone(),
        summary: app.state::<Arc<ModelChoice>>().inner().clone(),
        translator: app.state::<Arc<Translator>>().inner().clone(),
        speech: app.state::<Arc<Speech>>().inner().clone(),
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
        // Resume installed packages even when there are no new saves or queued analyses.
        if jobs.folder.join("active").is_file() {
            jobs.fetch();
        }
        let mut scan = None;
        while !stop.is_cancelled() {
            // Claiming marks an input attempted, so only one automatic detection waits.
            let scanning = scan.is_none_or(|at: Instant| at.elapsed() >= Duration::from_secs(10));
            // A promotion that saves or applies a plan holds its item's jobs, not the others.
            jobs.prune(&self.library);
            let held = jobs.held(&self.library);
            if scanning && jobs.first(&held).is_none() {
                scan = Some(Instant::now());
                if let Some((item, input)) = automatic(&self.library) {
                    let _ = jobs.enqueue(&self.library, item, input, false);
                }
            }
            // Fetch the model when the first run waits for it, and run detection meanwhile.
            let transcript = speech::jobs::next(
                &self.library,
                || self.speech.ready_or_request(),
                |items| singing(&self.library, items),
            );
            let summary = summaries::next(&self.library, self.translator.crowds(), || {
                self.summary.ready_or_request()
            });
            let detection = jobs.first(&held).filter(|_| !jobs.waits_for_package());
            let library = &self.library;
            // Checked again under the gate, so a promotion's plan never replaces the input
            // while a run reads it.
            let start = |item, manual| {
                library
                    .analyzing
                    .analyze(item, || library.may_analyze(item, manual))
            };
            // Whether a run started. A refused or stale request rests like an empty lane.
            let ran = match first_ready(detection, transcript, summary) {
                Some(Work::Transcribe(t)) => start(t.item, t.manual).is_some_and(|_held| {
                    let run = speech::jobs::Run::claim(library, t, &stop);
                    run.map(|run| run.execute(library, &*self.speech, || self.busy()))
                        .is_some()
                }),
                // A summary waits for readiness even when asked for by hand.
                Some(Work::Summarize(s)) => start(s.item, false).is_some_and(|_held| {
                    let run = summaries::Run::claim(library, s, &stop);
                    run.map(|run| {
                        run.execute(library, |cancel| self.summary.open(cancel), || self.busy())
                    })
                    .is_some()
                }),
                Some(Work::Detect(item, manual)) => start(item, manual).is_some_and(|_held| {
                    let taken = jobs.take(item, &stop);
                    taken
                        .map(|(input, manual, cancel)| {
                            let stage = self.detect(item, &input, manual, &cancel);
                            jobs.update(item, stage);
                        })
                        .is_some()
                }),
                None => false,
            };
            if !ran {
                thread::park_timeout(Duration::from_millis(200));
                continue;
            }
            scan = None;
        }
    }

    /// Whether capture or a line on the screen comes before the lane's work.
    fn busy(&self) -> bool {
        self.downloads.writing() || self.translator.on_screen()
    }

    fn detect(
        &self,
        item: ItemId,
        input: &AudioInput,
        manual: bool,
        cancel: &Cancel,
    ) -> SingingStage {
        let start = jiff::Timestamp::now();
        let timer = Instant::now();
        let mut stats = Progress::default();
        let mut model_version = None;
        let result = self.analyze(item, input, cancel, &mut model_version, &mut stats);
        let spans = result.as_ref().map_or(0, |r| r.audio.spans.len());
        let (stage, outcome) = if cancel.is_cancelled() {
            (SingingStage::Cancelled, DetectionOutcome::Cancelled)
        } else {
            match result.and_then(|r| {
                lock(&self.library.workspace)
                    .save_audio(input, &r)
                    .map_err(|_| Failure::Storage)
            }) {
                Ok(_) => (
                    SingingStage::Done {
                        songs: spans as u32,
                    },
                    DetectionOutcome::Done,
                ),
                Err(failure) => (
                    SingingStage::Failed { failure },
                    DetectionOutcome::Failed { failure },
                ),
            }
        };
        crate::diagnostics::emit(Event::Detection(diagnostics::Detection {
            item,
            manual,
            input: match input {
                AudioInput::Local(version) => DetectionInput::Local(*version),
                AudioInput::Remote { .. } => DetectionInput::Online,
            },
            model_version,
            start,
            duration_ms: timer.elapsed().as_millis() as u64,
            paused_ms: stats.paused.as_millis() as u64,
            audio_seconds: stats.seconds,
            spans,
            outcome,
        }));
        stage
    }

    fn analyze(
        &self,
        item: ItemId,
        input: &AudioInput,
        cancel: &Cancel,
        version_used: &mut Option<u32>,
        stats: &mut Progress,
    ) -> Result<AudioResult, Failure> {
        let library = &self.library;
        let jobs = &library.detection;
        let Ok((mut model, model_version)) = package::open(&jobs.folder) else {
            jobs.invalidate();
            return Err(Failure::Package);
        };
        *version_used = Some(model_version);
        if cancel.is_cancelled() {
            return Err(Failure::Package);
        }
        let scratch;
        let path = match input {
            AudioInput::Local(version) => {
                crate::media::stream::locate(&lock(&library.archive), item, *version)
                    .ok_or(Failure::MissingMedia)?
                    .0
            }
            AudioInput::Remote { video, .. } => {
                std::fs::create_dir_all(&library.temp).map_err(|_| Failure::Io)?;
                scratch = tempfile::tempdir_in(&library.temp).map_err(|_| Failure::Io)?;
                let tool = self.tool.resolve().ok_or(Failure::Tool)?;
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
                    .map_err(|_| Failure::Download)?
                    .ok_or(Failure::Download)?
            }
        };
        let audio = analyze(
            &bundled_folder(),
            &path,
            &mut model,
            cancel,
            |seconds| jobs.update(item, SingingStage::Running { seconds }),
            stats,
            || self.busy(),
        )
        .map_err(|error| match error {
            Error::Model => Failure::Model,
            Error::Cancelled | Error::Decode => Failure::Decode,
        })?;
        Ok(AudioResult {
            model_version,
            audio,
        })
    }
}

#[path = "detection_commands.rs"]
mod commands;
pub use commands::*;
