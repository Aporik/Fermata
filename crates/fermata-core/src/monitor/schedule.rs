//! When each subscribed source is polled. The `Monitoring` row of the roadmap holds the policy.
//!
//! [`Schedule`] is a pure state machine over the time it is given, so tests drive it with a
//! fake clock. One request runs per [`Task`], and the pacer spaces tasks by the mode's spacing.

use std::collections::{BTreeMap, VecDeque};

use jiff::{SignedDuration, Timestamp};

use crate::archive::{ChannelId, SourceId};
use crate::fnv1a;
use crate::youtube::catalog::Feed;

const FEED_EVERY: SignedDuration = SignedDuration::from_mins(15);
/// A members feed that does not exist is polled this often, in case the channel opens one.
const ABSENT_EVERY: SignedDuration = SignedDuration::from_hours(24);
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

    /// The least time between two background requests.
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
}

impl Task {
    pub fn source(&self) -> &SourceId {
        match self {
            Self::Poll { source, .. } | Self::Sweep { source, .. } => source,
        }
    }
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
    /// The feed failed or shares no video with the previous feed, so a recent sweep follows.
    Gap,
    /// The channel has no members feed.
    Absent,
    /// The request failed. A sweep gives up until its next turn.
    Failed,
    /// YouTube limited the request. The caller has backed off its context.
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
    /// Since when the sweep at the front has waited for polls.
    sweep_waits: Option<Timestamp>,
    /// The pacer. No task runs before this time.
    ready: Option<Timestamp>,
}

impl Schedule {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            watches: BTreeMap::new(),
            sweeps: VecDeque::new(),
            sweep_waits: None,
            ready: None,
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

    /// The task to run now, or when to ask again. `blocked` is the end of the context's backoff.
    pub fn next(&mut self, now: Timestamp, blocked: Option<Timestamp>) -> Next {
        if self.watches.is_empty() {
            return Next::Idle;
        }
        if let Some(until) = blocked.filter(|until| *until > now) {
            return Next::At(until);
        }
        if let Some(ready) = self.ready.filter(|ready| *ready > now) {
            return Next::At(ready);
        }
        self.start_due_sweeps(now);
        // The poll that is most overdue for its interval goes first, so when the pacer cannot
        // keep up, every interval stretches by the same factor.
        let live_every = self.mode.live_every();
        let due = self
            .watches
            .iter()
            .flat_map(|(source, watch)| {
                let live = watch
                    .live_tab
                    .then_some((watch.live, live_every, source, Poll::Live));
                [
                    Some((watch.feed, FEED_EVERY, source, Poll::Feed(Feed::Uploads))),
                    Some((watch.members, FEED_EVERY, source, Poll::Feed(Feed::Members))),
                    live,
                ]
            })
            .flatten()
            .filter(|(at, _, _, _)| *at <= now)
            .max_by(|a, b| {
                let late = |(at, every, _, _): &(Timestamp, SignedDuration, _, _)| {
                    at.duration_until(now).as_secs_f64() / every.as_secs_f64()
                };
                late(a).total_cmp(&late(b)).then(b.0.cmp(&a.0))
            });
        if let Some((source, sweep)) = self.sweeps.front() {
            let waits = *self.sweep_waits.get_or_insert(now);
            if due.is_none() || waits + self.mode.spacing() * SWEEP_SHARE <= now {
                return Next::Run(Task::Sweep {
                    source: source.clone(),
                    sweep: *sweep,
                });
            }
        } else {
            self.sweep_waits = None;
        }
        if let Some((_, _, source, poll)) = due {
            return Next::Run(Task::Poll {
                source: source.clone(),
                poll,
            });
        }
        let earliest = self
            .watches
            .values()
            .flat_map(|watch| {
                let live = watch.live_tab.then_some(watch.live);
                [
                    Some(watch.feed),
                    Some(watch.members),
                    live,
                    Some(watch.recent),
                    Some(watch.full),
                ]
            })
            .flatten()
            .min()
            .expect("a watch has times");
        Next::At(earliest)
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
            Task::Sweep { .. } => self.sweep_waits.unwrap_or(now),
        }
    }

    /// Records how `task` ended at `now`.
    pub fn finished(&mut self, task: &Task, outcome: Outcome, now: Timestamp) {
        if outcome != Outcome::Busy {
            self.ready = Some(now + self.mode.spacing());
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
                        let every = match outcome {
                            Outcome::Absent => ABSENT_EVERY,
                            _ => FEED_EVERY,
                        };
                        watch.members = slot_after(source, every, now);
                    }
                }
                if outcome == Outcome::Gap
                    && !self.sweeps.iter().any(|(queued, _)| queued == source)
                {
                    self.sweeps.push_back((source.clone(), Sweep::Recent));
                }
            }
            Task::Sweep { source, sweep } => {
                self.sweep_waits = None;
                if matches!(outcome, Outcome::More | Outcome::Throttled) {
                    return;
                }
                self.sweeps
                    .retain(|queued| queued != &(source.clone(), *sweep));
                let Some(watch) = self.watches.get_mut(source) else {
                    return;
                };
                match (outcome, sweep) {
                    (Outcome::Done, _) => watch.recent = now + RECENT_EVERY,
                    (_, Sweep::Full) => watch.full = now + SWEEP_RETRY,
                    (_, Sweep::Recent) => watch.recent = now + SWEEP_RETRY,
                }
            }
        }
    }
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

    /// Runs the schedule against a fake clock until `end`, answering every task with `answer`,
    /// and returns when each task ran.
    fn simulate(
        schedule: &mut Schedule,
        backoff: &mut Backoff,
        from: Timestamp,
        end: Timestamp,
        mut answer: impl FnMut(&Task, Timestamp) -> Outcome,
    ) -> Vec<(Timestamp, Task)> {
        let mut now = from;
        let mut ran = Vec::new();
        while now < end {
            match schedule.next(now, backoff.until(now)) {
                Next::Idle => break,
                Next::At(at) => now = at,
                Next::Run(task) => {
                    let outcome = answer(&task, now);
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

    fn per_hour(ran: &[(Timestamp, Task)], from: Timestamp) -> Vec<usize> {
        let mut hours = vec![0; 24];
        for (at, _) in ran {
            let hour = from.duration_until(*at).as_hours();
            if let Some(count) = usize::try_from(hour).ok().and_then(|h| hours.get_mut(h)) {
                *count += 1;
            }
        }
        hours
    }

    #[test]
    fn channels_poll_at_full_rate_within_the_budget() {
        // Most channels have no members feed, which costs one request a day.
        for (mode, members, channels, live_gap, hourly) in [
            (Mode::Foreground, false, 7, SignedDuration::from_mins(5), 16),
            (Mode::Tray, false, 7, SignedDuration::from_mins(15), 8),
            (Mode::Foreground, true, 5, SignedDuration::from_mins(5), 20),
            (Mode::Tray, true, 4, SignedDuration::from_mins(15), 12),
        ] {
            let mut schedule = watched(channels, mode);
            let end = start() + SignedDuration::from_hours(25);
            let ran = simulate(
                &mut schedule,
                &mut Backoff::default(),
                start(),
                end,
                |task, _| match task {
                    Task::Poll {
                        poll: Poll::Feed(Feed::Members),
                        ..
                    } if !members => Outcome::Absent,
                    _ => Outcome::Done,
                },
            );
            let label = format!("{mode:?} members={members}");
            let slack = SignedDuration::from_secs(2 * JITTER_SECONDS)
                + mode.spacing() * i32::try_from(channels).unwrap();
            // The catch-up polls at launch take up to a third of the first hour in the tray.
            let steady_gap = |times: &Vec<Timestamp>| {
                let hour = start() + SignedDuration::from_hours(1);
                let skip = times.iter().take_while(|at| **at < hour).count();
                largest_gap(&times[skip.saturating_sub(1)..])
            };
            for times in polls(&ran, Poll::Live).values() {
                assert!(steady_gap(times) <= live_gap + slack, "{label}");
            }
            for feed in [Feed::Uploads, Feed::Members] {
                let feeds = polls(&ran, Poll::Feed(feed));
                assert_eq!(feeds.len(), channels);
                if feed == Feed::Members && !members {
                    // At launch, then once a day.
                    assert!(feeds.values().all(|times| times.len() == 2), "{label}");
                    continue;
                }
                for times in feeds.values() {
                    assert!(steady_gap(times) <= FEED_EVERY + slack, "{label}");
                }
            }
            // Skip the first hour's catch-up, and the daily recent sweeps in the last.
            let steady = &per_hour(&ran, start())[1..23];
            // Each source also sweeps its recent items and polls an absent members feed once a
            // day.
            assert!(
                steady
                    .iter()
                    .all(|&n| n <= channels * hourly + 2 * channels),
                "{label} {steady:?}"
            );
            let budget = 3600 / mode.spacing().as_secs();
            assert!(per_hour(&ran, start()).iter().all(|&n| n as i64 <= budget));
        }
    }

    #[test]
    fn more_channels_stretch_every_interval_evenly_under_the_cap() {
        let mut schedule = watched(20, Mode::Foreground);
        let end = start() + SignedDuration::from_hours(6);
        let ran = simulate(
            &mut schedule,
            &mut Backoff::default(),
            start(),
            end,
            |_, _| Outcome::Done,
        );
        assert!(per_hour(&ran, start()).iter().all(|&n| n <= 120));
        let live = polls(&ran, Poll::Live);
        let feed = polls(&ran, Poll::Feed(Feed::Uploads));
        let members = polls(&ran, Poll::Feed(Feed::Members));
        assert_eq!((live.len(), feed.len(), members.len()), (20, 20, 20));
        let mean = |times: &Vec<Timestamp>| {
            let steady: Vec<_> = times
                .iter()
                .filter(|at| **at >= start() + SignedDuration::from_hours(1))
                .collect();
            steady[0].duration_until(**steady.last().unwrap())
                / i32::try_from(steady.len() - 1).unwrap()
        };
        // 20 channels need about 400 requests an hour against a cap of 120, so every interval
        // stretches by about 3.3: the Live tab to about 17 minutes and each feed to about 50.
        for times in live.values() {
            let mean = mean(times);
            assert!(
                mean >= SignedDuration::from_mins(14) && mean <= SignedDuration::from_mins(20),
                "{mean:?}"
            );
            assert!(largest_gap(times) <= SignedDuration::from_mins(25));
        }
        for times in feed.values().chain(members.values()) {
            let mean = mean(times);
            assert!(
                mean >= SignedDuration::from_mins(40) && mean <= SignedDuration::from_mins(60),
                "{mean:?}"
            );
        }
    }

    #[test]
    fn sweeps_get_a_share_of_the_pacer_when_polls_never_catch_up() {
        let mut schedule = watched(20, Mode::Foreground);
        let (id, source) = channel(20);
        schedule.watch(id, &source, true, None, None, start());
        let mut pages = 0;
        let ran = simulate(
            &mut schedule,
            &mut Backoff::default(),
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
        assert!(per_hour(&ran, start()).iter().all(|&n| n <= 120));
    }

    #[test]
    fn a_failed_sweep_tries_again_within_the_hour() {
        let mut schedule = Schedule::new(Mode::Foreground);
        let (id, source) = channel(0);
        schedule.watch(id, &source, true, None, None, start());
        let mut failures = 1;
        let ran = simulate(
            &mut schedule,
            &mut Backoff::default(),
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
        let mut backoff = Backoff::default();
        let hour = start() + SignedDuration::from_hours(1);
        simulate(&mut schedule, &mut backoff, start(), hour, |_, _| {
            Outcome::Done
        });
        // Asleep for two days, then awake for 5 minutes.
        let wake = hour + SignedDuration::from_hours(48);
        schedule.catch_up(wake);
        let ran = simulate(
            &mut schedule,
            &mut backoff,
            wake,
            wake + SignedDuration::from_mins(5),
            |_, _| Outcome::Done,
        );
        // Nine catch-up polls need four and a half minutes of pacing. A source's next slot can
        // follow.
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
                Task::Poll { .. } => None,
            })
            .collect();
        assert!(sweeps.len() <= 3, "{sweeps:?}");
    }

    #[test]
    fn throttling_backs_off_every_request_until_a_success() {
        let mut schedule = watched(2, Mode::Foreground);
        let mut backoff = Backoff::default();
        let mut refusals = 3;
        let ran = simulate(
            &mut schedule,
            &mut backoff,
            start(),
            start() + SignedDuration::from_hours(3),
            |_, _| {
                if refusals > 0 {
                    refusals -= 1;
                    Outcome::Throttled
                } else {
                    Outcome::Done
                }
            },
        );
        let times: Vec<_> = ran.iter().map(|(at, _)| *at).collect();
        // Refused at 0, then 15 and 30 minutes of backoff, then requests resume.
        assert_eq!(times[1], times[0] + SignedDuration::from_mins(15));
        assert_eq!(times[2], times[1] + SignedDuration::from_mins(30));
        assert!(times[3] >= times[2] + SignedDuration::from_hours(1));
        assert_eq!(backoff, Backoff::default());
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
            &mut Backoff::default(),
            start(),
            start() + SignedDuration::from_hours(1),
            |task, _| match task {
                Task::Poll { .. } if std::mem::take(&mut first) => Outcome::Gap,
                Task::Sweep { .. } => Outcome::Done,
                Task::Poll { .. } => Outcome::Done,
            },
        );
        assert!(polls(&ran, Poll::Live).is_empty());
        // At once, then 4 slots of 15 minutes.
        assert_eq!(polls(&ran, Poll::Feed(Feed::Uploads))[&source].len(), 5);
        let sweeps: Vec<_> = ran
            .iter()
            .filter(|(_, task)| matches!(task, Task::Sweep { .. }))
            .collect();
        assert_eq!(sweeps.len(), 1);
    }

    #[test]
    fn the_tray_switches_rates_and_a_source_without_a_full_scan_sweeps_first() {
        let mut schedule = Schedule::new(Mode::Tray);
        let (id, source) = channel(2);
        schedule.watch(id, &source, true, None, None, start());
        assert!(matches!(
            schedule.next(start(), None),
            Next::Run(Task::Poll { .. })
        ));
        let ran = simulate(
            &mut schedule,
            &mut Backoff::default(),
            start(),
            start() + SignedDuration::from_mins(20),
            |task, _| match task {
                Task::Sweep { .. } => Outcome::Busy,
                Task::Poll { .. } => Outcome::Done,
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
                &mut Backoff::default(),
                now,
                now + SignedDuration::from_secs(5 * 60 + JITTER_SECONDS + 1),
                |_, _| Outcome::Done,
            ),
            Poll::Live,
        );
        assert!(!next_live[&source].is_empty());
    }
}
