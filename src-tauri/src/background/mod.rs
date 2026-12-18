//! Polling and the job queue, which keep running while an Archive is open.
//!
//! One thread steps the [`Monitor`] while automation is on, which also lets channel rules queue
//! new items. Another runs queued jobs one at a time whether automation is on or not. Both share
//! the anonymous InnerTube context's backoff with the [`Recorder`]'s probes, and the monitor
//! shares the InnerTube pacer with them. The monitor keeps the RSS context's backoff, and
//! [`SignedIn`] holds the signed-in context's.

mod notice;
mod playlists;

use std::mem;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fermata_core::archive::SourceId;
use fermata_core::diagnostics::{App, Event, Promotion, Run, StepOutcome};
use fermata_core::monitor::{Mode, Monitor};
use fermata_core::promotion;
use fermata_core::queue::{self, Outcome, Purpose};
use fermata_core::youtube::catalog::members::{SignedBrowse, SignedIn};
use fermata_core::youtube::catalog::{Http, Request, Transport};
use fermata_core::youtube::download::FailureReason;
use fermata_core::youtube::posts::collect::{
    BrowseRequest, ImageJobNext, PageScan, run_next_image_job,
};
use fermata_core::youtube::posts::http::HttpImages;
use fermata_core::youtube::{Backoff, Pacer};
use jiff::{SignedDuration, Timestamp};
use tauri::{AppHandle, Manager, State};

use crate::account::Account;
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
    jobs: Mutex<Option<JoinHandle<()>>>,
    recorder: std::sync::OnceLock<std::sync::Weak<Recorder>>,
}

enum PostWork {
    Ran,
    Wait(Option<Timestamp>),
}

fn combine_wake(first: Option<Timestamp>, post: PostWork) -> Option<Timestamp> {
    match post {
        PostWork::Ran => None,
        PostWork::Wait(second) => match (first, second) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        },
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
        thread::spawn(move || followers.follow(&active, &saves));
        let monitor = background.clone();
        let queued = downloads.clone();
        let handle = app.clone();
        thread::spawn(move || monitor.poll(&handle, &runtime, &queued, &signed_in));
        let yt_dlp = app.state::<Arc<YtDlp>>().inner().clone();
        let account = app.state::<Arc<Account>>().inner().clone();
        let signed_in = app.state::<Arc<SignedIn>>().inner().clone();
        let jobs = background.clone();
        *lock(&background.jobs) = Some(thread::spawn(move || {
            jobs.run_jobs(&downloads, &yt_dlp, &account, &signed_in)
        }));
        let recorder = app.state::<Arc<Recorder>>().inner().clone();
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

    /// Waits until the queue has recorded how the running job ended.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn join(&self) {
        let jobs = lock(&self.jobs).take();
        if let Some(jobs) = jobs {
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
        loop {
            let (state, generation) = self.snapshot();
            let library = state.library.clone().filter(|_| state.automation);
            let mode = state.mode;
            drop(state);
            let Some(library) = library else {
                // Turning automation on again polls each source once.
                paused = true;
                self.wait(generation, None);
                continue;
            };
            let now = Timestamp::now();
            if !library.refresh_connection() {
                // Collection waits, and polls every source once the Archive returns.
                paused = true;
                self.wait(generation, Some(now + RECONNECT));
                continue;
            }
            let monitor = monitor.get_or_insert_with(|| {
                self.pacer.set_mode(mode);
                Monitor::with_pacer(self.pacer.clone())
            });
            if monitor.mode() != mode {
                monitor.set_mode(mode, now);
            }
            if mem::take(&mut paused) || planned.is_some_and(|planned| planned + SLEPT < now) {
                monitor.catch_up(now);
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
            let polled = stepped.ran.is_some();
            if let Some(ran) = &stepped.ran {
                diagnostics::polled(ran, stepped.error.as_ref(), mode, now);
            }
            if let Some(probed) = &stepped.probed {
                diagnostics::probed(probed, stepped.error.as_ref(), now);
                self.requests.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(ran) = stepped.ran {
                self.requests.fetch_add(1, Ordering::Relaxed);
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
                if (ran.page.as_ref())
                    .is_some_and(|page| page.created + page.updated > 0 || !page.new.is_empty())
                {
                    runtime.emit(ScanEventDto::Discovered {
                        channel_id: ran.channel,
                        source: ran.source().clone(),
                    });
                }
            }
            if let Some(error) = stepped.error {
                eprintln!("monitor: {error}");
            }
            // A poll can list a stream as live or upcoming, and a rule can queue its recording.
            if polled || !stepped.queued.is_empty() {
                recorder.wake();
            }
            if !stepped.queued.is_empty() {
                for job in stepped.queued {
                    diagnostics::queued(&job);
                    downloads.ended(&library.workspace, job);
                }
                self.wake();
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
        downloads: &Arc<Downloads>,
        yt_dlp: &Arc<YtDlp>,
        account: &Arc<Account>,
        signed_in: &Arc<SignedIn>,
    ) {
        let resolved = || yt_dlp.resolve().map(|used| used.path.clone());
        let mut tool: Option<PathBuf> = resolved();
        let mut session = None;
        let mut swept: Option<Timestamp> = None;
        let mut post_images = HttpImages::default();
        let mut posts_http = Http::default();
        let mut one_time_posts: Option<(SourceId, bool, PageScan)> = None;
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
                    let (outcome, used) =
                        downloads.run(&library, yt_dlp, account, signed_in, &self.backoff, job)?;
                    let end = Timestamp::now();
                    let outcome = match outcome {
                        Outcome::Cancelled if self.is_stopping() => None,
                        // yt-dlp or Fermata failing to write to a vanished Archive looks like
                        // any other failure, so a disconnection during the attempt explains it.
                        Outcome::Failed { reason, .. }
                            if !matches!(
                                reason,
                                FailureReason::Limited
                                    | FailureReason::BotCheck
                                    | FailureReason::ChatLimited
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
                    downloads.ended(&library.workspace, job);
                }
                Ok(queue::Next::Abandoned(_)) => {}
                Ok(queue::Next::At(at)) => {
                    let post_wake = self.step_post_work(
                        &library,
                        signed_in,
                        &mut post_images,
                        &mut posts_http,
                        &mut one_time_posts,
                    );
                    if let Some(wake) = combine_wake(Some(at), post_wake) {
                        self.wait(generation, Some(wake));
                    }
                }
                Ok(queue::Next::Idle) => {
                    let post_wake = self.step_post_work(
                        &library,
                        signed_in,
                        &mut post_images,
                        &mut posts_http,
                        &mut one_time_posts,
                    );
                    match post_wake {
                        PostWork::Ran => {}
                        PostWork::Wait(until) => self.wait(generation, until),
                    }
                }
                Err(error) => {
                    eprintln!("queue: {error}");
                    self.wait(generation, Some(Timestamp::now() + RETRY));
                }
            }
        }
    }

    /// Runs one pending post-image retry or one page of a one-time Posts batch (from `start_batch`
    /// with `Kind::Posts`), respecting the InnerTube pacer and anonymous/signed-in backoffs.
    fn step_post_work(
        &self,
        library: &Library,
        signed_in: &SignedIn,
        images: &mut HttpImages,
        http: &mut Http,
        one_time: &mut Option<(SourceId, bool, PageScan)>,
    ) -> PostWork {
        match run_next_image_job(
            &library.archive,
            &library.workspace,
            &self.backoff,
            images,
            Timestamp::now,
        ) {
            Ok(ImageJobNext::Ran(_)) => return PostWork::Ran,
            Ok(ImageJobNext::At(at)) => {
                return match self.step_one_time_posts(library, signed_in, images, http, one_time) {
                    PostWork::Ran => PostWork::Ran,
                    PostWork::Wait(other) => PostWork::Wait(Some(other.map_or(at, |o| o.min(at)))),
                };
            }
            Ok(ImageJobNext::Idle) => {}
            Err(error) => eprintln!("post_images: {error}"),
        }
        self.step_one_time_posts(library, signed_in, images, http, one_time)
    }

    fn step_one_time_posts(
        &self,
        library: &Library,
        signed_in: &SignedIn,
        images: &mut HttpImages,
        http: &mut Http,
        active: &mut Option<(SourceId, bool, PageScan)>,
    ) -> PostWork {
        let now = Timestamp::now();
        if active.is_none() {
            let pending = match lock(&library.workspace).pending_posts_one_time() {
                Ok(pending) => pending,
                Err(error) => {
                    eprintln!("posts_batch: {error}");
                    return PostWork::Wait(Some(now + RETRY));
                }
            };
            for source in pending {
                let owner = lock(&library.archive).catalog().channel_by_source(&source);
                if let Some(owner) = owner {
                    *active = Some((source.clone(), false, PageScan::all_pages(owner, source)));
                    break;
                }
                let _ = lock(&library.workspace).clear_posts_one_time(&source);
            }
        }
        let Some((source, is_signed, mut scan)) = active.take() else {
            return PostWork::Wait(None);
        };
        if !is_signed && let Some(until) = lock(&self.backoff).until(now) {
            *active = Some((source, is_signed, scan));
            return PostWork::Wait(Some(until));
        }
        if is_signed && !signed_in.ready(now) {
            // Signed out or backed off: finish this one-time batch cleanly if signed out, or wait.
            if let Some(until) = signed_in.until(now) {
                *active = Some((source, is_signed, scan));
                return PostWork::Wait(Some(until));
            }
            let _ = lock(&library.workspace).clear_posts_one_time(&source);
            return PostWork::Ran;
        }
        let Some(next_req) = scan.next_request() else {
            let _ = lock(&library.workspace).clear_posts_one_time(&source);
            return PostWork::Ran;
        };
        if !self.pacer.take(&Timestamp::now, &|| self.is_stopping()) {
            *active = Some((source, is_signed, scan));
            return PostWork::Wait(None);
        }
        let now = Timestamp::now();
        let body = if is_signed {
            let mut sent = 0;
            match signed_in.send_browse(next_req.body(), now, &mut sent) {
                SignedBrowse::Ok(body) => body,
                SignedBrowse::SignedOut | SignedBrowse::NotFound => {
                    let _ = lock(&library.workspace).clear_posts_one_time(&source);
                    return PostWork::Ran;
                }
                SignedBrowse::Stopped(_) => {
                    *active = Some((source, is_signed, scan));
                    return PostWork::Wait(signed_in.until(Timestamp::now()));
                }
                SignedBrowse::Failed(error) => {
                    eprintln!("posts_batch: {error}");
                    let _ = lock(&library.workspace).clear_posts_one_time(&source);
                    return PostWork::Ran;
                }
            }
        } else {
            let request = match &next_req {
                BrowseRequest::First { channel } => Request::PostsFirst {
                    channel: channel.clone(),
                },
                BrowseRequest::Next { token } => Request::PostsNext {
                    token: token.clone(),
                },
            };
            match http.send(&request) {
                Ok(body) => {
                    lock(&self.backoff).succeeded(now);
                    body
                }
                Err(error) if error.is::<fermata_core::youtube::catalog::Throttled>() => {
                    let until = lock(&self.backoff).throttled(Timestamp::now());
                    *active = Some((source, is_signed, scan));
                    return PostWork::Wait(Some(until));
                }
                Err(error) => {
                    eprintln!("posts_batch: {error}");
                    let _ = lock(&library.workspace).clear_posts_one_time(&source);
                    return PostWork::Ran;
                }
            }
        };
        self.requests.fetch_add(1, Ordering::Relaxed);
        let outcome = scan.apply_page(
            &body,
            now,
            images,
            &library.archive,
            &library.workspace,
            &self.backoff,
            &|| self.is_stopping(),
        );
        match outcome {
            Ok(outcome) if outcome.has_more && !self.is_stopping() => {
                *active = Some((source, is_signed, scan));
            }
            Ok(_) => {
                if !is_signed {
                    let has_members = lock(&library.workspace)
                        .source_has_members_feed(&source)
                        .unwrap_or(false);
                    if has_members
                        && signed_in.ready(Timestamp::now())
                        && let Some(owner) =
                            lock(&library.archive).catalog().channel_by_source(&source)
                    {
                        *active = Some((source.clone(), true, PageScan::all_pages(owner, source)));
                        return PostWork::Ran;
                    }
                }
                let _ = lock(&library.workspace).clear_posts_one_time(&source);
            }
            Err(fermata_core::youtube::posts::collect::CollectError::Archive(
                fermata_core::archive::Error::Disconnected(_),
            )) => {
                *active = Some((source, is_signed, scan));
                return PostWork::Wait(Some(Timestamp::now() + RECONNECT));
            }
            Err(error) => {
                eprintln!("posts_batch: {error}");
                let _ = lock(&library.workspace).clear_posts_one_time(&source);
            }
        }
        PostWork::Ran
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
