//! Polling and the job queue, which keep running while an Archive is open.
//!
//! One thread steps the [`Monitor`], which polls channels and lets their rules queue new items while
//! automation is on, and reads the watch pages of promotions always. Another runs queued jobs one at a time whether automation is on or not, two more
//! run chat replays beside it, one for each request context, a fourth runs setlist checks, and a
//! fifth looks up unmatched setlist songs on MusicBrainz while automation is on. All share the anonymous InnerTube context's backoff with the
//! [`Recorder`]'s probes, and the monitor and setlist checks share the InnerTube pacer with them. The monitor keeps the RSS context's backoff, and
//! [`SignedIn`] holds the signed-in context's.

mod musicbrainz;
mod notice;
mod playlists;
mod posts;
mod setlists;

use std::mem;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fermata_core::channels;
use fermata_core::diagnostics::{App, Event, Promotion, Run, StepOutcome};
use fermata_core::monitor::{Mode, Monitor, Stepped};
use fermata_core::promotion;
use fermata_core::queue::{self, Context, Outcome, Purpose};
use fermata_core::youtube::account::Account as SaveAccount;
use fermata_core::youtube::catalog::Http;
use fermata_core::youtube::catalog::members::SignedIn;
use fermata_core::youtube::download::FailureReason;
use fermata_core::youtube::{Backoff, Pacer};
use jiff::{SignedDuration, Timestamp};
use tauri::{AppHandle, Manager, State};

use crate::account::{Account, Signing};
use crate::channels::{ChannelRuntime, ScanEventDto};
use crate::diagnostics;
use crate::live::Recorder;
use crate::media::{Library, lock};
use crate::tools::YtDlp;
use crate::youtube::download::Downloads;

/// A step that wakes this much later than planned slept through it, so every source catches up.
const SLEPT: SignedDuration = SignedDuration::from_mins(2);
/// How long a thread waits after a Workspace error before it tries again.
const RETRY: SignedDuration = SignedDuration::from_mins(1);
/// How often a thread looks for a disconnected Archive to return.
const RECONNECT: SignedDuration = SignedDuration::from_secs(30);
/// How long the `info.json` reader waits at most before it looks for new files.
const INFOS: SignedDuration = SignedDuration::from_mins(1);
/// The longest single wait, so time asleep, which a wait may not count, delays nothing long.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// How often the trash is swept for versions discarded 7 days ago, and stalled promotions resume.
const TRASH_SWEEP: SignedDuration = SignedDuration::from_hours(1);

#[derive(Default)]
pub struct Background {
    state: Mutex<Shared>,
    changed: Condvar,
    backoff: Arc<Mutex<Backoff>>,
    /// The InnerTube pacer, which the monitor shares with live probes.
    pacer: Arc<Pacer>,
    /// Background requests sent since launch.
    requests: AtomicU64,
    /// The app is quitting, so a cancelled job stays queued.
    stopping: AtomicBool,
    /// The job runner and the chat runners.
    jobs: Mutex<Vec<JoinHandle<()>>>,
    recorder: std::sync::OnceLock<std::sync::Weak<Recorder>>,
}

/// Whether `stepped` may have changed what the recorder reads: which recordings are queued, and
/// each stream's broadcast state. A poll that failed may have recorded some of its page first.
fn wakes_recorder(stepped: &Stepped) -> bool {
    !stepped.queued.is_empty()
        || stepped.ran.as_ref().is_some_and(|ran| {
            stepped.error.is_some()
                || (ran.page.as_ref()).is_some_and(|page| !page.sightings.is_empty())
        })
}

fn combine_wake(first: Option<Timestamp>, post: posts::Work) -> Option<Option<Timestamp>> {
    match post {
        posts::Work::Ran => None,
        posts::Work::Wait(second) => Some(match (first, second) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }),
    }
}

/// Follows whether the Archive went away between two looks of the monitor, whichever thread saw it.
/// The recorder waits up to a minute for a disconnected Archive, and nothing else tells it of the
/// return.
#[derive(Default)]
struct Outages {
    /// The last look found it gone.
    away: bool,
    /// [`Library::drops`] when a look last found it there.
    drops: u64,
}

impl Outages {
    /// Looks at the Archive. `None` while it is gone, else whether it was away since the last look
    /// that found it there, or since it was opened.
    fn look(&mut self, library: &Library) -> Option<bool> {
        if !library.refresh_connection() {
            self.away = true;
            return None;
        }
        let drops = library.drops();
        let dropped = mem::replace(&mut self.drops, drops) != drops;
        Some(mem::take(&mut self.away) || dropped)
    }
}

#[derive(Default)]
struct Shared {
    library: Option<Arc<Library>>,
    automation: bool,
    mode: Mode,
    /// Changes with every change above, so a waiting thread looks again.
    generation: u64,
}

impl Background {
    /// Starts both threads for `library`, the Archive this run opened.
    pub fn start(app: &AppHandle, library: Arc<Library>) {
        let background = app.state::<Arc<Self>>().inner().clone();
        diagnostics::archive(lock(&library.archive).id());
        let automation = lock(&library.workspace).automation().unwrap_or(false);
        diagnostics::emit(Event::App(App::Automation { on: automation }));
        if let Err(error) = queue::recover(&mut lock(&library.workspace), Timestamp::now()) {
            eprintln!("queue: {error}");
        }
        if let Err(error) = lock(&library.workspace).recover_post_image_jobs(Timestamp::now()) {
            eprintln!("post_images: {error}");
        }
        background.change(|state| {
            state.library = Some(library.clone());
            state.automation = automation;
        });
        let runtime = app.state::<Arc<ChannelRuntime>>().inner().clone();
        let downloads = app.state::<Arc<Downloads>>().inner().clone();
        let signed_in = app.state::<Arc<SignedIn>>().inner().clone();
        let _ = background
            .recorder
            .set(Arc::downgrade(&app.state::<Arc<Recorder>>()));
        let followers = background.clone();
        let active = library.clone();
        let saves = downloads.clone();
        let publishers = runtime.clone();
        thread::spawn(move || followers.follow(&active, &saves, &publishers));
        let monitor = background.clone();
        let monitor_runtime = runtime.clone();
        let infos_runtime = runtime.clone();
        let queued = downloads.clone();
        let handle = app.clone();
        thread::spawn(move || monitor.poll(&handle, &monitor_runtime, &queued, &signed_in));
        let yt_dlp = app.state::<Arc<YtDlp>>().inner().clone();
        let account = app.state::<Arc<Account>>().inner().clone();
        let signed_in = app.state::<Arc<SignedIn>>().inner().clone();
        let jobs = background.clone();
        let setlist_account = account.clone();
        let setlist_signed_in = signed_in.clone();
        let mut runners = Vec::new();
        for context in [Context::Anonymous, Context::SignedIn] {
            let chats = background.clone();
            let (downloads, account) = (downloads.clone(), account.clone());
            let signed_in = signed_in.clone();
            runners.push(thread::spawn(move || {
                chats.run_chats(context, &downloads, &account, &signed_in);
            }));
        }
        runners.push(thread::spawn(move || {
            jobs.run_jobs(&runtime, &downloads, &yt_dlp, &account, &signed_in)
        }));
        *lock(&background.jobs) = runners;
        let setlists = background.clone();
        let signing: Arc<dyn SaveAccount + Send> = Arc::new(Signing::new(app));
        thread::spawn(move || {
            setlists.run_setlists(&setlist_account, &signing, &setlist_signed_in);
        });
        let infos = background.clone();
        let read = library.clone();
        thread::spawn(move || infos.read_infos(&read, &infos_runtime));
        let lookups = background.clone();
        thread::spawn(move || lookups.run_musicbrainz());
        let recorder = app.state::<Arc<Recorder>>().inner().clone();
        crate::chat::pictures::start(library.clone(), background.backoff.clone());
        crate::music::detection::start(app, &library);
        crate::language::translator::start(app, &library);
        recorder.start(app, &background, library);
    }

    /// The InnerTube pacer and the anonymous InnerTube context's backoff, which live probes
    /// share with the monitor.
    pub fn innertube(&self) -> (Arc<Pacer>, Arc<Mutex<Backoff>>) {
        (self.pacer.clone(), self.backoff.clone())
    }

    /// Whether the window is open or the app runs in the tray.
    pub fn mode(&self) -> Mode {
        lock(&self.state).mode
    }

    pub fn automation(&self) -> bool {
        lock(&self.state).automation
    }

    pub fn requests(&self) -> u64 {
        self.requests.load(Ordering::Relaxed)
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// Stops claiming jobs. A job that quitting cancels stays queued for the next launch. Call
    /// [`Self::join`] after cancelling the running save.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        self.wake();
    }

    /// Waits until the queue has recorded how the running jobs ended.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn join(&self) {
        let jobs = mem::take(&mut *lock(&self.jobs));
        for jobs in jobs {
            let _ = jobs.join();
        }
    }

    /// Polls at the rates of `mode` from now on.
    #[cfg_attr(test, expect(dead_code, reason = "only the tray calls it"))]
    pub fn set_mode(&self, mode: Mode) {
        self.change(|state| {
            if state.mode != mode {
                diagnostics::emit(Event::App(App::Window {
                    shown: mode == Mode::Foreground,
                }));
            }
            state.mode = mode;
        });
        self.pacer.set_mode(mode);
    }

    /// Makes both threads look again, such as after a subscription or a new job.
    pub fn wake(&self) {
        self.change(|_| {});
    }

    fn change(&self, update: impl FnOnce(&mut Shared)) {
        let mut state = lock(&self.state);
        update(&mut state);
        state.generation += 1;
        self.changed.notify_all();
    }

    /// Waits until `until` or until something changes after `seen`.
    fn wait(&self, seen: u64, until: Option<Timestamp>) {
        let mut state = lock(&self.state);
        // A stop between a thread's check and its snapshot would otherwise go unseen.
        while state.generation == seen && !self.is_stopping() {
            let timeout = match until {
                None => LONGEST_WAIT,
                Some(until) => match Timestamp::now().duration_until(until) {
                    left if left.is_positive() => Duration::try_from(left)
                        .unwrap_or_default()
                        .min(LONGEST_WAIT),
                    _ => return,
                },
            };
            state = self
                .changed
                .wait_timeout(state, timeout)
                .expect("mutex poisoned")
                .0;
        }
    }

    fn snapshot(&self) -> (MutexGuard<'_, Shared>, u64) {
        let state = lock(&self.state);
        let generation = state.generation;
        (state, generation)
    }

    /// Reads what tags and a channel's tabs need of saved `info.json` files, soon after each save.
    fn read_infos(&self, library: &Library, runtime: &ChannelRuntime) {
        while !self.is_stopping() {
            let (state, generation) = self.snapshot();
            drop(state);
            if library.refresh_connection() {
                match channels::read_infos(&library.archive, &library.workspace, || {
                    self.is_stopping()
                }) {
                    Ok(changed) => {
                        for channel_id in changed {
                            runtime.emit(ScanEventDto::Discovered { channel_id });
                        }
                    }
                    Err(error) => eprintln!("infos: {error}"),
                }
            }
            self.wait(generation, Some(Timestamp::now() + INFOS));
        }
    }

    fn poll(
        &self,
        app: &AppHandle,
        runtime: &Arc<ChannelRuntime>,
        downloads: &Downloads,
        signed_in: &SignedIn,
    ) {
        let recorder = app.state::<Arc<Recorder>>().inner().clone();
        let mut transport = Http::default();
        let mut monitor: Option<Monitor> = None;
        let mut planned: Option<Timestamp> = None;
        let mut paused = false;
        let mut outages = Outages::default();
        loop {
            let (state, generation) = self.snapshot();
            let library = state.library.clone();
            let (automatic, mode) = (state.automation, state.mode);
            drop(state);
            let Some(library) = library else {
                self.wait(generation, None);
                continue;
            };
            // Turning automation on again polls each source once.
            paused |= !automatic;
            let now = Timestamp::now();
            let Some(returned) = outages.look(&library) else {
                // Collection waits, and polls every source once the Archive returns.
                paused = true;
                self.wait(generation, Some(now + RECONNECT));
                continue;
            };
            let monitor = monitor.get_or_insert_with(|| {
                self.pacer.set_mode(mode);
                Monitor::with_pacer(self.pacer.clone())
            });
            if monitor.mode() != mode {
                monitor.set_mode(mode, now);
            }
            monitor.set_automatic(automatic);
            let slept = planned.is_some_and(|planned| planned + SLEPT < now);
            let catches_up = automatic && (mem::take(&mut paused) || slept);
            if catches_up {
                monitor.catch_up(now);
            }
            // A poll that changes no sighting would not wake it.
            if catches_up || returned {
                recorder.wake();
            }
            let stepped = monitor.step(
                now,
                &mut transport,
                &library.archive,
                &library.workspace,
                &self.backoff,
                signed_in,
                |id| runtime.claim(&library, id),
            );
            let wakes_recorder = wakes_recorder(&stepped);
            if let Some(ran) = &stepped.ran {
                diagnostics::polled(ran, stepped.error.as_ref(), mode, now);
            }
            if let Some(probed) = &stepped.probed {
                diagnostics::probed(probed, stepped.error.as_ref(), now);
                self.requests.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(ran) = stepped.ran {
                self.requests.fetch_add(1, Ordering::Relaxed);
                if let Some(url) = ran.page.as_ref().and_then(|page| page.avatar.as_deref()) {
                    runtime.save_avatar(&library, ran.channel, ran.source(), url);
                }
                if matches!(
                    ran.task,
                    fermata_core::monitor::Task::Poll {
                        poll: fermata_core::monitor::Poll::Posts
                            | fermata_core::monitor::Poll::PostsMembers,
                        ..
                    } | fermata_core::monitor::Task::Sweep {
                        sweep: fermata_core::monitor::Sweep::Posts
                            | fermata_core::monitor::Sweep::PostsMembers,
                        ..
                    }
                ) {
                    // Wake the job runner in case a post left a pending image to retry.
                    self.wake();
                }
                if !ran.found.is_empty() {
                    notice::announce(app, &lock(&library.archive), &ran.found);
                }
                // A listing that only changed a stream's state or schedule changes its card.
                if (ran.page.as_ref()).is_some_and(|page| {
                    page.created + page.updated > 0
                        || !page.new.is_empty()
                        || !page.sightings.is_empty()
                }) {
                    runtime.emit(ScanEventDto::Discovered {
                        channel_id: ran.channel,
                    });
                }
            }
            if let Some(error) = stepped.error {
                eprintln!("monitor: {error}");
            }
            if wakes_recorder {
                recorder.wake();
            }
            if !stepped.queued.is_empty() {
                stepped.queued.iter().for_each(diagnostics::queued);
                downloads.ended_all(&library, stepped.queued);
                self.wake();
            }
            if let Some(probed) = &stepped.probed {
                downloads.promotion_changed(&library, probed.item);
            }
            planned = stepped.wake;
            self.wait(generation, stepped.wake);
        }
    }

    /// Runs due jobs one at a time. When the yt-dlp that saves run changes, every job that last
    /// failed as outdated gets its extra attempt. When the account's session changes, jobs that
    /// waited for a sign-in run again. Promotions wait while the Archive was opened without
    /// ffmpeg. Saves sent with the account's cookies share `signed_in`'s backoff.
    fn run_jobs(
        &self,
        runtime: &Arc<ChannelRuntime>,
        downloads: &Arc<Downloads>,
        yt_dlp: &Arc<YtDlp>,
        account: &Arc<Account>,
        signed_in: &Arc<SignedIn>,
    ) {
        let resolved = || yt_dlp.resolve().map(|used| used.path.clone());
        let mut tool: Option<PathBuf> = resolved();
        let mut session = None;
        let mut swept: Option<Timestamp> = None;
        let mut posts = posts::Runner::default();
        while !self.is_stopping() {
            let (state, generation) = self.snapshot();
            let library = state.library.clone();
            drop(state);
            let Some(library) = library else {
                self.wait(generation, None);
                continue;
            };
            if !library.refresh_connection() {
                // Jobs wait and spend nothing.
                self.wait(generation, Some(Timestamp::now() + RECONNECT));
                continue;
            }
            if swept.is_none_or(|at| at + TRASH_SWEEP <= Timestamp::now()) {
                swept = Some(Timestamp::now());
                sweep_trash(&library);
                // Work that reached a promotion just as its job finished.
                let resumed = promotion::resume(&mut lock(&library.workspace), Timestamp::now());
                if let Err(error) = resumed {
                    eprintln!("promotion: {error}");
                }
                match promotion::drop_saves(&mut lock(&library.workspace)) {
                    Ok(dropped) => downloads.dropped(dropped),
                    Err(error) => eprintln!("promotion: {error}"),
                }
            }
            let current = resolved();
            if current != tool {
                tool = current;
                if let Err(error) =
                    queue::tool_updated(&mut lock(&library.workspace), Timestamp::now())
                {
                    eprintln!("queue: {error}");
                }
            }
            let current = queue::Account::session(&**account);
            if session != Some(current) {
                session = Some(current);
                if let Err(error) = queue::account_changed(
                    &mut lock(&library.workspace),
                    &**account,
                    Timestamp::now(),
                ) {
                    eprintln!("queue: {error}");
                }
            }
            // A promotion cannot compare without ffmpeg, so it waits for an Archive opened with it.
            let held: &[Purpose] = if library.comparator.is_none() {
                &[Purpose::Promote]
            } else {
                &[]
            };
            let mut attempt = None;
            let next = queue::run_next(
                &library.workspace,
                &self.backoff,
                signed_in.backoff(),
                &**account,
                held,
                Timestamp::now,
                |job| {
                    let drops = library.drops();
                    let start = Timestamp::now();
                    let (outcome, used) = downloads.run(&library, yt_dlp, job)?;
                    let end = Timestamp::now();
                    let outcome = match outcome {
                        Outcome::Cancelled if self.is_stopping() => None,
                        // yt-dlp or Fermata failing to write to a vanished Archive looks like
                        // any other failure, so a disconnection during the attempt explains it.
                        Outcome::Failed { reason, .. }
                            if !matches!(
                                reason,
                                FailureReason::Limited | FailureReason::BotCheck
                            ) && (!library.refresh_connection() || library.drops() != drops) =>
                        {
                            Some(Outcome::Interrupted)
                        }
                        outcome => Some(outcome),
                    }?;
                    attempt = Some(Run {
                        start,
                        end,
                        yt_dlp: used.yt_dlp,
                        cookies: used.cookies,
                        bytes: used.bytes,
                        outcome: (&outcome).into(),
                    });
                    Some((outcome, used.context))
                },
            );
            match next {
                Ok(queue::Next::Ran(job)) => {
                    if let Some(run) = attempt.take() {
                        diagnostics::ran(&job, run);
                    }
                    downloads.ended(&library, job);
                    // A saved broadcast queued its chat replay for the chat runners.
                    self.wake();
                }
                Ok(queue::Next::Recording { save, record }) => {
                    if let Some(run) = attempt.take() {
                        diagnostics::ran(&save, run);
                    }
                    downloads.recording(&library, save, &record);
                }
                Ok(queue::Next::Abandoned(_)) => {}
                Ok(next @ (queue::Next::At(_) | queue::Next::Idle)) => {
                    let at = match next {
                        queue::Next::At(at) => Some(at),
                        _ => None,
                    };
                    let post_work = posts.step(self, &library, runtime, signed_in);
                    if let Some(wake) = combine_wake(at, post_work) {
                        self.wait(generation, wake);
                    }
                }
                Err(error) => {
                    eprintln!("queue: {error}");
                    self.wait(generation, Some(Timestamp::now() + RETRY));
                }
            }
        }
    }

    /// Runs due chat replays that start in `context`, one at a time, beside the job runner,
    /// whether automation is on or not. They wait while the Archive is disconnected, and spend
    /// nothing when it went away during an attempt. A chat replay that waited for a sign-in
    /// runs once the session changes, even while the job runner saves.
    fn run_chats(
        &self,
        context: Context,
        downloads: &Arc<Downloads>,
        account: &Arc<Account>,
        signed_in: &Arc<SignedIn>,
    ) {
        let mut session = None;
        while !self.is_stopping() {
            let (state, generation) = self.snapshot();
            let library = state.library.clone();
            drop(state);
            let Some(library) = library else {
                self.wait(generation, None);
                continue;
            };
            if !library.refresh_connection() {
                self.wait(generation, Some(Timestamp::now() + RECONNECT));
                continue;
            }
            let current = queue::Account::session(&**account);
            if session != Some(current) {
                session = Some(current);
                if let Err(error) = queue::account_changed(
                    &mut lock(&library.workspace),
                    &**account,
                    Timestamp::now(),
                ) {
                    eprintln!("queue: {error}");
                }
            }
            let mut attempt = None;
            let next = queue::run_chat(
                &library.workspace,
                &self.backoff,
                signed_in.backoff(),
                &**account,
                context,
                Timestamp::now,
                |job| {
                    let drops = library.drops();
                    let start = Timestamp::now();
                    let (outcome, used) = downloads.run_chat(&library, job)?;
                    let end = Timestamp::now();
                    let outcome = match outcome {
                        Outcome::Cancelled if self.is_stopping() => None,
                        Outcome::Failed { reason, .. }
                            if reason != FailureReason::ChatLimited
                                && (!library.refresh_connection() || library.drops() != drops) =>
                        {
                            Some(Outcome::Interrupted)
                        }
                        outcome => Some(outcome),
                    }?;
                    attempt = Some(Run {
                        start,
                        end,
                        yt_dlp: None,
                        cookies: used.cookies,
                        bytes: used.bytes,
                        outcome: (&outcome).into(),
                    });
                    Some((outcome, used.context))
                },
            );
            match next {
                Ok(queue::Next::Ran(job)) => {
                    if let Some(run) = attempt.take() {
                        diagnostics::ran(&job, run);
                    }
                    downloads.ended(&library, job);
                    // The job may start in the other context next time.
                    self.wake();
                }
                // Only a media save becomes a recording.
                Ok(queue::Next::Abandoned(_) | queue::Next::Recording { .. }) => {}
                Ok(queue::Next::At(at)) => self.wait(generation, Some(at)),
                Ok(queue::Next::Idle) => self.wait(generation, None),
                Err(error) => {
                    eprintln!("queue: {error}");
                    self.wait(generation, Some(Timestamp::now() + RETRY));
                }
            }
        }
    }

    fn set_automation(&self, on: bool) -> Result<(), String> {
        let library = lock(&self.state)
            .library
            .clone()
            .ok_or("no Archive is open")?;
        lock(&library.workspace)
            .set_automation(on)
            .map_err(|error| error.to_string())?;
        self.change(|state| state.automation = on);
        diagnostics::emit(Event::App(App::Automation { on }));
        Ok(())
    }
}

/// Deletes every discarded version whose 7 days have passed.
fn sweep_trash(library: &Library) {
    let mut archive = lock(&library.archive);
    let due = |archive: &fermata_core::archive::Archive| {
        let now = Timestamp::now();
        (archive.catalog().items.values())
            .filter(|entry| {
                entry.record.trash().iter().any(|trashed| {
                    (trashed.at.checked_add(fermata_core::archive::TRASH_KEPT))
                        .is_ok_and(|end| end <= now)
                })
            })
            .count()
    };
    let items = due(&archive);
    if items == 0 {
        return;
    }
    let deleted = archive.delete_expired_trash(Timestamp::now(), &mut lock(&library.workspace));
    let outcome = match deleted {
        Ok(_) => StepOutcome::Done,
        Err(error) => {
            eprintln!("trash: {error}");
            StepOutcome::Failed
        }
    };
    diagnostics::emit(Event::Promotion(Promotion::Trash { outcome, items }));
}

/// Turns background polling on or off, and returns the new state. A fresh Workspace starts off.
#[tauri::command]
#[specta::specta]
pub async fn set_automation(
    on: bool,
    background: State<'_, Arc<Background>>,
) -> Result<bool, String> {
    let background = background.inner().clone();
    tauri::async_runtime::spawn_blocking(move || background.set_automation(on).map(|()| on))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use fermata_core::archive::SourceId;
    use fermata_core::discovery::{Class, Recorded};
    use fermata_core::monitor::{Poll, Ran, Stepped, Task};
    use fermata_core::youtube::catalog::{Broadcast, Error, Page, Request, Sighted};
    use jiff::Timestamp;

    use super::{Outages, wakes_recorder};
    use crate::channels::tests::open;
    use crate::media::{Library, lock};

    fn polled(page: Option<Page>) -> Stepped {
        let ran = Ran {
            channel: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            task: Task::Poll {
                source: SourceId::youtube("UC0000000000000000000001"),
                poll: Poll::Live,
            },
            due: Timestamp::UNIX_EPOCH,
            took: Duration::ZERO,
            requests: 1,
            backoff_until: None,
            page,
            found: Vec::new(),
        };
        Stepped {
            wake: None,
            ran: Some(ran),
            error: None,
            queued: Vec::new(),
            probed: None,
        }
    }

    #[test]
    fn only_a_poll_that_changed_a_sighting_or_failed_wakes_the_recorder() {
        let mut page = Page {
            observed: 30,
            updated: 1,
            ..Page::default()
        };
        assert!(!wakes_recorder(&polled(Some(page.clone()))));
        assert!(!wakes_recorder(&polled(None)));
        page.sightings.push(Sighted {
            item: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
            title: "Synthetic".into(),
            published: None,
            recorded: Recorded {
                before: Some((Class::New, Some(Broadcast::Live))),
                class: Class::New,
                broadcast: None,
            },
        });
        assert!(wakes_recorder(&polled(Some(page))));

        // The page may have recorded some sightings before it failed.
        let mut failed = polled(None);
        failed.error = Some(Error::Response {
            request: Request::Watch {
                video: "video".into(),
            },
            reason: "damaged".into(),
        });
        assert!(wakes_recorder(&failed));
        // Without a poll nothing was recorded.
        failed.ran = None;
        assert!(!wakes_recorder(&failed));
    }

    #[test]
    fn the_monitor_learns_once_of_an_outage_that_any_thread_saw() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let root = dir.path().join("archive");
        // The marker goes away, as with an unplugged drive.
        let (marker, away) = (root.join("archive.json"), root.join("away.json"));
        let unplug = || fs::rename(&marker, &away).unwrap();
        let replug = || fs::rename(&away, &marker).unwrap();
        let mut outages = Outages::default();
        assert_eq!(outages.look(&library), Some(false));
        assert_eq!(outages.look(&library), Some(false));

        // Another thread saw it go and return.
        unplug();
        assert!(!library.refresh_connection());
        replug();
        assert!(library.refresh_connection());
        assert_eq!(outages.look(&library), Some(true));
        assert_eq!(outages.look(&library), Some(false));

        // Another thread saw it go, and the monitor finds it back.
        unplug();
        assert!(!library.refresh_connection());
        replug();
        assert_eq!(outages.look(&library), Some(true));
        assert_eq!(outages.look(&library), Some(false));

        // The monitor saw it gone.
        unplug();
        assert_eq!(outages.look(&library), None);
        replug();
        assert_eq!(outages.look(&library), Some(true));
        assert_eq!(outages.look(&library), Some(false));

        // It was away when the app opened it, and returned before the first look.
        let id = lock(&library.archive).id();
        drop(library);
        unplug();
        let library = Library::disconnected(&root, id, &dir.path().join("workspaces"));
        let library = library.unwrap().unwrap();
        replug();
        assert!(library.refresh_connection());
        let mut outages = Outages::default();
        assert_eq!(outages.look(&library), Some(true));
        assert_eq!(outages.look(&library), Some(false));
    }
}
