//! When each subscribed source is polled. The `Monitoring` row of the roadmap holds the policy.
//!
//! [`Schedule`] is a pure state machine over the time it is given, so tests drive it with a
//! fake clock. One request runs per [`Task`]. Each [`Context`] backs off on its own. Feed polls
//! have their own pacer, and the InnerTube pacer spaces every other task by the mode's spacing.

use std::collections::{BTreeMap, VecDeque};

use jiff::{SignedDuration, Timestamp};

use crate::archive::{ChannelId, SourceId};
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
/// A waiting sweep takes at least one pacer slot in this many, even while polls are due.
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
    pub fn source(&self) -> &SourceId {
        match self {
            Self::Poll { source, .. } | Self::Sweep { source, .. } | Self::Members { source } => {
                source
            }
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
            | Self::Sweep { .. } => Context::Innertube,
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
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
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
        if self.watches.is_empty() {
            return Next::Idle;
        }
        if blocked.signed_in {
            self.listings.clear();
        }
        self.start_due_sweeps(now);
        let feeds_at = self.feed_ready.max(blocked.rss);
        if feeds_at.is_none_or(|at| at <= now)
            && let Some((source, poll)) = self.most_late(now, false)
        {
            return Next::Run(Task::Poll { source, poll });
        }
        let anonymous = blocked.innertube.is_none_or(|until| until <= now);
        if self.ready.is_none_or(|ready| ready <= now) {
            let live = self.most_late(now, true).filter(|_| anonymous);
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
            if let Some((source, poll)) = live {
                return Next::Run(Task::Poll { source, poll });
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
            .chain((!self.sweeps.is_empty()).then_some(now))
            .min()
            .map(|at| not_before(at, self.ready.max(blocked.innertube)));
        let listing = (!self.listings.is_empty()).then(|| not_before(now, self.ready));
        Next::At(
            [feeds, innertube, listing]
                .into_iter()
                .flatten()
                .min()
                .expect("a watch has times"),
        )
    }

    /// The due poll that is most overdue for its interval, a feed's or the Live tab's, so when a
    /// pacer cannot keep up, every interval stretches by the same factor.
    fn most_late(&self, now: Timestamp, live: bool) -> Option<(SourceId, Poll)> {
        let live_every = self.mode.live_every();
        self.watches
            .iter()
            .flat_map(|(source, watch)| {
                if live {
                    [
                        watch
                            .live_tab
                            .then_some((watch.live, live_every, source, Poll::Live)),
                        None,
                    ]
                } else {
                    [
                        Some((watch.feed, FEED_EVERY, source, Poll::Feed(Feed::Uploads))),
                        Some((watch.members, FEED_EVERY, source, Poll::Feed(Feed::Members))),
                    ]
                }
            })
            .flatten()
            .filter(|(at, _, _, _)| *at <= now)
            .max_by(|a, b| {
                let late = |(at, every, _, _): &(Timestamp, SignedDuration, _, _)| {
                    at.duration_until(now).as_secs_f64() / every.as_secs_f64()
                };
                late(a).total_cmp(&late(b)).then(b.0.cmp(&a.0))
            })
            .map(|(_, _, source, poll)| (source.clone(), poll))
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
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::youtube::Backoff;

    fn start() -> Timestamp {
        "2026-12-17T00:00:00Z".parse().unwrap()
    }

    fn channel(n: usize) -> (ChannelId, SourceId) {
        let id = format!("00000000-0000-4000-8000-{n:012}").parse().unwrap();
        (id, SourceId::youtube(format!("UC{n:022}")))
    }

    /// The backoff of each context, as the monitor keeps them.
    #[derive(Default)]
    struct Backoffs {
        rss: Backoff,
        innertube: Backoff,
        signed_in: Backoff,
    }

    impl Backoffs {
        fn of(&mut self, context: Context) -> &mut Backoff {
            match context {
                Context::Rss => &mut self.rss,
                Context::Innertube => &mut self.innertube,
                Context::SignedIn => &mut self.signed_in,
            }
        }

        fn blocked(&self, now: Timestamp) -> Blocked {
            Blocked {
                rss: self.rss.until(now),
                innertube: self.innertube.until(now),
                signed_in: self.signed_in.until(now).is_some(),
            }
        }
    }

    /// Runs the schedule against a fake clock until `end`, answering every task with `answer`,
    /// and returns when each task ran.
    fn simulate(
        schedule: &mut Schedule,
        backoffs: &mut Backoffs,
        from: Timestamp,
        end: Timestamp,
        mut answer: impl FnMut(&Task, Timestamp) -> Outcome,
    ) -> Vec<(Timestamp, Task)> {
        let mut now = from;
        let mut ran = Vec::new();
        while now < end {
            match schedule.next(now, backoffs.blocked(now)) {
                Next::Idle => break,
                Next::At(at) => {
                    assert!(at > now, "{at} is not after {now}");
                    now = at;
                }
                Next::Run(task) => {
                    let outcome = answer(&task, now);
                    let backoff = backoffs.of(task.context());
                    match outcome {
                        Outcome::Throttled => {
                            backoff.throttled(now);
                        }
                        Outcome::Busy => {}
                        _ => backoff.succeeded(now),
                    }
                    schedule.finished(&task, outcome, now);
                    ran.push((now, task));
                }
            }
        }
        ran
    }

    fn watched(count: usize, mode: Mode) -> Schedule {
        let mut schedule = Schedule::new(mode);
        for n in 0..count {
            let (id, source) = channel(n);
            schedule.watch(id, &source, true, Some(start()), None, start());
        }
        schedule
    }

    fn polls(ran: &[(Timestamp, Task)], kind: Poll) -> HashMap<SourceId, Vec<Timestamp>> {
        let mut times: HashMap<_, Vec<_>> = HashMap::new();
        for (at, task) in ran {
            if let Task::Poll { source, poll } = task
                && *poll == kind
            {
                times.entry(source.clone()).or_default().push(*at);
            }
        }
        times
    }

    fn largest_gap(times: &[Timestamp]) -> SignedDuration {
        times
            .windows(2)
            .map(|pair| pair[0].duration_until(pair[1]))
            .max()
            .unwrap()
    }

    /// InnerTube and signed-in requests in each hour from `from`, which the cap limits.
    fn innertube_per_hour(ran: &[(Timestamp, Task)], from: Timestamp) -> Vec<usize> {
        let mut hours = vec![0; 24];
        for (at, task) in ran {
            if task.context() == Context::Rss {
                continue;
            }
            let hour = from.duration_until(*at).as_hours();
            if let Some(count) = usize::try_from(hour).ok().and_then(|h| hours.get_mut(h)) {
                *count += 1;
            }
        }
        hours
    }

    fn mean_after_first_hour(times: &[Timestamp]) -> SignedDuration {
        let steady: Vec<_> = times
            .iter()
            .filter(|at| **at >= start() + SignedDuration::from_hours(1))
            .collect();
        steady[0].duration_until(**steady.last().unwrap())
            / i32::try_from(steady.len() - 1).unwrap()
    }

    #[test]
    fn channels_poll_at_full_rate_within_the_budget() {
        // A members feed that answers 404 is polled as often as one that exists.
        for (mode, members, channels, live_gap, hourly) in [
            (Mode::Foreground, false, 9, SignedDuration::from_mins(5), 12),
            (Mode::Foreground, true, 9, SignedDuration::from_mins(5), 12),
            (Mode::Tray, true, 14, SignedDuration::from_mins(15), 4),
        ] {
            let mut schedule = watched(channels, mode);
            let end = start() + SignedDuration::from_hours(25);
            let ran = simulate(
                &mut schedule,
                &mut Backoffs::default(),
                start(),
                end,
                |task, _| match task {
                    Task::Poll {
                        poll: Poll::Feed(Feed::Members),
                        ..
                    } if !members => Outcome::Done,
                    _ => Outcome::Done,
                },
            );
            let label = format!("{mode:?} members={members}");
            let slack = SignedDuration::from_secs(2 * JITTER_SECONDS)
                + mode.spacing() * i32::try_from(channels).unwrap();
            // The catch-up polls at launch take part of the first hour.
            let steady_gap = |times: &Vec<Timestamp>| {
                let hour = start() + SignedDuration::from_hours(1);
                let skip = times.iter().take_while(|at| **at < hour).count();
                largest_gap(&times[skip.saturating_sub(1)..])
            };
            for times in polls(&ran, Poll::Live).values() {
                assert!(steady_gap(times) <= live_gap + slack, "{label}");
            }
            // Feeds have their own pacer, a few seconds per request.
            let feed_slack = SignedDuration::from_secs(2 * JITTER_SECONDS)
                + SignedDuration::from_secs(3) * i32::try_from(2 * channels).unwrap();
            for feed in [Feed::Uploads, Feed::Members] {
                let feeds = polls(&ran, Poll::Feed(feed));
                assert_eq!(feeds.len(), channels);
                for times in feeds.values() {
                    assert!(steady_gap(times) <= FEED_EVERY + feed_slack, "{label}");
                }
            }
            // Skip the first hour's catch-up, and the daily recent sweeps in the last.
            let steady = &innertube_per_hour(&ran, start())[1..23];
            assert!(
                steady.iter().all(|&n| n <= channels * hourly + channels),
                "{label} {steady:?}"
            );
            let budget = 3600 / mode.spacing().as_secs();
            assert!(
                innertube_per_hour(&ran, start())
                    .iter()
                    .all(|&n| n as i64 <= budget),
                "{label}"
            );
        }
    }

    #[test]
    fn more_channels_stretch_the_live_interval_evenly_and_leave_the_feeds_alone() {
        let mut schedule = watched(20, Mode::Foreground);
        let end = start() + SignedDuration::from_hours(6);
        let ran = simulate(
            &mut schedule,
            &mut Backoffs::default(),
            start(),
            end,
            |_, _| Outcome::Done,
        );
        assert!(innertube_per_hour(&ran, start()).iter().all(|&n| n <= 120));
        let live = polls(&ran, Poll::Live);
        let feed = polls(&ran, Poll::Feed(Feed::Uploads));
        let members = polls(&ran, Poll::Feed(Feed::Members));
        assert_eq!((live.len(), feed.len(), members.len()), (20, 20, 20));
        // 20 channels need 240 Live polls an hour against a cap of 120, so the Live interval
        // stretches to about 10 minutes.
        for times in live.values() {
            let mean = mean_after_first_hour(times);
            assert!(
                mean >= SignedDuration::from_mins(9) && mean <= SignedDuration::from_mins(11),
                "{mean:?}"
            );
            assert!(largest_gap(times) <= SignedDuration::from_mins(14));
        }
        for times in feed.values().chain(members.values()) {
            let mean = mean_after_first_hour(times);
            assert!(
                mean >= SignedDuration::from_mins(14) && mean <= SignedDuration::from_mins(16),
                "{mean:?}"
            );
        }
    }

    #[test]
    fn feed_polls_take_no_innertube_slot() {
        let mut schedule = watched(1, Mode::Tray);
        let ran = simulate(
            &mut schedule,
            &mut Backoffs::default(),
            start(),
            start() + SignedDuration::from_secs(10),
            |_, _| Outcome::Done,
        );
        // Both feeds a few seconds apart, and the Live tab at once, although the tray spaces
        // InnerTube requests a minute apart.
        let times: Vec<_> = ran.iter().map(|(at, task)| (*at, task.context())).collect();
        assert_eq!(times.len(), 3, "{times:?}");
        let feeds: Vec<_> = times
            .iter()
            .filter(|(_, context)| *context == Context::Rss)
            .map(|(at, _)| *at)
            .collect();
        let apart = feeds[0].duration_until(feeds[1]);
        assert!(apart >= FEED_SPACING && apart < FEED_SPACING + SignedDuration::from_secs(1));
        assert!(
            times
                .iter()
                .any(|(_, context)| *context == Context::Innertube)
        );
    }

    #[test]
    fn sweeps_get_a_share_of_the_pacer_when_polls_never_catch_up() {
        let mut schedule = watched(30, Mode::Foreground);
        let (id, source) = channel(30);
        schedule.watch(id, &source, true, None, None, start());
        let mut pages = 0;
        let ran = simulate(
            &mut schedule,
            &mut Backoffs::default(),
            start(),
            start() + SignedDuration::from_hours(2),
            |task, _| match task {
                Task::Sweep { .. } if pages < 30 => {
                    pages += 1;
                    Outcome::More
                }
                _ => Outcome::Done,
            },
        );
        let sweeps = ran
            .iter()
            .filter(|(_, task)| matches!(task, Task::Sweep { .. }))
            .count();
        // About one page every 5 minutes in the foreground.
        assert!(sweeps >= 20, "{sweeps}");
        assert!(innertube_per_hour(&ran, start()).iter().all(|&n| n <= 120));
    }

    #[test]
    fn a_failed_sweep_tries_again_within_the_hour() {
        let mut schedule = Schedule::new(Mode::Foreground);
        let (id, source) = channel(0);
        schedule.watch(id, &source, true, None, None, start());
        let mut failures = 1;
        let ran = simulate(
            &mut schedule,
            &mut Backoffs::default(),
            start(),
            start() + SignedDuration::from_hours(2),
            |task, _| match task {
                Task::Sweep { .. } if failures > 0 => {
                    failures -= 1;
                    Outcome::Failed
                }
                _ => Outcome::Done,
            },
        );
        let sweeps: Vec<_> = ran
            .iter()
            .filter(|(_, task)| matches!(task, Task::Sweep { .. }))
            .map(|(at, _)| *at)
            .collect();
        assert_eq!(sweeps.len(), 2);
        assert!(sweeps[0].duration_until(sweeps[1]) <= SignedDuration::from_mins(61));
    }

    #[test]
    fn sources_keep_distinct_phases() {
        let mut phases: Vec<_> = (0..10)
            .map(|n| slot_after(&channel(n).1, FEED_EVERY, start()).as_second() % 900)
            .collect();
        phases.sort_unstable();
        let crowded = phases
            .windows(2)
            .filter(|pair| pair[1] - pair[0] < 5)
            .count();
        assert!(crowded <= 1, "{phases:?}");
    }

    #[test]
    fn downtime_gets_one_catch_up_poll_per_source_and_nothing_is_replayed() {
        let mut schedule = watched(3, Mode::Foreground);
        let mut backoffs = Backoffs::default();
        let hour = start() + SignedDuration::from_hours(1);
        simulate(&mut schedule, &mut backoffs, start(), hour, |_, _| {
            Outcome::Done
        });
        // Asleep for two days, then awake for 5 minutes.
        let wake = hour + SignedDuration::from_hours(48);
        schedule.catch_up(wake);
        let ran = simulate(
            &mut schedule,
            &mut backoffs,
            wake,
            wake + SignedDuration::from_mins(5),
            |_, _| Outcome::Done,
        );
        // A source's next slot can follow its catch-up poll.
        for kind in [
            Poll::Live,
            Poll::Feed(Feed::Uploads),
            Poll::Feed(Feed::Members),
        ] {
            let times = polls(&ran, kind);
            assert_eq!(times.len(), 3);
            assert!(times.values().all(|times| (1..=2).contains(&times.len())));
        }
        // The overdue recent and full sweeps start once each.
        let sweeps: Vec<_> = ran
            .iter()
            .filter_map(|(_, task)| match task {
                Task::Sweep { sweep, .. } => Some(*sweep),
                _ => None,
            })
            .collect();
        assert!(sweeps.len() <= 3, "{sweeps:?}");
    }

    #[test]
    fn each_context_backs_off_alone_until_a_success() {
        for limited in [Context::Rss, Context::Innertube] {
            let mut schedule = watched(2, Mode::Foreground);
            let mut backoffs = Backoffs::default();
            let mut refusals = 3;
            let ran = simulate(
                &mut schedule,
                &mut backoffs,
                start(),
                start() + SignedDuration::from_hours(3),
                |task, _| {
                    if task.context() == limited && refusals > 0 {
                        refusals -= 1;
                        Outcome::Throttled
                    } else {
                        Outcome::Done
                    }
                },
            );
            let times: Vec<_> = ran
                .iter()
                .filter(|(_, task)| task.context() == limited)
                .map(|(at, _)| *at)
                .collect();
            // Refused at 0, then 15 and 30 minutes of backoff, then requests resume.
            assert_eq!(times[1], times[0] + SignedDuration::from_mins(15));
            assert_eq!(times[2], times[1] + SignedDuration::from_mins(30));
            assert!(times[3] >= times[2] + SignedDuration::from_hours(1));
            assert_eq!(*backoffs.of(limited), Backoff::default());
            // The other context kept its rate meanwhile.
            let other = if limited == Context::Rss {
                polls(&ran, Poll::Live)
            } else {
                polls(&ran, Poll::Feed(Feed::Uploads))
            };
            let every = if limited == Context::Rss {
                Mode::Foreground.live_every()
            } else {
                FEED_EVERY
            };
            for times in other.values() {
                assert!(
                    largest_gap(times) <= every + SignedDuration::from_mins(1),
                    "{limited:?}"
                );
            }
        }
        let mut capped = Backoff::default();
        let until = (0..10).fold(start(), |_, _| capped.throttled(start()));
        assert_eq!(until, start() + SignedDuration::from_hours(6));
    }

    #[test]
    fn a_gap_in_the_feed_sweeps_once_and_a_channel_without_a_live_tab_skips_it() {
        let mut schedule = Schedule::new(Mode::Foreground);
        let (id, source) = channel(1);
        schedule.watch(id, &source, false, Some(start()), None, start());
        let mut first = true;
        let ran = simulate(
            &mut schedule,
            &mut Backoffs::default(),
            start(),
            start() + SignedDuration::from_hours(1),
            |task, _| match task {
                Task::Poll {
                    poll: Poll::Feed(Feed::Uploads),
                    ..
                } if std::mem::take(&mut first) => Outcome::Gap,
                _ => Outcome::Done,
            },
        );
        assert!(polls(&ran, Poll::Live).is_empty());
        // At once, then 4 slots of 15 minutes.
        assert_eq!(polls(&ran, Poll::Feed(Feed::Uploads))[&source].len(), 5);
        let sweeps = ran
            .iter()
            .filter(|(_, task)| matches!(task, Task::Sweep { .. }))
            .count();
        assert_eq!(sweeps, 1);
        // A gap in the public feed lists no members-only uploads.
        assert!(
            !ran.iter()
                .any(|(_, task)| matches!(task, Task::Members { .. }))
        );
    }

    #[test]
    fn a_full_sweep_or_a_members_gap_lists_members_once_beside_anonymous_backoff() {
        let mut schedule = Schedule::new(Mode::Foreground);
        let (id, source) = channel(3);
        schedule.watch(id, &source, true, None, None, start());
        let mut backoffs = Backoffs::default();
        let members = |ran: &[(Timestamp, Task)]| {
            ran.iter()
                .filter(|(_, task)| matches!(task, Task::Members { .. }))
                .count()
        };
        // The first full sweep queues a listing of two pages.
        let mut pages = 0;
        let ran = simulate(
            &mut schedule,
            &mut backoffs,
            start(),
            start() + SignedDuration::from_mins(10),
            |task, _| match task {
                Task::Members { .. } if pages == 0 => {
                    pages += 1;
                    Outcome::More
                }
                _ => Outcome::Done,
            },
        );
        assert_eq!(members(&ran), 2);
        let full = ran
            .iter()
            .position(|(_, task)| matches!(task, Task::Sweep { .. }))
            .unwrap();
        let listed = ran
            .iter()
            .position(|(_, task)| matches!(task, Task::Members { .. }))
            .unwrap();
        assert!(full < listed);

        // A members gap queues another, which runs while anonymous InnerTube backs off.
        let now = start() + SignedDuration::from_mins(20);
        backoffs.innertube.throttled(now);
        let mut gap = true;
        let ran = simulate(
            &mut schedule,
            &mut backoffs,
            now,
            now + SignedDuration::from_mins(14),
            |task, _| match task {
                Task::Poll {
                    poll: Poll::Feed(Feed::Members),
                    ..
                } if std::mem::take(&mut gap) => Outcome::Gap,
                _ => Outcome::Done,
            },
        );
        assert_eq!(members(&ran), 1);
        assert!(polls(&ran, Poll::Live).is_empty());
        assert!(
            !ran.iter()
                .any(|(_, task)| matches!(task, Task::Sweep { .. }))
        );

        // A listing whose channel a scan holds waits a slot, and runs once the scan lets go.
        let now = now + SignedDuration::from_mins(15);
        schedule.list_members(&source);
        let mut busy = 2;
        let ran = simulate(
            &mut schedule,
            &mut backoffs,
            now,
            now + SignedDuration::from_mins(5),
            |task, _| match task {
                Task::Members { .. } if busy > 0 => {
                    busy -= 1;
                    Outcome::Busy
                }
                _ => Outcome::Done,
            },
        );
        let tried: Vec<_> = ran
            .iter()
            .filter(|(_, task)| matches!(task, Task::Members { .. }))
            .map(|(at, _)| *at)
            .collect();
        assert_eq!(tried.len(), 3);
        assert!(
            tried
                .windows(2)
                .all(|pair| pair[1] - pair[0] >= Mode::Foreground.spacing())
        );
        assert!(schedule.listings.is_empty());

        // Throttling ends a listing at once. A listing queued while the signed-in context backs
        // off, or while no one is signed in, never runs.
        let now = now + SignedDuration::from_mins(30);
        for answer in [Outcome::Throttled, Outcome::Done] {
            schedule.list_members(&source);
            if answer == Outcome::Done {
                backoffs.signed_in.throttled(now);
            }
            let ran = simulate(
                &mut schedule,
                &mut backoffs,
                now,
                now + SignedDuration::from_mins(5),
                |task, _| match task {
                    Task::Members { .. } => answer,
                    _ => Outcome::Done,
                },
            );
            let expected = usize::from(answer == Outcome::Throttled);
            assert_eq!(members(&ran), expected, "{answer:?}");
            assert!(schedule.listings.is_empty());
            backoffs.signed_in = Backoff::default();
        }
    }

    #[test]
    fn the_tray_switches_rates_and_a_source_without_a_full_scan_sweeps_first() {
        let mut schedule = Schedule::new(Mode::Tray);
        let (id, source) = channel(2);
        schedule.watch(id, &source, true, None, None, start());
        assert!(matches!(
            schedule.next(start(), Blocked::default()),
            Next::Run(Task::Poll { .. })
        ));
        let ran = simulate(
            &mut schedule,
            &mut Backoffs::default(),
            start(),
            start() + SignedDuration::from_mins(20),
            |task, _| match task {
                Task::Sweep { .. } => Outcome::Busy,
                _ => Outcome::Done,
            },
        );
        assert!(ran.iter().any(|(_, task)| task
            == &Task::Sweep {
                source: source.clone(),
                sweep: Sweep::Full
            }));
        let now = start() + SignedDuration::from_mins(20);
        schedule.set_mode(Mode::Foreground, now);
        let next_live = polls(
            &simulate(
                &mut schedule,
                &mut Backoffs::default(),
                now,
                now + SignedDuration::from_secs(5 * 60 + JITTER_SECONDS + 1),
                |_, _| Outcome::Done,
            ),
            Poll::Live,
        );
        assert!(!next_live[&source].is_empty());
    }
}
