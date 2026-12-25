//! Records live streams for `record` jobs, whether automation is on or not.
//!
//! One [`supervisor`] thread watches each waiting job's stream on the cadence of [`plan`],
//! through the InnerTube pacer that the monitor shares, and starts a [`recording`] thread once a
//! probe says live. A recording thread holds yt-dlp's updates back, records the stream and its
//! chat, finalizes the parts into versions, ends the job, and queues the item's `promote` job,
//! which P21b runs, or a media save when it received nothing. Quitting stops every recording and
//! leaves its parts for the next launch, whose supervisor resumes them. A storage error or a panic
//! puts the job back to waiting instead, and the supervisor resumes it once the stream is probed
//! again.

mod dto;
mod plan;
mod recording;
mod supervisor;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fermata_core::archive::ItemId;
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::live::Control;
use fermata_core::live::jobs as live_jobs;
use fermata_core::queue::{self, Job, Purpose};
use jiff::Timestamp;
use tauri::ipc::Channel as Events;
use tauri::{AppHandle, State};

pub use dto::{RecordingDto, RecordingStateDto};
pub(crate) use recording::StationCheck;

use crate::background::Background;
use crate::diagnostics;
use crate::media::{Library, Opened, blocking, lock};
use plan::Watch;
use recording::{Context, StationProbe};
use supervisor::RETRY;

/// The longest single wait, so time asleep, which a wait may not count, delays nothing long.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// The `record` jobs of the open Archive. Lives for the whole run.
#[derive(Default)]
pub struct Recorder {
    state: Mutex<Shared>,
    changed: Condvar,
    stopping: AtomicBool,
    listeners: Mutex<Vec<Events<RecordingDto>>>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
    station_probe: Mutex<Option<Arc<StationProbe>>>,
}

#[derive(Default)]
struct Shared {
    library: Option<Arc<Library>>,
    /// Changes with every change, so the waiting supervisor looks again.
    generation: u64,
    watches: HashMap<ItemId, Watch>,
    active: HashMap<ItemId, Active>,
    /// Items whose recording the person asked to end, until the end of its job is written, with
    /// when to try that again once a try was made.
    finish: HashMap<ItemId, Option<Timestamp>>,
    /// Items whose parts are being finalized, which quitting does not wait for.
    finalizing: HashSet<ItemId>,
    /// The last state of each open job.
    states: HashMap<ItemId, RecordingStateDto>,
}

impl Shared {
    /// When to conclude the item's job, if the person asked to end it. Once that is due, the try
    /// after this one waits for [`RETRY`], so that one that keeps failing does not run without a
    /// pause.
    fn finishes(&mut self, item: ItemId, now: Timestamp) -> Option<Timestamp> {
        let again = self.finish.get_mut(&item)?;
        let at = again.unwrap_or(now);
        if at <= now {
            *again = Some(now + RETRY);
        }
        Some(at)
    }
}

struct Active {
    control: Arc<Control>,
    /// The thread's work is over, though it may not have exited yet.
    ended: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Recorder {
    pub(crate) fn writing(&self) -> bool {
        !self.recording().is_empty()
    }

    /// The items whose stream is being recorded, or whose parts become versions.
    pub(crate) fn recording(&self) -> Vec<ItemId> {
        (lock(&self.state).states.iter())
            .filter(|(_, state)| {
                matches!(
                    state,
                    RecordingStateDto::Recording { .. } | RecordingStateDto::Finalizing
                )
            })
            .map(|(item, _)| *item)
            .collect()
    }

    /// Starts the supervisor for `library`, the Archive this run opened.
    pub fn start(
        self: &Arc<Self>,
        app: &AppHandle,
        background: &Arc<Background>,
        library: Arc<Library>,
    ) {
        let context = Arc::new(Context::new(app, background));
        *lock(&self.station_probe) = Some(Arc::new(context.station_probe()));
        self.change(|state| state.library = Some(library));
        let recorder = self.clone();
        *lock(&self.supervisor) = Some(thread::spawn(move || recorder.supervise(&context)));
    }

    /// Probes the watch page of `item` once through the supervisor's pacer to tell whether a live
    /// stream that a batch save found is an official YouTube Station.
    pub(crate) fn probe_station(
        &self,
        library: &Library,
        item: ItemId,
        signed_in: bool,
        cancel: &Cancel,
    ) -> StationCheck {
        let Some(probe) = lock(&self.station_probe).clone() else {
            return StationCheck::Other;
        };
        probe.check(library, item, signed_in, &|| {
            self.is_stopping() || cancel.is_cancelled()
        })
    }

    /// Stops every recording and the supervisor, and waits for them. The parts stay for the
    /// next launch, and so do the jobs. A finalizing thread is left to the exit, which the next
    /// launch recovers from as from a crash.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        *lock(&self.station_probe) = None;
        let active: Vec<(ItemId, Active)> = {
            let mut state = lock(&self.state);
            state.generation += 1;
            self.changed.notify_all();
            state.active.drain().collect()
        };
        for (_, active) in &active {
            active.control.stop();
        }
        if let Some(supervisor) = lock(&self.supervisor).take() {
            let _ = supervisor.join();
        }
        for (item, active) in active {
            if !lock(&self.state).finalizing.contains(&item) {
                let _ = active.thread.join();
            }
        }
    }

    /// Ends the item's recording, which keeps what it received, or its wait for the stream.
    pub(crate) fn finish(&self, item: ItemId) {
        self.change(|state| {
            state.finish.insert(item, None);
            if let Some(active) = state.active.get(&item) {
                active.control.finish();
            }
        });
    }

    /// Makes the supervisor probe the item's stream at once, since a save just found it live,
    /// signed in when the save was.
    pub(crate) fn airs(&self, item: ItemId, signed_in: bool) {
        self.change(|state| {
            let watch = state.watches.entry(item).or_default();
            watch.airs = Some(Timestamp::now());
            watch.verdict = None;
            watch.signed_in |= signed_in;
            watch.hold = None;
        });
    }

    /// Makes the supervisor look again, as after a new job.
    pub fn wake(&self) {
        self.change(|_| {});
    }

    fn change(&self, update: impl FnOnce(&mut Shared)) {
        let mut state = lock(&self.state);
        update(&mut state);
        state.generation += 1;
        self.changed.notify_all();
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// Waits until `until`, at most [`LONGEST_WAIT`], or until something changes after `seen`.
    fn wait(&self, seen: u64, until: Option<Timestamp>) {
        let wait = until.map_or(LONGEST_WAIT, |until| {
            Duration::try_from(Timestamp::now().duration_until(until))
                .unwrap_or_default()
                .min(LONGEST_WAIT)
        });
        let deadline = Instant::now() + wait;
        let mut state = lock(&self.state);
        while state.generation == seen && !self.is_stopping() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .expect("mutex poisoned")
                .0;
        }
    }

    /// Keeps the state of an open job and sends it to every listener.
    fn emit(&self, item: ItemId, state: RecordingStateDto) {
        {
            let mut shared = lock(&self.state);
            if state.is_open() {
                shared.states.insert(item, state.clone());
            } else {
                shared.states.remove(&item);
            }
        }
        let event = RecordingDto { item, state };
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Updates the state of a running recording.
    fn update(&self, item: ItemId, change: impl FnOnce(&mut RecordingStateDto)) {
        let state = {
            let mut shared = lock(&self.state);
            let Some(state) = shared.states.get_mut(&item) else {
                return;
            };
            change(state);
            state.clone()
        };
        self.emit(item, state);
    }
}

/// Has the recorder take up `job`, the open recording of an item that the person saves. One that
/// waits for a stream listed as live probes it soon. Its states arrive on every live subscriber. The
/// caller still holds the Workspace's lock under which it queued the job. [`cancel`] runs under that
/// lock too, so the later of the two presses counts.
pub fn asked(recorder: &Recorder, job: &Job) {
    // One whose end could not be written is still running in the queue, and the press lifts its
    // hold too.
    if job.state == queue::State::Waiting {
        diagnostics::queued(job);
        let known = lock(&recorder.state).states.contains_key(&job.item);
        if !known {
            let waiting = RecordingStateDto::Waiting {
                next: None,
                said: None,
            };
            recorder.emit(job.item, waiting);
        }
    }
    recorder.change(|state| {
        let watch = state.watches.entry(job.item).or_default();
        watch.asked = Some(Timestamp::now());
        watch.hold = None;
        // A cancel whose end could not be written gives way to the press.
        let ends = (state.active.get(&job.item))
            .is_some_and(|active| !active.ended.load(Ordering::Relaxed));
        if !ends {
            state.finish.remove(&job.item);
        }
    });
}

/// Ends the item's recording, keeping what it received, or its wait for the stream. The caller
/// holds the Workspace's lock, so the job is still open when told to end.
pub fn cancel(workspace: &Workspace, recorder: &Recorder, item: ItemId) -> queue::Result<()> {
    let job = workspace.job(item, Purpose::Record)?;
    if job.is_some_and(|job| job.state.is_open()) {
        recorder.finish(item);
    }
    Ok(())
}

/// The state of every open recording and of every stream that a recording waits for.
#[tauri::command]
#[specta::specta]
pub async fn live_recordings(
    opened: State<'_, Opened>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<Vec<RecordingDto>, String> {
    let recorder = recorder.inner().clone();
    blocking(opened, move |library| {
        let (jobs, hidden) = {
            let workspace = lock(&library.workspace);
            live_jobs::open(&workspace)
                .and_then(|jobs| Ok((jobs, workspace.hidden()?)))
                .map_err(|error| error.to_string())?
        };
        let jobs: Vec<Job> = (jobs.into_iter())
            .filter(|job| !recording::held(&library, job, &hidden))
            .collect();
        let state = lock(&recorder.state);
        Ok(jobs
            .iter()
            .map(|job| RecordingDto {
                item: job.item,
                state: state
                    .states
                    .get(&job.item)
                    .cloned()
                    .unwrap_or(RecordingStateDto::Waiting {
                        next: None,
                        said: None,
                    }),
            })
            .collect())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_live_events(
    on_event: Events<RecordingDto>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<(), String> {
    lock(&recorder.listeners).push(on_event);
    Ok(())
}
