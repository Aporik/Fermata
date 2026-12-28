//! Background polling of subscribed YouTube channels.
//!
//! [`Monitor::step`] sends at most one request: a poll of a feed or a Live tab, one page of a
//! sweep, or one page of a signed-in members listing. Every listing goes through the catalog,
//! which saves the items and records each one's
//! [`Class`](crate::discovery::Class) in the Workspace. Each step first lets [`rules::apply`]
//! queue the items that the last steps found new, and record waiting saves that a Live tab lists. [`Stepped::found`] batches new items for one
//! notification per poll or sweep. The same pacer reads ended streams' watch pages for
//! [`promotion`], which decides what each read calls for, and once the watch page of each stream on
//! air that no recording asks for its start, and of each new item that only a feed listed, which may
//! be an empty waiting room.

mod schedule;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::mem;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};

use crate::archive::{Archive, ChannelId, ItemId, SourceId, Tab};
use crate::index::Workspace;
use crate::index::posts::PostsSchedule;
use crate::index::rooms::Settled;
use crate::live::{self, BroadcastTime, Status, Unknown, probe};
use crate::lock;
use crate::promotion::{self, Probe};
use crate::queue::Job;
use crate::rules;
use crate::youtube::catalog::members::{Listed, SignedBrowse, SignedIn};
use crate::youtube::catalog::{
    Broadcast, Error, Feed, Page, Request, Scan, ScanMode, Transport, TransportError,
};
use crate::youtube::posts::collect::{CollectError, PageOutcome, PageScan};
use crate::youtube::posts::http::ImageError;
use crate::youtube::{Backoff, Pacer};

pub use schedule::{Blocked, Context, Mode, Next, Outcome, Poll, Schedule, Sweep, Task};

/// The longest that new items wait for their watch pages before they are announced and saved.
const HOLD: SignedDuration = SignedDuration::from_mins(10);

/// What one [`Monitor::step`] did.
#[derive(Debug)]
pub struct Stepped {
    /// When to step again. `None` means no source is subscribed.
    pub wake: Option<Timestamp>,
    /// The request this step sent.
    pub ran: Option<Ran>,
    /// Why the request or the Workspace failed. The schedule has already recorded it.
    pub error: Option<Error>,
    /// The jobs that rules and promotion queued in this step.
    pub queued: Vec<Job>,
    /// The ended stream's watch page this step read.
    pub probed: Option<Probed>,
    /// The watch page this step read for a stream's start.
    pub asked: Option<Asked>,
    /// The channel of an item whose date, broadcast state, or place in the lists a watch page
    /// changed.
    pub dated: Option<ChannelId>,
    /// Items that became new, to announce together: a poll's, a whole sweep's once it ends, or those
    /// that waited for their watch pages.
    pub found: Vec<ItemId>,
}

impl Stepped {
    /// A step that sent nothing.
    fn waited(wake: Option<Timestamp>) -> Self {
        Self {
            wake,
            ran: None,
            error: None,
            queued: Vec::new(),
            probed: None,
            asked: None,
            dated: None,
            found: Vec::new(),
        }
    }
}

/// One read of the watch page of a stream on air, for its start, or of a new item that may be an
/// empty waiting room.
#[derive(Debug)]
pub struct Asked {
    pub item: ItemId,
    pub due: Timestamp,
    pub took: Duration,
    /// What the page said. `None` when it could not be read.
    pub status: Option<Status>,
    /// The item is an empty waiting room, and the save that a rule had queued for it is gone.
    pub dropped: bool,
    pub backoff_until: Option<Timestamp>,
}

/// One read of an ended stream's watch page.
#[derive(Debug)]
pub struct Probed {
    pub item: ItemId,
    pub due: Timestamp,
    pub took: Duration,
    /// What the page said. `None` when it could not be read.
    pub probe: Option<Probe>,
    /// When promotion reads it next.
    pub next: Option<Timestamp>,
    pub backoff_until: Option<Timestamp>,
}

#[derive(Debug)]
pub struct Ran {
    pub channel: ChannelId,
    pub task: Task,
    /// When the task came due.
    pub due: Timestamp,
    /// How long the request and saving what it listed took.
    pub took: Duration,
    /// Requests sent: one, or none when the channel had nothing left to read or a members
    /// listing was skipped.
    pub requests: u32,
    /// The end of the backoff that the task's context was left with.
    pub backoff_until: Option<Timestamp>,
    /// What the response added. `None` when it failed, when the channel has no members feed, or
    /// when a members listing was skipped.
    pub page: Option<Page>,
}

impl Ran {
    /// The channel source the task read.
    pub fn source(&self) -> &SourceId {
        self.task
            .source()
            .expect("only a watch page has no channel source, and reading one is no run")
    }
}

/// Polls subscribed sources on the [`Schedule`] and runs their sweeps one page at a time.
pub struct Monitor {
    schedule: Schedule,
    /// The next page of the schedule's current sweep.
    sweep: Option<(SourceId, Sweep, Scan)>,
    /// The next page of an anonymous full Posts sweep.
    posts_sweep: Option<(SourceId, PageScan)>,
    /// The next page of a signed-in full Posts sweep.
    posts_members_sweep: Option<(SourceId, PageScan)>,
    /// Feeds that showed a gap. Each becomes its feed's checkpoint once a sweep of its source
    /// covers it, so quitting before then finds the gap again.
    gaps: HashMap<(SourceId, Feed), Vec<String>>,
    /// Items that sweeps and members listings made new since the last one ended. One that stops
    /// without ending leaves its items for the next one to announce.
    found: Vec<ItemId>,
    /// Items that wait for their watch pages, to announce together once none waits any more.
    held: Vec<ItemId>,
    /// Since when some item has waited for its watch page.
    held_since: Option<Timestamp>,
    /// The RSS context's backoff. Only polls read feeds in the background.
    rss: Backoff,
    /// The InnerTube pacer, which live probes share.
    pacer: Arc<Pacer>,
}

impl Monitor {
    pub fn new(mode: Mode) -> Self {
        Self::with_pacer(Arc::new(Pacer::new(mode)))
    }

    /// A monitor whose InnerTube requests share `pacer` with live probes.
    pub fn with_pacer(pacer: Arc<Pacer>) -> Self {
        Self {
            schedule: Schedule::new(pacer.mode()),
            sweep: None,
            posts_sweep: None,
            posts_members_sweep: None,
            gaps: HashMap::new(),
            found: Vec::new(),
            held: Vec::new(),
            held_since: None,
            rss: Backoff::default(),
            pacer,
        }
    }

    pub fn mode(&self) -> Mode {
        self.schedule.mode()
    }

    pub fn set_mode(&mut self, mode: Mode, now: Timestamp) {
        self.schedule.set_mode(mode, now);
        self.pacer.set_mode(mode);
    }

    /// Polls every source once more, such as after waking from sleep.
    pub fn catch_up(&mut self, now: Timestamp) {
        self.schedule.catch_up(now);
    }

    /// Sends the next request if one is due. `transport` sends anonymous requests, `backoff` is
    /// the anonymous InnerTube context's, and `signed` sends the members listings. `claim` holds a
    /// channel for the request, and `None` from it means a manual scan holds the channel. Locks
    /// `archive` before `workspace`.
    #[expect(clippy::too_many_arguments, reason = "one per context and lock")]
    pub fn step<G>(
        &mut self,
        now: Timestamp,
        transport: &mut impl Transport,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        backoff: &Mutex<Backoff>,
        signed: &SignedIn,
        claim: impl FnOnce(ChannelId) -> Option<G>,
    ) -> Stepped {
        let archive_guard = lock(archive);
        let mut workspace_guard = lock(workspace);
        let synced = self
            .sync(&archive_guard, &workspace_guard, signed.is_signed_in(), now)
            .and_then(|()| Ok(rules::apply(&archive_guard, &mut workspace_guard, now)?));
        drop(workspace_guard);
        drop(archive_guard);
        let queued = match synced {
            Ok(queued) => queued,
            Err(error) => {
                let wake = now + self.schedule.mode().spacing();
                return Stepped {
                    error: Some(error),
                    ..Stepped::waited(Some(wake))
                };
            }
        };
        // A recording's first probe goes before the next poll.
        if !queued.is_empty() {
            return Stepped {
                queued,
                ..Stepped::waited(Some(now))
            };
        }
        let blocked = Blocked {
            rss: self.rss.until(now),
            innertube: lock(backoff).until(now),
            signed_in: !signed.ready(now),
        };
        match self.tell(blocked.innertube.is_some(), now, workspace) {
            Ok(found) if found.is_empty() => {}
            Ok(found) => {
                return Stepped {
                    found,
                    ..Stepped::waited(Some(now))
                };
            }
            Err(error) => {
                return Stepped {
                    error: Some(error),
                    ..Stepped::waited(Some(now + self.schedule.mode().spacing()))
                };
            }
        }
        let next = {
            let mut pacer = self.pacer.lock();
            self.schedule.set_ready(pacer.for_monitor(now));
            let next = self.schedule.next(now, blocked);
            // A probe that asks meanwhile waits for the slot this task takes.
            if let Next::Run(task) = &next
                && task.context() != Context::Rss
            {
                pacer.claim(now);
            }
            next
        };
        let task = match next {
            Next::Idle => return Stepped::waited(signed.until(now)),
            Next::At(at) => {
                let wake = match signed.until(now) {
                    Some(until) => at.min(until),
                    None => at,
                };
                return Stepped::waited(Some(wake));
            }
            Next::Run(task) => task,
        };
        let source = match (&task, task.source()) {
            (Task::Start { item, video }, _) => {
                let (item, video) = (*item, video.clone());
                return self.ask_start(
                    &task, item, video, now, transport, archive, workspace, backoff,
                );
            }
            (_, None) => {
                return self.probe(task, now, transport, archive, workspace, backoff);
            }
            (_, Some(source)) => source,
        };
        let channel = self
            .schedule
            .channel(source)
            .expect("the schedule runs only watched sources");
        let Some(_claim) = claim(channel) else {
            self.finished(&task, Outcome::Busy, now);
            return Stepped::waited(Some(now));
        };
        let due = self.schedule.due(&task, now);
        let started = Instant::now();
        let mut counted = Counted {
            inner: transport,
            sent: 0,
        };
        let result = self.run(
            &task,
            channel,
            now,
            &mut counted,
            archive,
            workspace,
            backoff,
            signed,
        );
        let (took, requests) = (started.elapsed(), counted.sent);
        // Only an InnerTube task takes the lock it shares with the job queue. A members listing
        // or signed-in Posts read backs off its own context.
        let mut innertube = None;
        let mut context = match task.context() {
            Context::Rss => Some(&mut self.rss),
            Context::Innertube => Some(&mut **innertube.insert(lock(backoff))),
            Context::SignedIn => None,
        };
        let outcome = match &result {
            Ok((outcome, _)) => {
                // Anonymous Posts tasks already record browse success before fetching images, so a
                // 429 on an image fetch inside apply_page keeps its backoff intact.
                let posts_anon = matches!(
                    task,
                    Task::Poll {
                        poll: Poll::Posts,
                        ..
                    } | Task::Sweep {
                        sweep: Sweep::Posts,
                        ..
                    }
                );
                if !posts_anon && let Some(backoff) = context.as_deref_mut() {
                    backoff.succeeded(now);
                }
                *outcome
            }
            Err(error) if error.is_throttled() => {
                if let Some(backoff) = context.as_deref_mut() {
                    backoff.throttled(now);
                }
                Outcome::Throttled
            }
            Err(_) if task.context() == Context::SignedIn && signed.until(now).is_some() => {
                Outcome::Throttled
            }
            Err(_) => match task {
                Task::Poll {
                    poll: Poll::Feed(_),
                    ..
                } => Outcome::Gap,
                _ => Outcome::Failed,
            },
        };
        let backoff_until = match context {
            Some(backoff) => backoff.until(now),
            None => signed.until(now),
        };
        drop(innertube);
        self.finished(&task, outcome, now);
        let (page, mut error) = match result {
            Ok((_, page)) => (page, None),
            Err(error) => (None, Some(error)),
        };
        // A gap in the feed starts a sweep, whose tabs tell most of its items from empty waiting
        // rooms without a request, so those do not wait for their pages.
        if let (Task::Poll { .. }, Some(page)) = (&task, &page)
            && outcome != Outcome::Gap
        {
            let mut workspace = lock(workspace);
            match (page.unsure.iter()).try_for_each(|item| workspace.hold_room(*item)) {
                Ok(()) => self.held.extend(&page.unsure),
                Err(failed) => error = Some(failed.into()),
            }
        }
        let new = page
            .as_ref()
            .map(|page| page.new.as_slice())
            .unwrap_or_default();
        let found = match task {
            Task::Poll { .. } | Task::Probe { .. } | Task::Start { .. } => (new.iter().copied())
                .filter(|item| !self.held.contains(item))
                .collect(),
            Task::Sweep { .. } | Task::Members { .. } => {
                self.found.extend_from_slice(new);
                // A limited sweep resumes after the backoff, like one with more pages. A limited
                // listing ends until the next scan.
                let resumes = matches!(task, Task::Sweep { .. }) && outcome == Outcome::Throttled;
                if outcome == Outcome::More || resumes {
                    Vec::new()
                } else {
                    mem::take(&mut self.found)
                }
            }
        };
        Stepped {
            error,
            ran: Some(Ran {
                channel,
                task,
                due,
                took,
                requests,
                backoff_until,
                page,
            }),
            found,
            ..Stepped::waited(Some(now))
        }
    }

    /// Reads the watch page of `task`, a probe, and lets promotion decide what it calls for.
    fn probe(
        &mut self,
        task: Task,
        now: Timestamp,
        transport: &mut impl Transport,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        backoff: &Mutex<Backoff>,
    ) -> Stepped {
        let Task::Probe { item, video } = &task else {
            unreachable!("only a probe has no source");
        };
        let item = *item;
        let due = self.schedule.due(&task, now);
        let (read, took, backoff_until) = read_page(
            video.clone(),
            now,
            transport,
            backoff,
            promotion::watch::read,
        );
        let outcome = match &read {
            Ok(_) => Outcome::Done,
            Err(error) if error.is_throttled() => Outcome::Throttled,
            Err(_) => Outcome::Failed,
        };
        self.finished(&task, outcome, now);
        let probe = read.as_ref().ok().copied();
        let mut error = read.err();
        let time = probe
            .and_then(|probe| probe.started)
            .map(BroadcastTime::Started);
        let dated = match note(archive, workspace, item, time) {
            Ok(dated) => dated,
            Err(failed) => {
                error.get_or_insert(failed);
                None
            }
        };
        let observed = {
            let archive = lock(archive);
            promotion::observe(&archive, &mut lock(workspace), item, probe, now)
        };
        let (queued, next) = match observed {
            Ok(Some(observed)) => (observed.queued, observed.progress.probe),
            Ok(None) => (Vec::new(), None),
            Err(failed) => {
                error.get_or_insert(match failed {
                    promotion::Error::Archive(error) => Error::Archive(error),
                    promotion::Error::Index(error) => Error::Workspace(error),
                    promotion::Error::NotLive(_) => unreachable!("observe never checks this"),
                });
                (Vec::new(), None)
            }
        };
        Stepped {
            error,
            queued,
            dated,
            probed: Some(Probed {
                item,
                due,
                took,
                probe,
                next,
                backoff_until,
            }),
            ..Stepped::waited(Some(now))
        }
    }

    /// Reads the watch page of a stream on air for its start, or of a new item that only a feed
    /// listed to tell whether it is an empty waiting room.
    #[expect(clippy::too_many_arguments, reason = "one per context and lock")]
    fn ask_start(
        &mut self,
        task: &Task,
        item: ItemId,
        video: String,
        now: Timestamp,
        transport: &mut impl Transport,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        backoff: &Mutex<Backoff>,
    ) -> Stepped {
        let due = self.schedule.due(task, now);
        let (read, took, backoff_until) = read_page(video, now, transport, backoff, |html| {
            Ok(probe::status(html))
        });
        let mut dropped = false;
        let kept: Result<_, Error> = (|| {
            let status = match read {
                Ok(status) => status,
                Err(error) => {
                    lock(workspace).release_room(item)?;
                    return Err(error);
                }
            };
            let time = status.broadcast_time();
            let mut dated = note(archive, workspace, item, time)?;
            // A Station stays on air, so its listing stays right.
            let over = status.is_final() && status != Status::Station;
            if over {
                lock(workspace).broadcast_ended(item)?;
                dated = owner(archive, item);
            }
            let empty = status == (Status::Upcoming { scheduled: None });
            let settled = lock(workspace).settle_room(item, empty)?;
            if let Some(Settled::Hidden { dropped: save }) = settled {
                dropped = save;
                dated = owner(archive, item);
            }
            let answered = settled.is_some()
                || matches!(time, Some(BroadcastTime::Started(_)))
                || status.is_final()
                // Asking signed out again gives the same answer.
                || status == Status::Unknown(Unknown::SignIn);
            Ok((status, dated, answered))
        })();
        let (status, dated, outcome, error) = match kept {
            Ok((status, dated, true)) => (Some(status), dated, Outcome::Done, None),
            Ok((status, dated, false)) => (Some(status), dated, Outcome::Failed, None),
            Err(error) if error.is_throttled() => (None, None, Outcome::Throttled, Some(error)),
            Err(error) => (None, None, Outcome::Failed, Some(error)),
        };
        self.finished(task, outcome, now);
        Stepped {
            error,
            dated,
            asked: Some(Asked {
                item,
                due,
                took,
                status,
                dropped,
                backoff_until,
            }),
            ..Stepped::waited(Some(now))
        }
    }

    /// The items to announce that waited for their watch pages, once none waits any more. An item
    /// stops waiting for a page that YouTube's limits hold back, or that took [`HOLD`].
    fn tell(
        &mut self,
        limited: bool,
        now: Timestamp,
        workspace: &Mutex<Workspace>,
    ) -> Result<Vec<ItemId>, Error> {
        let mut workspace = lock(workspace);
        let waiting = workspace.held_rooms()?;
        // After a relaunch only the Workspace knows what waits.
        for item in &waiting {
            if !self.held.contains(item) {
                self.held.push(*item);
            }
        }
        if waiting.is_empty() {
            self.held_since = None;
        } else if !limited && *self.held_since.get_or_insert(now) + HOLD > now {
            return Ok(Vec::new());
        } else {
            for item in waiting {
                workspace.release_room(item)?;
            }
        }
        if self.held.is_empty() {
            return Ok(Vec::new());
        }
        let empty = workspace.empty_rooms()?;
        let mut found = mem::take(&mut self.held);
        found.retain(|item| !empty.contains(item));
        Ok(found)
    }

    /// Records the outcome, and keeps the next page only while its sweep stays current.
    fn finished(&mut self, task: &Task, outcome: Outcome, now: Timestamp) {
        self.schedule.finished(task, outcome, now);
        self.prune_sweeps();
    }

    fn prune_sweeps(&mut self) {
        if self
            .sweep
            .as_ref()
            .is_some_and(|(source, sweep, _)| self.schedule.sweep() != Some((source, *sweep)))
        {
            self.sweep = None;
        }
        if self
            .posts_sweep
            .as_ref()
            .is_some_and(|(source, _)| self.schedule.sweep() != Some((source, Sweep::Posts)))
        {
            self.posts_sweep = None;
        }
        if self
            .posts_members_sweep
            .as_ref()
            .is_some_and(|(source, _)| self.schedule.signed_posts_sweep() != Some(source))
        {
            self.posts_members_sweep = None;
        }
    }

    fn sync(
        &mut self,
        archive: &Archive,
        workspace: &Workspace,
        signed_in: bool,
        now: Timestamp,
    ) -> Result<(), Error> {
        let _read = workspace.read()?;
        let mut watched = HashSet::new();
        let rooms: HashSet<_> = (workspace.empty_rooms()?.iter())
            .filter_map(|item| Some(archive.catalog().items.get(item)?.owner))
            .collect();
        for id in workspace.subscribed_channels()? {
            let Some(entry) = archive.catalog().channels.get(&id) else {
                continue;
            };
            let channel_rules = workspace.rules(id)?;
            for source in entry.record.sources() {
                // Only the Live tab tells that an empty waiting room airs.
                let live_tab =
                    rooms.contains(&id) || !entry.record.order(source, Tab::Live).is_empty();
                let last_full = workspace.source_scanned_at(source)?;
                let last_recent = workspace.source_recent_at(source)?;
                self.schedule
                    .watch(id, source, live_tab, last_full, last_recent, now);
                let collects_posts = rules::collects_posts(&channel_rules, source);
                let (has_members_feed, posts_state) = if collects_posts {
                    let members = workspace.source_has_members_feed(source)?;
                    (members, workspace.posts_schedule(source)?)
                } else {
                    (false, PostsSchedule::default())
                };
                self.schedule.watch_posts(
                    source,
                    collects_posts,
                    has_members_feed,
                    posts_state,
                    now,
                );
                watched.insert(source);
            }
        }
        self.schedule.retain(&watched);
        self.gaps.retain(|(source, _), _| watched.contains(source));
        if !signed_in {
            self.schedule.clear_signed_posts_sweeps();
        }
        self.prune_sweeps();
        self.schedule.set_probes(workspace.probes()?);
        let recordings: HashSet<ItemId> = (live::jobs::open(workspace)?.iter())
            .map(|job| job.item)
            .collect();
        let starts = (workspace.airing_discoveries()?.into_iter())
            .filter(|found| found.broadcast == Some(Broadcast::Live))
            // The recorder asks the same page.
            .filter(|found| !recordings.contains(&found.item))
            .filter_map(|found| {
                let record = &archive.catalog().items.get(&found.item)?.record;
                let video = record.youtube_source()?.id.clone();
                record
                    .started()
                    .is_none()
                    .then_some((found.item, video, now))
            });
        let held = workspace.held_rooms()?.into_iter().map(|item| (item, now));
        let later = now + schedule::START_RETRY;
        let unread = (workspace.unread_rooms()?.into_iter()).map(|item| (item, later));
        let rooms = held.chain(unread).filter_map(|(item, first)| {
            let record = &archive.catalog().items.get(&item)?.record;
            Some((item, record.youtube_source()?.id.clone(), first))
        });
        self.schedule.set_starts(starts.chain(rooms));
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "one per context and lock")]
    fn run(
        &mut self,
        task: &Task,
        channel: ChannelId,
        now: Timestamp,
        transport: &mut Counted<'_, impl Transport + ?Sized>,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        backoff: &Mutex<Backoff>,
        signed: &SignedIn,
    ) -> Result<(Outcome, Option<Page>), Error> {
        match task {
            Task::Members { source } => {
                let listed = signed.page(
                    channel,
                    source,
                    now,
                    archive,
                    workspace,
                    &mut transport.sent,
                );
                Ok(match listed? {
                    Listed::More(page) => (Outcome::More, Some(page)),
                    Listed::Done(page) => (Outcome::Done, page),
                    Listed::Stopped(Some(error)) => return Err(error),
                    Listed::Stopped(None) => (Outcome::Throttled, None),
                })
            }
            Task::Poll { source, poll } => match poll {
                Poll::Posts => {
                    let mut scan = PageScan::first_page(channel, source.clone());
                    let page = run_posts_page_anonymous(
                        &mut scan, now, transport, archive, workspace, backoff,
                    )?;
                    lock(workspace).mark_posts_poll(source, false, now)?;
                    Ok((Outcome::Done, Some(posts_page_summary(page))))
                }
                Poll::PostsMembers => {
                    let mut scan = PageScan::first_page(channel, source.clone());
                    match run_posts_page_signed(
                        &mut scan, now, transport, archive, workspace, backoff, signed,
                    )? {
                        SignedPosts::Saved(page) => {
                            lock(workspace).mark_posts_poll(source, true, now)?;
                            Ok((Outcome::Done, Some(posts_page_summary(page))))
                        }
                        SignedPosts::NotFound => Ok((Outcome::Done, None)),
                        SignedPosts::SignedOut => Ok((Outcome::Failed, None)),
                        SignedPosts::Stopped(Some(error)) => Err(error),
                        SignedPosts::Stopped(None) => Ok((Outcome::Throttled, None)),
                    }
                }
                Poll::Live => {
                    let scan = Scan::with_mode(channel, source, ScanMode::Live);
                    let (page, _) = page(scan, now, transport, archive, workspace)?;
                    Ok((Outcome::Done, page))
                }
                Poll::Feed(feed) => {
                    let feed = *feed;
                    let scan = Scan::with_mode(channel, source, ScanMode::Feed(feed));
                    let (page, missing) = match page(scan, now, transport, archive, workspace) {
                        Ok((page, _)) => (page, false),
                        Err(error) if error.is_missing_members_feed() => (None, true),
                        Err(error) => return Err(error),
                    };
                    let videos = page
                        .as_ref()
                        .map(|page| page.videos.clone())
                        .unwrap_or_default();
                    let mut workspace = lock(workspace);
                    if feed == Feed::Members {
                        workspace.set_source_members_feed(source, !missing)?;
                    }
                    let previous = workspace.feed_checkpoint(source, feed)?;
                    let continuous = match previous {
                        // A channel without a membership program has no members feed.
                        _ if missing => previous.is_none_or(|previous| previous.is_empty()),
                        Some(previous) => {
                            videos.is_empty() || videos.iter().any(|id| previous.contains(id))
                        }
                        None => false,
                    };
                    match self.gaps.entry((source.clone(), feed)) {
                        // The sweep for the first gap is queued or retries on its own.
                        Entry::Occupied(_) => Ok((Outcome::Done, page)),
                        Entry::Vacant(gap) if !continuous => {
                            gap.insert(videos);
                            Ok((Outcome::Gap, page))
                        }
                        Entry::Vacant(_) => {
                            workspace.set_feed_checkpoint(source, feed, &videos, now)?;
                            Ok((Outcome::Done, page))
                        }
                    }
                }
            },
            Task::Probe { .. } | Task::Start { .. } => {
                unreachable!("a watch page has no channel source")
            }
            Task::Sweep { source, sweep } => match sweep {
                Sweep::Posts => {
                    let mut scan = match self.posts_sweep.take() {
                        Some((current, scan)) if &current == source => scan,
                        _ => PageScan::all_pages(channel, source.clone()),
                    };
                    let resume = scan.clone();
                    let outcome = match run_posts_page_anonymous(
                        &mut scan, now, transport, archive, workspace, backoff,
                    ) {
                        Ok(outcome) => outcome,
                        Err(error) => {
                            if error.is_throttled() {
                                self.posts_sweep = Some((source.clone(), resume));
                            }
                            return Err(error);
                        }
                    };
                    let summary = posts_page_summary(outcome);
                    if outcome.has_more {
                        self.posts_sweep = Some((source.clone(), scan));
                        return Ok((Outcome::More, Some(summary)));
                    }
                    lock(workspace).mark_posts_full(source, false, now)?;
                    Ok((Outcome::Done, Some(summary)))
                }
                Sweep::PostsMembers => {
                    let mut scan = match self.posts_members_sweep.take() {
                        Some((current, scan)) if &current == source => scan,
                        _ => PageScan::all_pages(channel, source.clone()),
                    };
                    let resume = scan.clone();
                    match run_posts_page_signed(
                        &mut scan, now, transport, archive, workspace, backoff, signed,
                    )? {
                        SignedPosts::Saved(outcome) => {
                            let summary = posts_page_summary(outcome);
                            if outcome.has_more {
                                self.posts_members_sweep = Some((source.clone(), scan));
                                Ok((Outcome::More, Some(summary)))
                            } else {
                                lock(workspace).mark_posts_full(source, true, now)?;
                                Ok((Outcome::Done, Some(summary)))
                            }
                        }
                        SignedPosts::NotFound => {
                            lock(workspace).mark_posts_full(source, true, now)?;
                            Ok((Outcome::Done, None))
                        }
                        SignedPosts::SignedOut => Ok((Outcome::Failed, None)),
                        SignedPosts::Stopped(error) => {
                            self.posts_members_sweep = Some((source.clone(), resume));
                            match error {
                                Some(error) => Err(error),
                                None => Ok((Outcome::Throttled, None)),
                            }
                        }
                    }
                }
                Sweep::Full | Sweep::Recent => {
                    let mode = if *sweep == Sweep::Recent {
                        ScanMode::Recent
                    } else {
                        ScanMode::Full
                    };
                    let scan = match self.sweep.take() {
                        Some((current, kind, scan)) if &current == source && kind == *sweep => scan,
                        _ => Scan::with_mode(channel, source, mode).without_feeds(),
                    };
                    let resume = scan.clone();
                    let (page, next) = match page(scan, now, transport, archive, workspace) {
                        Ok(paged) => paged,
                        Err(error) => {
                            if error.is_throttled() {
                                self.sweep = Some((source.clone(), *sweep, resume));
                            }
                            return Err(error);
                        }
                    };
                    if let Some(scan) = next {
                        self.sweep = Some((source.clone(), *sweep, scan));
                        return Ok((Outcome::More, page));
                    }
                    let mut workspace = lock(workspace);
                    match sweep {
                        Sweep::Full => workspace.mark_source_scanned(source, now)?,
                        Sweep::Recent => workspace.mark_source_recent(source, now)?,
                        Sweep::Posts | Sweep::PostsMembers => {}
                    }
                    for feed in [Feed::Uploads, Feed::Members] {
                        if let Some(videos) = self.gaps.remove(&(source.clone(), feed)) {
                            workspace.set_feed_checkpoint(source, feed, &videos, now)?;
                        }
                    }
                    Ok((Outcome::Done, page))
                }
            },
        }
    }
}

/// Reads a watch page with `parse` and tells `backoff` how YouTube answered. Returns also how long it
/// took and the end of the backoff it left.
fn read_page<T>(
    video: String,
    now: Timestamp,
    transport: &mut impl Transport,
    backoff: &Mutex<Backoff>,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> (Result<T, Error>, Duration, Option<Timestamp>) {
    let started = Instant::now();
    let request = Request::Watch { video };
    let read = match transport.send(&request) {
        Ok(html) => parse(&html).map_err(|reason| Error::Response { request, reason }),
        Err(source) => Err(Error::Transport { request, source }),
    };
    let took = started.elapsed();
    let mut backoff = lock(backoff);
    match &read {
        Err(error) if error.is_throttled() => {
            backoff.throttled(now);
        }
        Err(_) => {}
        Ok(_) => backoff.succeeded(now),
    }
    (read, took, backoff.until(now))
}

/// Keeps the start that a watch page gave `item`. Returns its channel when its date changed.
fn note(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    item: ItemId,
    time: Option<BroadcastTime>,
) -> Result<Option<ChannelId>, Error> {
    let Some(time) = time else {
        return Ok(None);
    };
    if !live::note_broadcast(archive, workspace, item, time)? {
        return Ok(None);
    }
    Ok(owner(archive, item))
}

fn owner(archive: &Mutex<Archive>, item: ItemId) -> Option<ChannelId> {
    (lock(archive).catalog().items.get(&item)).map(|entry| entry.owner)
}

/// Fetches and saves one page of `scan` without holding a lock during the request. Returns the
/// page, and the scan when more pages follow.
fn page(
    scan: Scan,
    now: Timestamp,
    transport: &mut impl Transport,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
) -> Result<(Option<Page>, Option<Scan>), Error> {
    let Some(prepared) = scan.prepare(&lock(archive))? else {
        return Ok((None, None));
    };
    let fetched = prepared.fetch_at(transport, now)?;
    let mut archive = lock(archive);
    let (page, next) = fetched.commit(&mut archive, &mut lock(workspace))?;
    Ok((Some(page), (!next.is_done()).then_some(next)))
}

/// Counts the requests a step sends.
struct Counted<'a, T: ?Sized> {
    inner: &'a mut T,
    sent: u32,
}

impl<T: Transport + ?Sized> Transport for Counted<'_, T> {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        self.sent += 1;
        self.inner.send(request)
    }

    fn fetch_image(&mut self, url: &str) -> Result<Vec<u8>, ImageError> {
        self.inner.fetch_image(url)
    }
}

fn collect_error(request: Request, error: CollectError) -> Error {
    match error {
        CollectError::Response(reason) => Error::Response { request, reason },
        CollectError::Archive(error) => Error::Archive(error),
        CollectError::Workspace(error) => Error::Workspace(error),
    }
}

fn posts_page_summary(page: PageOutcome) -> Page {
    Page {
        observed: page.observed,
        created: page.created,
        updated: page.updated,
        skipped: page.skipped,
        ..Page::default()
    }
}

fn run_posts_page_anonymous(
    scan: &mut PageScan,
    now: Timestamp,
    transport: &mut impl Transport,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    backoff: &Mutex<Backoff>,
) -> Result<PageOutcome, Error> {
    let Some(next_req) = scan.next_request() else {
        return Ok(PageOutcome::default());
    };
    let request = next_req.to_catalog_request();
    let body = transport
        .send(&request)
        .map_err(|source| Error::Transport {
            request: request.clone(),
            source,
        })?;
    lock(backoff).succeeded(now);
    scan.apply_page(&body, now, transport, archive, workspace, backoff, &|| {
        false
    })
    .map_err(|error| collect_error(request, error))
}

enum SignedPosts {
    Saved(PageOutcome),
    NotFound,
    SignedOut,
    Stopped(Option<Error>),
}

fn run_posts_page_signed(
    scan: &mut PageScan,
    now: Timestamp,
    transport: &mut Counted<'_, impl Transport + ?Sized>,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    backoff: &Mutex<Backoff>,
    signed: &SignedIn,
) -> Result<SignedPosts, Error> {
    let Some(next_req) = scan.next_request() else {
        return Ok(SignedPosts::Saved(PageOutcome::default()));
    };
    let request = next_req.to_catalog_request();
    let body = match signed.send_browse(next_req.body(), now, &mut transport.sent) {
        SignedBrowse::Ok(body) => body,
        SignedBrowse::NotFound => return Ok(SignedPosts::NotFound),
        SignedBrowse::SignedOut => return Ok(SignedPosts::SignedOut),
        SignedBrowse::Stopped(source) => {
            return Ok(SignedPosts::Stopped(
                source.map(|source| Error::Transport { request, source }),
            ));
        }
        SignedBrowse::Failed(source) => return Err(Error::Transport { request, source }),
    };
    let outcome = scan
        .apply_page(&body, now, transport, archive, workspace, backoff, &|| {
            false
        })
        .map_err(|error| collect_error(request, error))?;
    Ok(SignedPosts::Saved(outcome))
}

#[cfg(test)]
mod tests;
