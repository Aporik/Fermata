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
    steady[0].duration_until(**steady.last().unwrap()) / i32::try_from(steady.len() - 1).unwrap()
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

#[test]
fn a_watch_page_probe_runs_even_while_live_polls_are_always_due() {
    for (mode, count) in [(Mode::Foreground, 15), (Mode::Tray, 20)] {
        let mut schedule = watched(count, mode);
        let item: ItemId = "00000000-0000-4000-8000-000000000009".parse().unwrap();
        let due = start() + SignedDuration::from_mins(60);
        schedule.set_probes([(item, "v".to_owned(), due)]);
        let ran = simulate(
            &mut schedule,
            &mut Backoffs::default(),
            start(),
            start() + SignedDuration::from_hours(3),
            |_, _| Outcome::Done,
        );
        let at = (ran.iter())
            .find(|(_, task)| matches!(task, Task::Probe { .. }))
            .map(|(at, _)| *at)
            .expect("the probe ran");
        assert!(
            at <= due + mode.spacing() * (SWEEP_SHARE + 1),
            "{mode:?} with {count} channels probed at {at}"
        );
    }
}

#[test]
fn watch_pages_overdue_at_launch_leave_the_live_catch_up_its_slots() {
    let mut schedule = watched(5, Mode::Foreground);
    let probes: Vec<_> = (0..20)
        .map(|n| {
            let item = format!("00000000-0000-4000-8000-{n:012}").parse().unwrap();
            (
                item,
                "v".to_owned(),
                start() - SignedDuration::from_hours(1),
            )
        })
        .collect();
    schedule.set_probes(probes);
    let ran = simulate(
        &mut schedule,
        &mut Backoffs::default(),
        start(),
        start() + SignedDuration::from_mins(3),
        |_, _| Outcome::Done,
    );
    let first: Vec<_> = (ran.iter())
        .filter(|(_, task)| task.context() == Context::Innertube)
        .take(5)
        .collect();
    assert!(
        (first.iter()).all(|(_, task)| matches!(
            task,
            Task::Poll {
                poll: Poll::Live,
                ..
            }
        )),
        "{first:?}"
    );
}
