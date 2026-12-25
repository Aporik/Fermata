//! When each subscribed source is polled. The `Monitoring` row of the roadmap holds the policy.
//!
//! [`Schedule`] is a pure state machine over the time it is given, so tests drive it with a
//! fake clock. One request runs per [`Task`]. Each [`Context`] backs off on its own. Feed polls
//! have their own pacer, and the InnerTube pacer spaces every other task by the mode's spacing,
//! including reads of the watch pages of ended streams for promotion, and of streams on air for
//! their start.

use std::collections::{BTreeMap, HashSet, VecDeque};

use jiff::{SignedDuration, Timestamp};

use crate::archive::{ChannelId, ItemId, SourceId};
use crate::fnv1a;
use crate::index::posts::PostsSchedule;
use crate::youtube::catalog::Feed;

const FEED_EVERY: SignedDuration = SignedDuration::from_mins(15);
/// The least time between two feed requests, before up to a second of jitter.
const FEED_SPACING: SignedDuration = SignedDuration::from_secs(2);
const RECENT_EVERY: SignedDuration = SignedDuration::from_hours(24);
const FULL_EVERY: SignedDuration = SignedDuration::from_hours(30 * 24);
const POSTS_EVERY: SignedDuration = SignedDuration::from_hours(6);
const POSTS_FULL_EVERY: SignedDuration = SignedDuration::from_hours(30 * 24);
/// A sweep that failed, or could not start because a manual scan held the channel, tries again
/// after this.
const SWEEP_RETRY: SignedDuration = SignedDuration::from_hours(1);
/// A waiting sweep and a due watch page each take at least one pacer slot in this many, even while
/// polls are due.
const SWEEP_SHARE: i32 = 10;
/// A stream's start that a watch page did not give is asked for again after this.
const START_RETRY: SignedDuration = SignedDuration::from_mins(15);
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

    /// The least time from an InnerTube request to the next one that is not a live probe.
    pub fn spacing(self) -> SignedDuration {
        match self {
            Self::Foreground => SignedDuration::from_secs(30),
            Self::Tray => SignedDuration::from_secs(60),
        }
    }
}

/// One request that reads the newest items or posts of a source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    /// The first page of the Live tab.
    Live,
    /// One RSS feed.
    Feed(Feed),
    /// The first page of the Posts tab, anonymous.
    Posts,
    /// The first page of the Posts tab, signed in (when the channel has a members feed).
    PostsMembers,
}

/// A scan of several pages. Each page is one task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// Every tab back to the items it already listed.
    Recent,
    /// Every tab to its end.
    Full,
    /// Every page of the Posts tab, anonymous.
    Posts,
    /// Every page of the Posts tab, signed in (when the channel has a members feed).
    PostsMembers,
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
    /// The watch page of a stream on air whose start is unknown.
    Start {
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
            Self::Probe { .. } | Self::Start { .. } => None,
        }
    }

    pub fn context(&self) -> Context {
        match self {
            Self::Poll {
                poll: Poll::Feed(_),
                ..
            } => Context::Rss,
            Self::Poll {
                poll: Poll::Live | Poll::Posts,
                ..
            }
            | Self::Sweep {
                sweep: Sweep::Recent | Sweep::Full | Sweep::Posts,
                ..
            }
            | Self::Probe { .. }
            | Self::Start { .. } => Context::Innertube,
            Self::Members { .. }
            | Self::Poll {
                poll: Poll::PostsMembers,
                ..
            }
            | Self::Sweep {
                sweep: Sweep::PostsMembers,
                ..
            } => Context::SignedIn,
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
struct PostsCadence {
    last_full: Option<Timestamp>,
    last_poll: Option<Timestamp>,
    full: Timestamp,
    poll: Timestamp,
}

impl PostsCadence {
    fn new(
        source: &SourceId,
        full_at: Option<Timestamp>,
        poll_at: Option<Timestamp>,
        now: Timestamp,
    ) -> Self {
        let full = full_at.map_or(now, |at| at + POSTS_FULL_EVERY);
        let poll = match (full_at, poll_at.max(full_at)) {
            (None, _) => slot_after(source, POSTS_EVERY, now),
            (Some(_), Some(at)) => slot_after(source, POSTS_EVERY, at),
            (Some(_), None) => now,
        };
        Self {
            last_full: full_at,
            last_poll: poll_at,
            full,
            poll,
        }
    }

    fn sync(
        &mut self,
        source: &SourceId,
        full_at: Option<Timestamp>,
        poll_at: Option<Timestamp>,
        now: Timestamp,
    ) {
        if self.last_full != full_at {
            self.last_full = full_at;
            self.full = full_at.map_or(now, |at| at + POSTS_FULL_EVERY);
        }
        if self.last_poll != poll_at {
            self.last_poll = poll_at;
            if let Some(at) = poll_at.max(full_at) {
                self.poll = slot_after(source, POSTS_EVERY, at);
            }
        }
    }

    fn finished_poll(&mut self, source: &SourceId, now: Timestamp) {
        self.poll = slot_after(source, POSTS_EVERY, now);
    }

    fn finished_sweep(&mut self, source: &SourceId, outcome: Outcome, now: Timestamp) {
        match outcome {
            Outcome::Done => {
                self.full = now + POSTS_FULL_EVERY;
                self.poll = slot_after(source, POSTS_EVERY, now);
            }
            _ => self.full = now + SWEEP_RETRY,
        }
    }
}

#[derive(Clone, Debug)]
struct PostsWatch {
    has_members_feed: bool,
    anonymous: PostsCadence,
    members: PostsCadence,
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
    posts: Option<PostsWatch>,
}

#[derive(Clone, Debug)]
pub struct Schedule {
    mode: Mode,
    watches: BTreeMap<SourceId, Watch>,
    sweeps: VecDeque<(SourceId, Sweep)>,
    /// Signed-in members listings, which run after the sweeps.
    listings: VecDeque<SourceId>,
    /// Signed-in full Posts sweeps, which run under the signed-in context.
    signed_sweeps: VecDeque<SourceId>,
    /// Since when the sweep or listing at the front has waited for polls.
    sweep_waits: Option<Timestamp>,
    /// Since when a due watch page has waited for polls.
    page_waits: Option<Timestamp>,
    /// The InnerTube pacer. No InnerTube or signed-in task runs before this time.
    ready: Option<Timestamp>,
    /// The feed pacer.
    feed_ready: Option<Timestamp>,
    /// Watch pages to read, by item: the video and when.
    probes: BTreeMap<ItemId, (String, Timestamp)>,
    /// Streams on air whose start is unknown, by item: the video and when to ask. `None` once a page
    /// said that there is none.
    starts: BTreeMap<ItemId, (String, Option<Timestamp>)>,
}

impl Schedule {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            watches: BTreeMap::new(),
            sweeps: VecDeque::new(),
            listings: VecDeque::new(),
            signed_sweeps: VecDeque::new(),
            sweep_waits: None,
            page_waits: None,
            ready: None,
            feed_ready: None,
            probes: BTreeMap::new(),
            starts: BTreeMap::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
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
                posts: None,
            },
        );
    }

    /// Configures automatic Posts tab collection for a watched `source`. When disabled, any
    /// queued Posts sweep for `source` is dropped at once.
    pub fn watch_posts(
        &mut self,
        source: &SourceId,
        enabled: bool,
        has_members_feed: bool,
        state: PostsSchedule,
        now: Timestamp,
    ) {
        let Some(watch) = self.watches.get_mut(source) else {
            return;
        };
        if !enabled {
            watch.posts = None;
            self.sweeps
                .retain(|(queued, sweep)| !(queued == source && *sweep == Sweep::Posts));
            self.signed_sweeps.retain(|queued| queued != source);
            return;
        }
        if let Some(posts) = &mut watch.posts {
            if posts.has_members_feed && !has_members_feed {
                self.signed_sweeps.retain(|queued| queued != source);
            }
            posts.has_members_feed = has_members_feed;
            posts
                .anonymous
                .sync(source, state.full_at, state.poll_at, now);
            posts
                .members
                .sync(source, state.members_full_at, state.members_poll_at, now);
            return;
        }
        watch.posts = Some(PostsWatch {
            has_members_feed,
            anonymous: PostsCadence::new(source, state.full_at, state.poll_at, now),
            members: PostsCadence::new(source, state.members_full_at, state.members_poll_at, now),
        });
    }

    /// Drops queued signed-in Posts sweeps when no account is signed in.
    pub fn clear_signed_posts_sweeps(&mut self) {
        self.signed_sweeps.clear();
    }

    /// Stops watching every source not in `sources`.
    pub fn retain(&mut self, sources: &HashSet<&SourceId>) {
        self.watches.retain(|source, _| sources.contains(source));
        self.sweeps.retain(|(source, _)| sources.contains(source));
        self.listings.retain(|source| sources.contains(source));
        self.signed_sweeps.retain(|source| sources.contains(source));
    }

    /// Reads exactly these watch pages, each from its time.
    pub fn set_probes(&mut self, probes: impl IntoIterator<Item = (ItemId, String, Timestamp)>) {
        self.probes = (probes.into_iter())
            .map(|(item, video, at)| (item, (video, at)))
            .collect();
    }

    /// Asks for the start of exactly these streams, a new one from `now`.
    pub fn set_starts(
        &mut self,
        streams: impl IntoIterator<Item = (ItemId, String)>,
        now: Timestamp,
    ) {
        self.starts = (streams.into_iter())
            .map(|(item, video)| {
                let at = self.starts.get(&item).map_or(Some(now), |(_, at)| *at);
                (item, (video, at))
            })
            .collect();
    }

    pub fn channel(&self, source: &SourceId) -> Option<ChannelId> {
        self.watches.get(source).map(|watch| watch.channel)
    }

    /// The sweep whose pages run next.
    pub fn sweep(&self) -> Option<(&SourceId, Sweep)> {
        self.sweeps.front().map(|(source, sweep)| (source, *sweep))
    }

    /// The signed-in Posts sweep whose pages run next.
    pub fn signed_posts_sweep(&self) -> Option<&SourceId> {
        self.signed_sweeps.front()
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
        let pages_at = self.pages_at();
        if self.watches.is_empty() && pages_at.is_none() {
            return Next::Idle;
        }
        if blocked.signed_in {
            self.listings.clear();
        }
        self.start_due_sweeps(now, !blocked.signed_in);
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
            let page = self.due_page(now);
            self.page_waits = (page.is_some()).then(|| self.page_waits.unwrap_or(now));
            let overdue = (self.page_waits)
                .is_some_and(|since| since + self.mode.spacing() * SWEEP_SHARE <= now);
            let poll = || {
                self.due_live(now).map(|source| Task::Poll {
                    source,
                    poll: Poll::Live,
                })
            };
            let live = if overdue {
                page.or_else(poll)
            } else {
                poll().or(page)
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
                    anonymous
                        .then(|| self.due_posts(now))
                        .flatten()
                        .map(|source| Task::Poll {
                            source,
                            poll: Poll::Posts,
                        })
                })
                .or_else(|| {
                    self.listings.front().map(|source| Task::Members {
                        source: source.clone(),
                    })
                })
                .or_else(|| {
                    (!blocked.signed_in)
                        .then(|| self.signed_sweeps.front())
                        .flatten()
                        .map(|source| Task::Sweep {
                            source: source.clone(),
                            sweep: Sweep::PostsMembers,
                        })
                })
                .or_else(|| {
                    (!blocked.signed_in)
                        .then(|| self.due_posts_members(now))
                        .flatten()
                        .map(|source| Task::Poll {
                            source,
                            poll: Poll::PostsMembers,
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
                let posts_poll = watch.posts.as_ref().map(|p| p.anonymous.poll);
                let posts_full = watch.posts.as_ref().map(|p| p.anonymous.full);
                [
                    live,
                    Some(watch.recent),
                    Some(watch.full),
                    posts_poll,
                    posts_full,
                ]
            })
            .flatten()
            .chain(pages_at)
            .chain((!self.sweeps.is_empty()).then_some(now))
            .min()
            .map(|at| not_before(at, self.ready.max(blocked.innertube)));
        let signed = (!blocked.signed_in)
            .then(|| {
                self.watches
                    .values()
                    .filter_map(|watch| watch.posts.as_ref().filter(|p| p.has_members_feed))
                    .flat_map(|p| [p.members.poll, p.members.full])
                    .chain((!self.listings.is_empty()).then_some(now))
                    .chain((!self.signed_sweeps.is_empty()).then_some(now))
                    .min()
                    .map(|at| not_before(at, self.ready))
            })
            .flatten();
        Next::At(
            [feeds, innertube, signed]
                .into_iter()
                .flatten()
                .min()
                .expect("a watch or a page has times"),
        )
    }

    /// As [`Self::next`], reading only watch pages.
    pub fn next_page(&self, now: Timestamp, innertube: Option<Timestamp>) -> Next {
        let Some(first) = self.pages_at() else {
            return Next::Idle;
        };
        match not_before(first, self.ready.max(innertube)) {
            at if at > now => Next::At(at),
            _ => Next::Run(self.due_page(now).expect("the first one is due")),
        }
    }

    /// When the first watch page comes due.
    fn pages_at(&self) -> Option<Timestamp> {
        let probes = self.probes.values().map(|(_, at)| *at);
        let starts = self.starts.values().filter_map(|(_, at)| *at);
        probes.chain(starts).min()
    }

    /// The watch page that came due first, one that promotion waits on before one for a start.
    fn due_page(&self, now: Timestamp) -> Option<Task> {
        let probe = (self.probes.iter())
            .filter(|(_, (_, at))| *at <= now)
            .min_by_key(|(_, (_, at))| *at)
            .map(|(item, (video, _))| Task::Probe {
                item: *item,
                video: video.clone(),
            });
        let start = || {
            (self.starts.iter())
                .filter_map(|(item, (video, at))| Some((at.filter(|at| *at <= now)?, item, video)))
                .min_by_key(|(at, ..)| *at)
                .map(|(_, item, video)| Task::Start {
                    item: *item,
                    video: video.clone(),
                })
        };
        probe.or_else(start)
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

    /// The anonymous Posts tab poll that came due first.
    fn due_posts(&self, now: Timestamp) -> Option<SourceId> {
        self.watches
            .iter()
            .filter_map(|(source, watch)| {
                let posts = watch.posts.as_ref()?;
                (posts.anonymous.poll <= now
                    && !self
                        .sweeps
                        .iter()
                        .any(|(queued, sweep)| queued == source && *sweep == Sweep::Posts))
                .then_some((posts.anonymous.poll, source))
            })
            .min_by_key(|(at, _)| *at)
            .map(|(_, source)| source.clone())
    }

    /// The signed-in Posts tab poll that came due first.
    fn due_posts_members(&self, now: Timestamp) -> Option<SourceId> {
        self.watches
            .iter()
            .filter_map(|(source, watch)| {
                let posts = watch.posts.as_ref()?;
                (posts.has_members_feed
                    && posts.members.poll <= now
                    && !self.signed_sweeps.contains(source))
                .then_some((posts.members.poll, source))
            })
            .min_by_key(|(at, _)| *at)
            .map(|(_, source)| source.clone())
    }

    fn start_due_sweeps(&mut self, now: Timestamp, signed_in: bool) {
        for (source, watch) in &mut self.watches {
            if watch.full <= now {
                watch.full = now + FULL_EVERY;
                self.sweeps.retain(|(queued, sweep)| {
                    !(queued == source && matches!(sweep, Sweep::Recent | Sweep::Full))
                });
                self.sweeps.push_back((source.clone(), Sweep::Full));
            }
            if watch.recent <= now {
                watch.recent = slot_after(source, RECENT_EVERY, now);
                if !self.sweeps.iter().any(|(queued, sweep)| {
                    queued == source && matches!(sweep, Sweep::Recent | Sweep::Full)
                }) {
                    self.sweeps.push_back((source.clone(), Sweep::Recent));
                }
            }
            if let Some(posts) = &mut watch.posts {
                if posts.anonymous.full <= now
                    && !self
                        .sweeps
                        .iter()
                        .any(|(queued, sweep)| queued == source && *sweep == Sweep::Posts)
                {
                    self.sweeps.push_back((source.clone(), Sweep::Posts));
                }
                if signed_in
                    && posts.has_members_feed
                    && posts.members.full <= now
                    && !self.signed_sweeps.contains(source)
                {
                    self.signed_sweeps.push_back(source.clone());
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
                    Poll::Posts => watch.posts.as_ref().map_or(now, |p| p.anonymous.poll),
                    Poll::PostsMembers => watch.posts.as_ref().map_or(now, |p| p.members.poll),
                })
            }
            Task::Sweep { .. } | Task::Members { .. } => self.sweep_waits.unwrap_or(now),
            Task::Probe { item, .. } => self.probes.get(item).map_or(now, |(_, at)| *at),
            Task::Start { item, .. } => (self.starts.get(item))
                .and_then(|(_, at)| *at)
                .unwrap_or(now),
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
                if matches!(poll, Poll::Posts | Poll::PostsMembers) {
                    self.sweep_waits = None;
                }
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
                    Poll::Posts => {
                        if outcome == Outcome::Busy {
                            self.ready = Some(now + mode.spacing());
                        } else if outcome != Outcome::Throttled
                            && let Some(posts) = &mut watch.posts
                        {
                            posts.anonymous.finished_poll(source, now);
                        }
                    }
                    Poll::PostsMembers => {
                        if outcome == Outcome::Busy {
                            self.ready = Some(now + mode.spacing());
                        } else if outcome != Outcome::Throttled
                            && let Some(posts) = &mut watch.posts
                        {
                            posts.members.finished_poll(source, now);
                        }
                    }
                }
                if outcome == Outcome::Gap {
                    if !self.sweeps.iter().any(|(queued, sweep)| {
                        queued == source && matches!(sweep, Sweep::Recent | Sweep::Full)
                    }) {
                        self.sweeps.push_back((source.clone(), Sweep::Recent));
                    }
                    if *poll == Poll::Feed(Feed::Members) {
                        self.list_members(source);
                    }
                }
            }
            Task::Sweep { source, sweep } => {
                self.sweep_waits = None;
                match sweep {
                    Sweep::PostsMembers => match outcome {
                        Outcome::Busy => self.ready = Some(now + self.mode.spacing()),
                        Outcome::More | Outcome::Throttled => {}
                        _ => {
                            self.signed_sweeps.retain(|queued| queued != source);
                            if let Some(posts) = self
                                .watches
                                .get_mut(source)
                                .and_then(|watch| watch.posts.as_mut())
                            {
                                posts.members.finished_sweep(source, outcome, now);
                            }
                        }
                    },
                    Sweep::Posts => match outcome {
                        Outcome::Busy => self.ready = Some(now + self.mode.spacing()),
                        Outcome::More | Outcome::Throttled => {}
                        _ => {
                            self.sweeps
                                .retain(|queued| queued != &(source.clone(), Sweep::Posts));
                            if let Some(posts) = self
                                .watches
                                .get_mut(source)
                                .and_then(|watch| watch.posts.as_mut())
                            {
                                posts.anonymous.finished_sweep(source, outcome, now);
                            }
                        }
                    },
                    Sweep::Full | Sweep::Recent => {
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
                            (_, Sweep::Posts | Sweep::PostsMembers) => {}
                        }
                    }
                }
            }
            // Promotion decides when to read it again.
            Task::Probe { item, .. } => {
                self.page_waits = None;
                self.probes.remove(item);
            }
            Task::Start { item, .. } => {
                self.page_waits = None;
                if let Some((_, at)) = self.starts.get_mut(item) {
                    *at = (outcome != Outcome::Done).then(|| now + START_RETRY);
                }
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
