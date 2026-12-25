//! The supervisor thread: probes each waiting job's stream when its cadence says, and starts a
//! recording once a probe says live.

use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use fermata_core::archive::ItemId;
use fermata_core::diagnostics::{LiveVerdict, RecordingEvent};
use fermata_core::live::jobs as live_jobs;
use fermata_core::live::{self, Airing, BroadcastTime, Control, Pace, Probe, watch};
use fermata_core::queue::{self, Job};
use jiff::{SignedDuration, Timestamp};

use super::plan::{self, After, Outcome, Plan, Watch};
use super::recording::{Context, Stream, has_parts, held, log_probe, record};
use super::{Active, Recorder, RecordingStateDto, Shared};
use crate::media::{Library, lock};

/// How long the supervisor waits after a Workspace error, or for a disconnected Archive.
pub(super) const RETRY: SignedDuration = SignedDuration::from_mins(1);

impl Recorder {
    pub(super) fn supervise(self: &Arc<Self>, context: &Arc<Context>) {
        while !self.is_stopping() {
            let (library, generation) = {
                let state = lock(&self.state);
                (state.library.clone(), state.generation)
            };
            let Some(library) = library else {
                self.wait(generation, None);
                continue;
            };
            if !library.connected() {
                self.wait(generation, Some(Timestamp::now() + RETRY));
                continue;
            }
            self.reap(&library);
            let wake = self.step(&library, context).unwrap_or_else(|error| {
                eprintln!("live: {error}");
                Some(Timestamp::now() + RETRY)
            });
            self.wait(generation, wake);
        }
    }

    /// Runs `work` on a thread of its own, then has the supervisor reap it at once. A wake from
    /// within `work` would come too early, since the supervisor skips an item that is active. One
    /// from a destructor could abort the app, by locking what a panic of `work` just poisoned.
    pub(super) fn spawn(
        self: &Arc<Self>,
        control: Arc<Control>,
        work: impl FnOnce(&Self) + Send + 'static,
    ) -> Active {
        let ended = Arc::new(AtomicBool::new(false));
        let (recorder, over) = (self.clone(), ended.clone());
        let thread = thread::spawn(move || {
            let worked = panic::catch_unwind(AssertUnwindSafe(|| work(&recorder)));
            over.store(true, Ordering::Relaxed);
            recorder.wake();
            if let Err(panicked) = worked {
                // For the join, which tells the panic from an end.
                panic::resume_unwind(panicked);
            }
        });
        Active {
            control,
            ended,
            thread,
        }
    }

    /// Forgets recordings whose threads ended, and puts the job of one that panicked back to
    /// waiting.
    pub(super) fn reap(&self, library: &Library) {
        let ended: Vec<(ItemId, Active)> = {
            let mut state = lock(&self.state);
            let done: Vec<_> = state
                .active
                .iter()
                .filter(|(_, active)| active.ended.load(Ordering::Relaxed))
                .map(|(item, _)| *item)
                .collect();
            done.iter()
                .filter_map(|item| Some((*item, state.active.remove(item)?)))
                .collect()
        };
        for (item, active) in ended {
            if active.thread.join().is_err() {
                self.panicked(library, item);
            }
        }
    }

    /// Has a job whose thread panicked taken up again. A conclusion, which loses nothing by
    /// waiting, is tried again after [`RETRY`].
    fn panicked(&self, library: &Library, item: ItemId) {
        let (recorded, found) = {
            let state = lock(&self.state);
            let shown = state.states.get(&item);
            (
                matches!(shown, Some(RecordingStateDto::Recording { .. })),
                state.watches.get(&item).and_then(|watch| watch.found),
            )
        };
        let error = "its thread panicked";
        if recorded {
            return self.broke_off(library, item, error);
        }
        self.interrupted(library, item, error);
        let mut state = lock(&self.state);
        let watch = state.watches.entry(item).or_default();
        // A window that closed stays closed, so its parts are finalized without new probes.
        watch.found = found;
        watch.hold = Some(Timestamp::now() + RETRY);
    }

    /// Has a recording that a storage error or a panic ended taken up again at once, unless its
    /// last probe is too recent, since with DVR off the live playlist reaches back only about
    /// 30 seconds.
    pub(super) fn broke_off(&self, library: &Library, item: ItemId, error: &str) {
        self.interrupted(library, item, error);
        let mut state = lock(&self.state);
        let watch = state.watches.entry(item).or_default();
        // It may hold no part yet, which would open a window by itself.
        watch.airs = Some(Timestamp::now());
        watch.hold = Some(watch::soon(watch.last));
    }

    /// Looks at every open `record` job once, and probes the one that has been due longest.
    /// Returns when to look again.
    fn step(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
    ) -> queue::Result<Option<Timestamp>> {
        let now = Timestamp::now();
        let (mut jobs, hidden) = {
            let workspace = lock(&library.workspace);
            (live_jobs::open(&workspace)?, workspace.hidden()?)
        };
        // A cancel still ends the job of a hidden item.
        let finish = lock(&self.state).finish.clone();
        jobs.retain(|job| finish.contains_key(&job.item) || !held(library, job, &hidden));
        self.forget(&jobs);
        let mut wake: Option<Timestamp> = None;
        let mut due: Option<(Timestamp, Job, Watch)> = None;
        for job in jobs {
            let item = job.item;
            if self.is_stopping() {
                return Ok(None);
            }
            let finishes = {
                let mut state = lock(&self.state);
                if state.active.contains_key(&item) {
                    // It reads whether to finish once it ends.
                    continue;
                }
                state.finishes(item, now)
            };
            if let Some(at) = finishes {
                if at <= now {
                    self.conclude_apart(library, context, &job, Outcome::Finished);
                } else {
                    wake = Some(wake.map_or(at, |wake| wake.min(at)));
                }
                continue;
            }
            let parts = has_parts(library, item);
            let job = live_jobs::watched(&mut lock(&library.workspace), job, now)?;
            let broadcast = lock(&library.workspace)
                .discovery(item)?
                .and_then(|discovery| discovery.broadcast);
            let watch = {
                let mut state = lock(&self.state);
                let watch = state.watches.entry(item).or_default();
                if parts && watch.found.is_none() {
                    watch.found = Some(now);
                }
                if broadcast.is_some() {
                    watch.left = None;
                } else if watch.left.is_none() {
                    watch.left = Some(now);
                }
                watch.clone()
            };
            match plan::plan(&job, broadcast.as_ref(), parts, &watch, now) {
                Plan::Probe(at) if at <= now => {
                    self.waiting(item, Some(at), watch.verdict, now);
                    if due.as_ref().is_none_or(|(first, ..)| at < *first) {
                        due = Some((at, job, watch));
                    }
                }
                Plan::Probe(at) => {
                    wake = Some(wake.map_or(at, |wake| wake.min(at)));
                    self.waiting(item, Some(at), watch.verdict, now);
                }
                Plan::Wait => self.waiting(item, None, watch.verdict, now),
                Plan::Finish => {
                    self.conclude_apart(library, context, &job, Outcome::Ended(live::Ended::Quiet))
                }
                Plan::Miss(miss) => {
                    self.conclude_apart(library, context, &job, Outcome::Missed(miss));
                }
            }
        }
        if let Some((_, job, watch)) = due {
            self.probe(library, context, &job, &watch);
            // Probing took a pacer slot, so everything is looked at again.
            return Ok(Some(Timestamp::now()));
        }
        Ok(wake)
    }

    /// Forgets the waits whose job is no longer among `jobs`, as after the person hid the item.
    pub(super) fn forget(&self, jobs: &[Job]) {
        let gone: Vec<ItemId> = {
            let mut state = lock(&self.state);
            let Shared { states, active, .. } = &*state;
            let gone: Vec<_> = (states.iter())
                .filter(|(item, state)| {
                    matches!(state, RecordingStateDto::Waiting { .. })
                        && !active.contains_key(item)
                        && !jobs.iter().any(|job| job.item == **item)
                })
                .map(|(item, _)| *item)
                .collect();
            for item in &gone {
                state.watches.remove(item);
            }
            gone
        };
        for item in gone {
            self.emit(item, RecordingStateDto::Cancelled);
        }
    }

    /// Concludes a job that no recording holds on a thread of its own, since finalizing its
    /// parts can take minutes.
    fn conclude_apart(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
        job: &Job,
        outcome: Outcome,
    ) {
        let (library, context, job) = (library.clone(), context.clone(), job.clone());
        let item = job.item;
        let mut state = lock(&self.state);
        if self.is_stopping() {
            return;
        }
        let active = self.spawn(Arc::default(), move |recorder| {
            recorder.conclude(&library, &context, &job, &outcome);
        });
        state.active.insert(item, active);
    }

    fn waiting(
        &self,
        item: ItemId,
        next: Option<Timestamp>,
        said: Option<LiveVerdict>,
        now: Timestamp,
    ) {
        let state = RecordingStateDto::waiting(next, said, now);
        if lock(&self.state).states.get(&item) != Some(&state) {
            self.emit(item, state);
        }
    }

    /// Probes a waiting job's stream once, and starts its recording when it is live.
    fn probe(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
        job: &Job,
        watch: &Watch,
    ) {
        let item = job.item;
        let Some(stream) = Stream::of(library, item) else {
            let failed = Outcome::Failed("the item has no YouTube video".into());
            self.conclude_apart(library, context, job, failed);
            return;
        };
        let due = Timestamp::now();
        // A cancel while the probe waits for a slot ends the wait, and the next step the job.
        let stopped = || self.is_stopping() || lock(&self.state).finish.contains_key(&item);
        let Some(probed) =
            context
                .prober
                .probe(&stream.video, watch.signed_in, Pace::Paced, &stopped)
        else {
            return;
        };
        log_probe(context, &probed, item, &stream, due);
        // Before a recording starts, so the list it reloads dates the item by its start.
        if let Some(time) = probed.status.broadcast_time() {
            note_broadcast(library, item, time);
        }
        let verdict = LiveVerdict::from(&probed.status);
        if watch.verdict != Some(verdict) {
            record(item, RecordingEvent::Probe { verdict });
        }
        let signed_in = plan::signs_in(&probed.status, watch.signed_in, context.is_signed_in());
        if let Some(kept) = lock(&self.state).watches.get_mut(&item) {
            kept.probed(watch, probed.start, verdict, signed_in);
        }
        match plan::after(&probed.status, watch.verdict) {
            After::Record(airing) => self.begin(library, context, job, stream, airing, signed_in),
            After::End(ended) => {
                self.conclude_apart(library, context, job, Outcome::Ended(ended));
            }
            After::Again => {}
        }
    }

    /// Starts recording a stream that a probe just found live.
    fn begin(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
        job: &Job,
        stream: Stream,
        airing: Airing,
        signed_in: bool,
    ) {
        let item = job.item;
        let (folder, pin) = match lock(&library.archive).pin_folder(item) {
            Ok((folder, pin)) => (folder.join(live::part::FOLDER), pin),
            Err(error) => {
                eprintln!("live: {error}");
                return;
            }
        };
        // The person may have hidden the item while the probe ran.
        let hidden = lock(&library.workspace).hidden();
        match hidden {
            Ok(hidden) if held(library, job, &hidden) => return,
            Ok(_) => {}
            Err(error) => {
                eprintln!("live: {error}");
                return;
            }
        }
        match live_jobs::running(&mut lock(&library.workspace), item) {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(error) => {
                eprintln!("live: {error}");
                return;
            }
        }
        // A relaunch resumes the recording with the parts it had, so it started with them.
        let started = live::part::began(&folder).unwrap_or_else(Timestamp::now);
        let delay = airing
            .start
            .map(|start| start.duration_until(started).as_secs());
        record(
            item,
            RecordingEvent::Start {
                dvr: airing.dvr,
                seconds: delay,
                signed_in,
            },
        );
        self.emit(
            item,
            RecordingStateDto::Recording {
                started: started.to_string(),
                delay,
                part: 0,
                bytes: 0,
                gaps: Vec::new(),
                signed_in,
            },
        );
        library.detection.prefetch(library);
        let target = live::Target {
            item,
            video: stream.video.clone(),
            folder,
            pin,
            signed_in,
            airing,
        };
        let control = Arc::new(Control::default());
        let active = {
            let (library, context, job) = (library.clone(), context.clone(), job.clone());
            self.spawn(control.clone(), move |recorder| {
                recorder.run(&library, &context, &job, &stream, target, &control);
            })
        };
        let mut state = lock(&self.state);
        // A recording that starts as the app quits stops at once, and the next launch resumes it.
        if self.is_stopping() {
            drop(state);
            active.control.stop();
            let _ = active.thread.join();
            return;
        }
        // The person cancelled while the probe ran.
        if state.finish.contains_key(&item) {
            active.control.finish();
        }
        state.active.insert(item, active);
    }
}

/// Keeps a schedule in the Workspace, and an actual start in the item's record, where the first
/// one stays.
fn note_broadcast(library: &Library, item: ItemId, time: BroadcastTime) {
    match time {
        BroadcastTime::Scheduled(at) => {
            if let Err(error) = lock(&library.workspace).note_schedule(item, at) {
                eprintln!("live: {error}");
            }
        }
        BroadcastTime::Started(at) => {
            let mut archive = lock(&library.archive);
            match archive.keep_started(item, at, &mut lock(&library.workspace)) {
                Ok(kept) if kept != at => {
                    eprintln!("live: {item} started at {at}, but its record keeps {kept}");
                }
                Ok(_) => {}
                Err(error) => eprintln!("live: {error}"),
            }
        }
    }
}
