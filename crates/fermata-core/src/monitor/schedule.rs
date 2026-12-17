//! When each subscribed source is polled. The `Monitoring` row of the roadmap holds the policy.
//!
//! [`Schedule`] is a pure state machine over the time it is given, so tests drive it with a
//! fake clock. One request runs per [`Task`]. Each [`Context`] backs off on its own. Feed polls
//! have their own pacer, and the InnerTube pacer spaces every other task by the mode's spacing,
//! including reads of ended streams' watch pages for promotion.

use std::collections::{BTreeMap, VecDeque};

use jiff::{SignedDuration, Timestamp};

use crate::archive::{ChannelId, ItemId, SourceId};
use crate::fnv1a;
use crate::youtube::catalog::Feed;

const FEED_EVERY: SignedDuration = SignedDuration::from_mins(15);
/// The least time between two feed requests, before up to a second of jitter.
const FEED_SPACING: SignedDuration = SignedDuration::from_secs(2);
const RECENT_EVERY: SignedDuration = SignedDuration::from_hours(24);
const FULL_EVERY: SignedDuration = SignedDuration::from_hours(30 * 24);
/// A sweep that failed, or could not start because a manual scan held the channel, tries again
/// after this.
const SWEEP_RETRY: SignedDuration = SignedDuration::from_hours(1);
/// A waiting sweep, or a watch page probe due this many slots ago, takes at least one pacer slot
/// in this many, even while polls are due.
const SWEEP_SHARE: i32 = 10;
/// A recent sweep that came due while Fermata was closed waits this long after launch, so the
/// catch-up polls go first.
const OVERDUE_RECENT: SignedDuration = SignedDuration::from_mins(10);
/// Each poll lands up to this much before or after its slot.
const JITTER_SECONDS: i64 = 10;

/// Whether the window is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Foreground,
    /// The window is closed and Fermata runs in the tray.
    Tray,
}

impl Mode {
    pub fn live_every(self) -> SignedDuration {
        match self {
            Self::Foreground => SignedDuration::from_mins(5),
            Self::Tray => SignedDuration::from_mins(15),
        }
    }

    /// The least time between two InnerTube requests.
    pub fn spacing(self) -> SignedDuration {
        match self {
            Self::Foreground => SignedDuration::from_secs(30),
            Self::Tray => SignedDuration::from_secs(60),
        }
    }
}

/// One request that reads the newest items of a source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    /// The first page of the Live tab.
    Live,
    /// One RSS feed.
    Feed(Feed),
}

/// A scan of several pages. Each page is one task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// Every tab back to the items it already listed.
    Recent,
    /// Every tab to its end.
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    Poll {
        source: SourceId,
        poll: Poll,
    },
    /// The next page of the sweep at the front of the line.
    Sweep {
        source: SourceId,
        sweep: Sweep,
    },
    /// The next page of the signed-in members listing at the front of its line.
    Members {
        source: SourceId,
    },
    /// The watch page of an ended stream that promotion waits on.
    Probe {
        item: ItemId,
        /// The YouTube video ID.
        video: String,
    },
}

/// Requests of one context back off together, and never hold back another context's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// The public and members RSS feeds.
    Rss,
    /// Anonymous InnerTube requests, which saves share.
    Innertube,
    /// Requests that the signed-in account sends.
    SignedIn,
}

impl Task {
    /// The channel source it reads. `None` for a watch page.
    pub fn source(&self) -> Option<&SourceId> {
        match self {
            Self::Poll { source, .. } | Self::Sweep { source, .. } | Self::Members { source } => {
                Some(source)
            }
            Self::Probe { .. } => None,
        }
    }

    pub fn context(&self) -> Context {
        match self {
            Self::Poll {
                poll: Poll::Feed(_),
                ..
            } => Context::Rss,
            Self::Poll {
                poll: Poll::Live, ..
            }
            | Self::Sweep { .. }
            | Self::Probe { .. } => Context::Innertube,
            Self::Members { .. } => Context::SignedIn,
        }
    }
}

/// What holds back each context at the time [`Schedule::next`] is asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Blocked {
    /// The end of the RSS backoff.
    pub rss: Option<Timestamp>,
    /// The end of the anonymous InnerTube backoff.
    pub innertube: Option<Timestamp>,
    /// No one is signed in, or the signed-in context backs off. Waiting members listings stop.
    pub signed_in: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Run(Task),
    /// Nothing runs before this time.
    At(Timestamp),
    /// No source is watched.
    Idle,
}

/// How a task ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// A sweep page succeeded and more pages follow.
    More,
    /// The feed failed or shares no video with the previous feed, so a recent sweep follows, and
    /// for the members feed also a members listing.
    Gap,
    /// The request failed. A sweep gives up until its next turn.
    Failed,
    /// YouTube limited the request. The caller has backed off its context. A sweep resumes after
    /// the backoff, and a members listing waits for the next scan that lists the channel.
    Throttled,
    /// A manual scan held the channel, so no request was sent.
    Busy,
}

#[derive(Clone, Debug)]
struct Watch {
    channel: ChannelId,
    /// The Live tab listed something on the last scan.
    live_tab: bool,
    last_full: Option<Timestamp>,
    last_recent: Option<Timestamp>,
    live: Timestamp,
    feed: Timestamp,
    members: Timestamp,
    recent: Timestamp,
    full: Timestamp,
}

#[derive(Clone, Debug)]
pub struct Schedule {
    mode: Mode,
    watches: BTreeMap<SourceId, Watch>,
    sweeps: VecDeque<(SourceId, Sweep)>,
    /// Signed-in members listings, which run after the sweeps.
    listings: VecDeque<SourceId>,
    /// Since when the sweep or listing at the front has waited for polls.
    sweep_waits: Option<Timestamp>,
    /// The InnerTube pacer. No InnerTube or signed-in task runs before this time.
    ready: Option<Timestamp>,
    /// The feed pacer.
    feed_ready: Option<Timestamp>,
    /// Watch pages to read, by item: the video and when.
    probes: BTreeMap<ItemId, (String, Timestamp)>,
}

impl Schedule {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            watches: BTreeMap::new(),
            sweeps: VecDeque::new(),
            listings: VecDeque::new(),
            sweep_waits: None,
            ready: None,
            feed_ready: None,
            probes: BTreeMap::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// When the InnerTube pacer lets the next InnerTube or signed-in task run.
    pub(crate) fn ready(&self) -> Option<Timestamp> {
        self.ready
    }

    /// Takes the pacer's slot from the pacer it shares with live probes.
    pub(crate) fn set_ready(&mut self, ready: Option<Timestamp>) {
        self.ready = ready;
    }

    /// Watches `source`, or updates what is known about it. A new source polls at once.
    /// `last_full` and `last_recent` are when its last full and recent sweeps completed.
    pub fn watch(
        &mut self,
        channel: ChannelId,
        source: &SourceId,
        live_tab: bool,
        last_full: Option<Timestamp>,
        last_recent: Option<Timestamp>,
        now: Timestamp,
    ) {
        let full = last_full.map_or(now, |at| at + FULL_EVERY);
        // A full sweep also finds what a recent one would.
        let recent = last_full.max(last_recent).map(|at| at + RECENT_EVERY);
        if let Some(watch) = self.watches.get_mut(source) {
            watch.channel = channel;
            watch.live_tab = live_tab;
            if watch.last_full != last_full {
                watch.last_full = last_full;
                watch.full = full;
            }
            if watch.last_recent != last_recent {
                watch.last_recent = last_recent;
                watch.recent = recent.unwrap_or(watch.recent);
            }
            return;
        }
        let recent = recent.map_or_else(
            || slot_after(source, RECENT_EVERY, now),
            |at| at.max(now + OVERDUE_RECENT),
        );
        self.watches.insert(
            source.clone(),
            Watch {
                channel,
                live_tab,
                last_full,
                last_recent,
                live: now,
                feed: now,
                members: now,
                recent,
                full,
            },
        );
    }

    /// Stops watching every source not in `sources`.
    pub fn retain(&mut self, sources: &[&SourceId]) {
        self.watches.retain(|source, _| sources.contains(&source));
        self.sweeps.retain(|(source, _)| sources.contains(&source));
        self.listings.retain(|source| sources.contains(&source));
    }

    /// Reads exactly these watch pages, each from its time.
    pub fn set_probes(&mut self, probes: impl IntoIterator<Item = (ItemId, String, Timestamp)>) {
        self.probes = (probes.into_iter())
            .map(|(item, video, at)| (item, (video, at)))
            .collect();
    }

    pub fn channel(&self, source: &SourceId) -> Option<ChannelId> {
        self.watches.get(source).map(|watch| watch.channel)
    }

    /// The sweep whose pages run next.
    pub fn sweep(&self) -> Option<(&SourceId, Sweep)> {
        self.sweeps.front().map(|(source, sweep)| (source, *sweep))
    }

    /// A shorter interval takes effect at once. A longer one takes effect after the next poll.
    pub fn set_mode(&mut self, mode: Mode, now: Timestamp) {
        self.mode = mode;
        for (source, watch) in &mut self.watches {
            watch.live = watch.live.min(slot_after(source, mode.live_every(), now));
        }
    }

    /// Polls every source once as soon as the pacer allows, such as after waking from sleep.
    pub fn catch_up(&mut self, now: Timestamp) {
        for watch in self.watches.values_mut() {
            watch.live = now;
            watch.feed = now;
            watch.members = now;
        }
    }

    /// The task to run now, or when to ask again.
    pub fn next(&mut self, now: Timestamp, blocked: Blocked) -> Next {
        if self.watches.is_empty() && self.probes.is_empty() {
            return Next::Idle;
        }
        if blocked.signed_in {
            self.listings.clear();
        }
        self.start_due_sweeps(now);
        let feeds_at = self.feed_ready.max(blocked.rss);
        if feeds_at.is_none_or(|at| at <= now)
            && let Some((source, feed)) = self.due_feed(now)
        {
            return Next::Run(Task::Poll {
                source,
                poll: Poll::Feed(feed),
            });
        }
        let anonymous = blocked.innertube.is_none_or(|until| until <= now);
        if self.ready.is_none_or(|ready| ready <= now) {
            let overdue = (self.probes.values())
                .any(|(_, at)| *at + self.mode.spacing() * SWEEP_SHARE <= now);
            let poll = || {
                self.due_live(now).map(|source| Task::Poll {
                    source,
                    poll: Poll::Live,
                })
            };
            let live = if overdue {
                self.due_probe(now).or_else(poll)
            } else {
                poll().or_else(|| self.due_probe(now))
            }
            .filter(|_| anonymous);
            let sweep = self
                .sweeps
                .front()
                .filter(|_| anonymous)
                .map(|(source, sweep)| Task::Sweep {
                    source: source.clone(),
                    sweep: *sweep,
                })
                .or_else(|| {
                    self.listings.front().map(|source| Task::Members {
                        source: source.clone(),
                    })
                });
            if let Some(sweep) = sweep {
                let waits = *self.sweep_waits.get_or_insert(now);
                if live.is_none() || waits + self.mode.spacing() * SWEEP_SHARE <= now {
                    return Next::Run(sweep);
                }
            } else {
                self.sweep_waits = None;
            }
            if let Some(task) = live {
                return Next::Run(task);
            }
        }
        let feeds = self
            .watches
            .values()
            .map(|watch| watch.feed.min(watch.members))
            .min()
            .map(|at| not_before(at, feeds_at));
        let innertube = self
            .watches
            .values()
            .flat_map(|watch| {
                let live = watch.live_tab.then_some(watch.live);
                [live, Some(watch.recent), Some(watch.full)]
            })
            .flatten()
            .chain(self.probes.values().map(|(_, at)| *at))
            .chain((!self.sweeps.is_empty()).then_some(now))
            .min()
            .map(|at| not_before(at, self.ready.max(blocked.innertube)));
        let listing = (!self.listings.is_empty()).then(|| not_before(now, self.ready));
        Next::At(
            [feeds, innertube, listing]
                .into_iter()
                .flatten()
                .min()
                .expect("a watch or a probe has times"),
        )
    }

    /// The watch page that came due first.
    fn due_probe(&self, now: Timestamp) -> Option<Task> {
        (self.probes.iter())
            .filter(|(_, (_, at))| *at <= now)
            .min_by_key(|(_, (_, at))| *at)
            .map(|(item, (video, _))| Task::Probe {
                item: *item,
                video: video.clone(),
            })
    }

    /// The Live tab poll that came due first. Every Live tab shares one interval, so it is also
    /// the most overdue for it.
    fn due_live(&self, now: Timestamp) -> Option<SourceId> {
        self.watches
            .iter()
            .filter(|(_, watch)| watch.live_tab && watch.live <= now)
            .min_by_key(|(_, watch)| watch.live)
            .map(|(source, _)| source.clone())
    }

    /// The feed poll that came due first. Both feeds share [`FEED_EVERY`].
    fn due_feed(&self, now: Timestamp) -> Option<(SourceId, Feed)> {
        self.watches
            .iter()
            .flat_map(|(source, watch)| {
                [
                    (watch.feed, source, Feed::Uploads),
                    (watch.members, source, Feed::Members),
                ]
            })
            .filter(|(at, _, _)| *at <= now)
            .min_by_key(|(at, _, _)| *at)
            .map(|(_, source, feed)| (source.clone(), feed))
    }

    fn start_due_sweeps(&mut self, now: Timestamp) {
        for (source, watch) in &mut self.watches {
            if watch.full <= now {
                watch.full = now + FULL_EVERY;
                self.sweeps.retain(|(queued, _)| queued != source);
                self.sweeps.push_back((source.clone(), Sweep::Full));
            }
            if watch.recent <= now {
                watch.recent = slot_after(source, RECENT_EVERY, now);
                if !self.sweeps.iter().any(|(queued, _)| queued == source) {
                    self.sweeps.push_back((source.clone(), Sweep::Recent));
                }
            }
        }
    }

    /// When `task`, which [`Self::next`] just returned at `now`, came due: its poll's slot, or
    /// when its sweep began waiting for this page.
    pub fn due(&self, task: &Task, now: Timestamp) -> Timestamp {
        match task {
            Task::Poll { source, poll } => {
                self.watches.get(source).map_or(now, |watch| match poll {
                    Poll::Live => watch.live,
                    Poll::Feed(Feed::Uploads) => watch.feed,
                    Poll::Feed(Feed::Members) => watch.members,
                })
            }
            Task::Sweep { .. } | Task::Members { .. } => self.sweep_waits.unwrap_or(now),
            Task::Probe { item, .. } => self.probes.get(item).map_or(now, |(_, at)| *at),
        }
    }

    /// Records how `task` ended at `now`.
    pub fn finished(&mut self, task: &Task, outcome: Outcome, now: Timestamp) {
        if outcome != Outcome::Busy {
            match task.context() {
                Context::Rss => self.feed_ready = Some(now + feed_spacing(now)),
                Context::Innertube | Context::SignedIn => {
                    self.ready = Some(now + self.mode.spacing());
                }
            }
        }
        match task {
            Task::Poll { source, poll } => {
                let mode = self.mode;
                let Some(watch) = self.watches.get_mut(source) else {
                    return;
                };
                match poll {
                    Poll::Live => watch.live = slot_after(source, mode.live_every(), now),
                    Poll::Feed(Feed::Uploads) => watch.feed = slot_after(source, FEED_EVERY, now),
                    Poll::Feed(Feed::Members) => {
                        watch.members = slot_after(source, FEED_EVERY, now);
                    }
                }
                if outcome == Outcome::Gap {
                    if !self.sweeps.iter().any(|(queued, _)| queued == source) {
                        self.sweeps.push_back((source.clone(), Sweep::Recent));
                    }
                    if *poll == Poll::Feed(Feed::Members) {
                        self.list_members(source);
                    }
                }
            }
            Task::Sweep { source, sweep } => {
                self.sweep_waits = None;
                if matches!(outcome, Outcome::More | Outcome::Throttled) {
                    return;
                }
                self.sweeps
                    .retain(|queued| queued != &(source.clone(), *sweep));
                if (outcome, *sweep) == (Outcome::Done, Sweep::Full) {
                    self.list_members(source);
                }
                let Some(watch) = self.watches.get_mut(source) else {
                    return;
                };
                match (outcome, sweep) {
                    (Outcome::Done, _) => watch.recent = now + RECENT_EVERY,
                    (_, Sweep::Full) => watch.full = now + SWEEP_RETRY,
                    (_, Sweep::Recent) => watch.recent = now + SWEEP_RETRY,
                }
            }
            // Promotion decides when to read it again.
            Task::Probe { item, .. } => {
                self.probes.remove(item);
            }
            Task::Members { source } => {
                self.sweep_waits = None;
                match outcome {
                    // A scan of the channel holds it. The listing waits a slot rather than spin.
                    Outcome::Busy => self.ready = Some(now + self.mode.spacing()),
                    Outcome::More => {}
                    _ => self.listings.retain(|queued| queued != source),
                }
            }
        }
    }

    /// Queues the signed-in listing of `source`'s members-only uploads.
    fn list_members(&mut self, source: &SourceId) {
        if !self.listings.contains(source) {
            self.listings.push_back(source.clone());
        }
    }
}

/// The feed pacer's spacing after a request at `now`.
fn feed_spacing(now: Timestamp) -> SignedDuration {
    let jitter = fnv1a(&now.as_millisecond().to_le_bytes()) % 1000;
    FEED_SPACING + SignedDuration::from_millis(i64::try_from(jitter).expect("below a second"))
}

/// `at`, or `gate` when that is later.
fn not_before(at: Timestamp, gate: Option<Timestamp>) -> Timestamp {
    gate.map_or(at, |gate| gate.max(at))
}

/// The first slot of `every` after `now`. Each source keeps a fixed phase, FNV-1a of its ID, and
/// each slot moves by up to [`JITTER_SECONDS`] either way. A slot that jitter moves to `now` or
/// earlier is skipped.
fn slot_after(source: &SourceId, every: SignedDuration, now: Timestamp) -> Timestamp {
    let period = every.as_secs();
    let phase = i64::try_from(fnv1a(source.id.as_bytes()) % period.unsigned_abs())
        .expect("the phase is below the period");
    let now = now.as_second();
    let mut slot = (now - phase).div_euclid(period) * period + phase;
    loop {
        slot += period;
        let spread = 2 * JITTER_SECONDS + 1;
        let jitter = i64::try_from(fnv1a(&slot.to_le_bytes()) ^ fnv1a(source.id.as_bytes()))
            .map_or(0, |hash| hash.rem_euclid(spread) - JITTER_SECONDS);
        let at = slot + jitter;
        if at > now {
            return Timestamp::from_second(at).expect("a poll time fits in a timestamp");
        }
    }
}

#[cfg(test)]
mod tests;
