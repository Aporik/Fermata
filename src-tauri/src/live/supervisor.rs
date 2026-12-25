//! The supervisor thread: probes each waiting job's stream when its cadence says, and starts a
//! recording once a probe says live.

use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use fermata_core::archive::ItemId;
use fermata_core::diagnostics::{LiveVerdict, RecordingEvent};
use fermata_core::live::jobs as live_jobs;
use fermata_core::live::{self, Airing, BroadcastTime, Control, Pace, watch};
use fermata_core::queue::{self, Job};
use fermata_core::youtube::catalog::Broadcast;
use jiff::{SignedDuration, Timestamp};

use super::plan::{self, After, Outcome, Plan, Watch};
use super::recording::{Context, Pages, Stream, has_parts, held, record};
use super::{Active, Recorder, RecordingStateDto, Shared};
use crate::media::{Library, lock};

/// How long the supervisor waits after a Workspace error, or for a disconnected Archive.
pub(super) const RETRY: SignedDuration = SignedDuration::from_mins(1);

/// What one look at the open `record` jobs calls for.
#[derive(Default)]
pub(super) struct Look {
    /// The probe that goes first.
    pub(super) due: Option<Due>,
    pub(super) ends: Vec<(Job, Outcome)>,
    /// When to look again.
    wake: Option<Timestamp>,
}

/// A job whose stream is due for a probe.
pub(super) struct Due {
    at: Timestamp,
    pub(super) job: Job,
    watch: Watch,
    /// The stream should be on air, and nothing asked it yet.
    first: bool,
    /// An earlier run left parts, and nothing asked its stream yet.
    resumes: bool,
}

impl Due {
    /// The interrupted recordings go first, then the one that has been due longest. One that was
    /// asked waits its turn, so a stream that stays offline holds back no other.
    fn order(&self) -> (bool, Timestamp) {
        (!self.resumes, self.at)
    }
}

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

    /// Looks at every open `record` job once, concludes those that are over, and probes the one that
    /// goes first. Returns when to look again.
    fn step(
        self: &Arc<Self>,
        library: &Arc<Library>,
        context: &Arc<Context>,
    ) -> queue::Result<Option<Timestamp>> {
        let look = self.look(library, Timestamp::now())?;
        for (job, outcome) in look.ends {
            self.conclude_apart(library, context, &job, outcome);
        }
        if let Some(due) = look.due {
            self.probe(library, context, &due);
            // Probing took a pacer slot, so everything is looked at again.
            return Ok(Some(Timestamp::now()));
        }
        Ok(look.wake)
    }

    /// Plans every open `record` job once.
    pub(super) fn look(&self, library: &Library, now: Timestamp) -> queue::Result<Look> {
        let (mut jobs, hidden) = {
            let workspace = lock(&library.workspace);
            (live_jobs::open(&workspace)?, workspace.hidden()?)
        };
        // A cancel still ends the job of a hidden item.
        let finish = lock(&self.state).finish.clone();
        jobs.retain(|job| finish.contains_key(&job.item) || !held(library, job, &hidden));
        self.forget(&jobs);
        let mut look = Look::default();
        let again = |look: &mut Look, at: Timestamp| {
            look.wake = Some(look.wake.map_or(at, |wake| wake.min(at)));
        };
        for job in jobs {
            let item = job.item;
            if self.is_stopping() {
                return Ok(Look::default());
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
                    look.ends.push((job, Outcome::Finished));
                } else {
                    again(&mut look, at);
                }
                continue;
            }
            let parts = has_parts(library, item);
            let job = live_jobs::watched(&mut lock(&library.workspace), job, now)?;
            let (broadcast, noted) = {
                let workspace = lock(&library.workspace);
                let discovery = workspace.discovery(item)?;
                (
                    discovery.and_then(|discovery| discovery.broadcast),
                    workspace.dates_of(&[item])?.scheduled(item),
                )
            };
            let scheduled = noted.or(match broadcast {
                Some(Broadcast::Upcoming { scheduled }) => scheduled,
                _ => None,
            });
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
            match plan::plan(&job, broadcast.as_ref(), scheduled, parts, &watch, now) {
                Plan::Probe(at) if at <= now => {
                    self.waiting(item, Some(at), watch.verdict, now);
                    let unasked = watch.last.is_none();
                    let airs = parts
                        || broadcast == Some(Broadcast::Live)
                        || scheduled.is_some_and(|at| at <= now);
                    let due = Due {
                        at,
                        job,
                        watch,
                        first: unasked && airs,
                        resumes: unasked && parts,
                    };
                    if (look.due.as_ref()).is_none_or(|first| due.order() < first.order()) {
                        look.due = Some(due);
                    }
                }
                Plan::Probe(at) => {
                    again(&mut look, at);
                    self.waiting(item, Some(at), watch.verdict, now);
                }
                Plan::Wait => self.waiting(item, None, watch.verdict, now),
                Plan::Finish => {
                    look.ends.push((job, Outcome::Ended(live::Ended::Quiet)));
                }
                Plan::Miss(miss) => look.ends.push((job, Outcome::Missed(miss))),
            }
        }
        Ok(look)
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
        self.occupy(item, Arc::default(), move |recorder| {
            recorder.conclude(&library, &context, &job, &outcome);
        });
    }

    /// Has `work` hold the item on a thread of its own, unless the app quits. Then the next launch
    /// takes up the job.
    pub(super) fn occupy(
        self: &Arc<Self>,
        item: ItemId,
        control: Arc<Control>,
        work: impl FnOnce(&Self) + Send + 'static,
    ) {
        // Held until the thread is known, so quitting either sees it or keeps it from starting.
        let mut state = lock(&self.state);
        if self.is_stopping() {
            return;
        }
        // The person cancelled while the probe ran.
        if state.finish.contains_key(&item) {
            control.finish();
        }
        let active = self.spawn(control, work);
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
    fn probe(self: &Arc<Self>, library: &Arc<Library>, context: &Arc<Context>, due: &Due) {
        let job = &due.job;
        let Some(stream) = Stream::of(library, job.item) else {
            let failed = Outcome::Failed("the item has no YouTube video".into());
            self.conclude_apart(library, context, job, failed);
            return;
        };
        let Some((after, signed_in)) = self.ask(library, &context.pages, &stream, due) else {
            return;
        };
        match after {
            After::Record(airing) => self.begin(library, context, job, stream, airing, signed_in),
            After::End(ended) => {
                self.conclude_apart(library, context, job, Outcome::Ended(ended));
            }
            After::Again => {}
        }
    }

    /// Asks the stream's watch page and keeps what it said. Returns what that leads to, and whether
    /// the next request signs in. `None` once the wait for a slot was cancelled.
    pub(super) fn ask(
        &self,
        library: &Library,
        pages: &Pages,
        stream: &Stream,
        due: &Due,
    ) -> Option<(After, bool)> {
        let (item, watch) = (due.job.item, &due.watch);
        let asked = Timestamp::now();
        // A cancel while the probe waits for a slot ends the wait, and the next step the job.
        let stopped = || self.is_stopping() || lock(&self.state).finish.contains_key(&item);
        let pace = if due.first { Pace::First } else { Pace::Paced };
        let probed = (pages.prober).probe(&stream.video, watch.signed_in, pace, &stopped)?;
        pages.log(&probed, item, stream, asked);
        // Before a recording starts, so the list it reloads dates the item by its start.
        if let Some(time) = probed.status.broadcast_time() {
            note_broadcast(library, item, time);
        }
        let verdict = LiveVerdict::from(&probed.status);
        if watch.verdict != Some(verdict) {
            record(item, RecordingEvent::Probe { verdict });
        }
        let signed_in = plan::signs_in(&probed.status, watch.signed_in, pages.is_signed_in());
        if let Some(kept) = lock(&self.state).watches.get_mut(&item) {
            kept.probed(watch, probed.start, verdict, signed_in);
        }
        Some((plan::after(&probed.status, watch.verdict), signed_in))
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
        let (library, context, job) = (library.clone(), context.clone(), job.clone());
        self.occupy(item, control.clone(), move |recorder| {
            recorder.run(&library, &context, &job, &stream, target, &control);
        });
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
