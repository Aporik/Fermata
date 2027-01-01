use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;
use crate::archive::Archive;
use crate::discovery::{Listing, Sighting};
use crate::promotion::{Progress, SettleReason, Settled};

fn start() -> Timestamp {
    "2026-12-17T00:00:00Z".parse().unwrap()
}

fn item(n: u8) -> ItemId {
    format!("00000000-0000-4000-8000-0000000000{n:02}")
        .parse()
        .unwrap()
}

struct Fake {
    signed_in: AtomicBool,
    session: AtomicU64,
    sign_in: AtomicU64,
}

impl Fake {
    /// The person signs in, or signs in again.
    fn sign_in_again(&self) {
        self.signed_in.store(true, Ordering::Relaxed);
        self.session.fetch_add(1, Ordering::Relaxed);
        self.sign_in.fetch_add(1, Ordering::Relaxed);
    }
}

impl Account for Fake {
    fn signed_in(&self) -> bool {
        self.signed_in.load(Ordering::Relaxed)
    }

    fn session(&self) -> u64 {
        self.session.load(Ordering::Relaxed)
    }

    fn sign_in(&self) -> Option<u64> {
        self.signed_in()
            .then(|| self.sign_in.load(Ordering::Relaxed))
    }
}

/// A queue with a fake clock that answers every attempt with whatever `youtube` says.
struct Queue {
    workspace: Mutex<Workspace>,
    anonymous: Mutex<Backoff>,
    signed_in: Mutex<Backoff>,
    account: Fake,
    now: Timestamp,
    /// How long each attempt takes.
    took: SignedDuration,
    /// When each attempt started.
    ran: Vec<Timestamp>,
    /// Last, so the files inside close before it goes.
    _dir: tempfile::TempDir,
}

impl Queue {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        Self {
            _dir: dir,
            workspace: Mutex::new(workspace),
            anonymous: Mutex::default(),
            signed_in: Mutex::default(),
            account: Fake {
                signed_in: AtomicBool::new(false),
                session: AtomicU64::new(0),
                sign_in: AtomicU64::new(0),
            },
            now: start(),
            took: SignedDuration::ZERO,
            ran: Vec::new(),
        }
    }

    fn enqueue(&mut self, item: ItemId, origin: Origin) -> Job {
        let workspace = &mut lock(&self.workspace);
        enqueue(
            workspace,
            item,
            Purpose::Media,
            Quality::Best,
            origin,
            self.now,
        )
        .unwrap()
    }

    /// Ends the recording of an item that the Archive no longer holds, so nothing follows it.
    fn miss(&self, item: ItemId) {
        let archive = Archive::create(self._dir.path().join("archive")).unwrap();
        let ended = crate::live::jobs::Ending::Missed {
            detail: "ended".into(),
            context: Context::Anonymous,
            over: None,
        };
        let workspace = &mut lock(&self.workspace);
        let end = crate::live::jobs::end(&archive, workspace, item, ended, start()).unwrap();
        assert_eq!(end.next, None);
    }

    fn job(&self, item: ItemId) -> Job {
        lock(&self.workspace)
            .job(item, Purpose::Media)
            .unwrap()
            .unwrap()
    }

    /// Runs the queue until `until` or until nothing waits for a time. Each attempt ends in the
    /// context it started in.
    fn run(&mut self, until: Timestamp, mut youtube: impl FnMut(&Job) -> Outcome) {
        self.run_in(until, |job| (youtube(job), job.context));
    }

    /// Runs the queue like [`Queue::run`], with each attempt ending in the context it names.
    fn run_in(&mut self, until: Timestamp, mut youtube: impl FnMut(&Job) -> (Outcome, Context)) {
        while self.now <= until {
            let now = Cell::new(self.now);
            let next = run_next(
                &self.workspace,
                &self.anonymous,
                &self.signed_in,
                &self.account,
                &[],
                || now.get(),
                |job| {
                    self.ran.push(now.get());
                    now.set(now.get() + self.took);
                    Some(youtube(job))
                },
            )
            .unwrap();
            self.now = now.get();
            match next {
                Next::Ran(_) | Next::Recording { .. } | Next::Abandoned(_) => {}
                Next::At(at) => self.now = at,
                Next::Idle => break,
            }
        }
    }
}

fn failed(reason: FailureReason) -> Outcome {
    Outcome::Failed {
        reason,
        detail: format!("{reason:?}"),
    }
}

fn hours(n: i64) -> SignedDuration {
    SignedDuration::from_hours(n)
}

/// A media save of `item` whose attempt has not been stored.
fn media(item: ItemId) -> Job {
    fresh(item, Purpose::Media, Quality::Best, Origin::User, start())
}

#[test]
fn unavailable_retries_at_1_24_and_72_hours_and_only_a_person_reopens_it() {
    let mut queue = Queue::new();
    queue.enqueue(item(1), Origin::Rule(RuleId(1)));
    queue.run(start() + hours(200), |_| failed(FailureReason::Unavailable));
    assert_eq!(
        queue.ran,
        [
            start(),
            start() + hours(1),
            start() + hours(24),
            start() + hours(72)
        ]
    );
    let job = queue.job(item(1));
    assert_eq!((job.state, job.attempts), (State::Ended, 4));

    // Finding it again or restarting never resets the budget.
    queue.enqueue(item(1), Origin::Rule(RuleId(1)));
    recover(&mut lock(&queue.workspace), queue.now).unwrap();
    assert_eq!(queue.job(item(1)).state, State::Ended);

    let reopened = queue.enqueue(item(1), Origin::User);
    assert_eq!(
        (reopened.state, reopened.round, reopened.attempts),
        (State::Waiting, 2, 0)
    );
    queue.run(queue.now, |_| Outcome::Done);
    assert_eq!(queue.job(item(1)).state, State::Done);
}

#[test]
fn other_failures_back_off_with_jitter_and_end_after_8_attempts() {
    let mut queue = Queue::new();
    queue.enqueue(item(2), Origin::User);
    queue.run(start() + hours(100), |_| failed(FailureReason::Transient));
    assert_eq!(queue.ran.len(), 8);
    for (pair, delay) in queue.ran.windows(2).zip(OTHER) {
        let gap = pair[0].duration_until(pair[1]);
        assert!(
            gap >= delay * 4 / 5 && gap <= delay * 6 / 5,
            "{gap:?} for {delay:?}"
        );
    }
    let job = queue.job(item(2));
    assert_eq!(
        (job.state, job.failure),
        (State::Ended, Some(Failure::Other))
    );
}

#[test]
fn a_limited_save_shows_the_backoff_end_only_while_waiting() {
    let mut queue = Queue::new();
    queue.enqueue(item(3), Origin::User);
    queue.run(start(), |_| failed(FailureReason::Limited));
    let job = queue.job(item(3));
    let retry =
        |now| RetryTimes::new(now, &queue.account, &queue.anonymous, &queue.signed_in).next(&job);
    let backoff_end = start() + SignedDuration::from_mins(15);
    assert_eq!((job.state, job.at), (State::Waiting, Some(start())));
    assert_eq!(retry(start()), Some(backoff_end));
    assert_eq!(retry(backoff_end), None);
    assert_eq!(retry(backoff_end + hours(1)), None);
}

#[test]
fn rate_limits_spend_no_attempt_and_back_off_the_whole_context() {
    let mut queue = Queue::new();
    queue.enqueue(item(3), Origin::User);
    queue.enqueue(item(4), Origin::User);
    let mut limits = 2;
    queue.run(start() + hours(2), |_| {
        if limits > 0 {
            limits -= 1;
            failed(FailureReason::Limited)
        } else {
            Outcome::Done
        }
    });
    let minutes = SignedDuration::from_mins;
    assert_eq!(
        queue.ran,
        [
            start(),
            start() + minutes(15),
            start() + minutes(45),
            start() + minutes(45)
        ]
    );
    for n in [3, 4] {
        let job = queue.job(item(n));
        assert_eq!((job.state, job.attempts), (State::Done, 1));
    }
    assert_eq!(*lock(&queue.anonymous), Backoff::default());
}

#[test]
fn not_ready_waits_for_the_scheduled_start_then_checks_hourly_for_7_days() {
    let mut queue = Queue::new();
    let scheduled = start() + hours(48);
    let listing = Listing {
        channel: "00000000-0000-4000-8000-000000000099".parse().unwrap(),
        subscribed: start() - hours(1),
        scanned: true,
    };
    let sighting = Sighting {
        published: None,
        broadcast: Some(Some(Broadcast::Upcoming {
            scheduled: Some(scheduled),
        })),
        aired: false,
        seen: start(),
    };
    lock(&queue.workspace)
        .record_discovery(&listing, item(5), &sighting)
        .unwrap();
    queue.enqueue(item(5), Origin::User);
    queue.run(scheduled, |_| failed(FailureReason::NotReady));
    // The stream starts, so the listing no longer names a scheduled start.
    let live = Sighting {
        broadcast: Some(Some(Broadcast::Live)),
        aired: false,
        seen: scheduled,
        ..sighting
    };
    lock(&queue.workspace)
        .record_discovery(&listing, item(5), &live)
        .unwrap();
    queue.run(start() + hours(1000), |_| failed(FailureReason::NotReady));
    assert_eq!(&queue.ran[..3], [start(), scheduled, scheduled + hours(1)]);
    assert_eq!(*queue.ran.last().unwrap(), scheduled + hours(7 * 24));
    let job = queue.job(item(5));
    assert_eq!((job.state, job.attempts), (State::Ended, 0));
}

fn live() -> Outcome {
    Outcome::Live {
        detail: "live".into(),
    }
}

#[test]
fn a_save_that_would_try_again_leaves_its_item_to_the_running_recording() {
    for outcome in [
        live(),
        failed(FailureReason::NotReady),
        Outcome::Interrupted,
    ] {
        leaves_its_item_to_the_running_recording(&outcome);
    }
}

fn leaves_its_item_to_the_running_recording(outcome: &Outcome) {
    let mut queue = Queue::new();
    let record = enqueue(
        &mut lock(&queue.workspace),
        item(20),
        Purpose::Record,
        Quality::Audio,
        Origin::User,
        start(),
    )
    .unwrap();
    crate::live::jobs::running(&mut lock(&queue.workspace), item(20)).unwrap();
    queue.enqueue(item(20), Origin::User);
    queue.run(queue.now, |_| outcome.clone());

    let open = open_jobs(&lock(&queue.workspace)).unwrap();
    let kept: Vec<_> = (open.iter())
        .map(|job| (job.id, job.purpose, job.state, job.quality))
        .collect();
    assert_eq!(
        kept,
        [(record.id, Purpose::Record, State::Running, Quality::Audio)]
    );
}

#[test]
fn only_a_save_by_hand_records_a_live_stream_again() {
    let rule = Origin::Rule(RuleId(1));
    for (origin, recorded, records) in [
        (Origin::User, true, true),
        (rule, true, false),
        (rule, false, true),
        // A batch keeps its saves.
        (Origin::Batch(BatchId(1)), false, false),
    ] {
        let mut queue = Queue::new();
        if recorded {
            enqueue(
                &mut lock(&queue.workspace),
                item(21),
                Purpose::Record,
                Quality::Best,
                rule,
                start(),
            )
            .unwrap();
            queue.miss(item(21));
        }
        queue.enqueue(item(21), origin);
        queue.run(queue.now, |_| live());

        let open = open_jobs(&lock(&queue.workspace)).unwrap();
        let recordings: Vec<_> = (open.iter())
            .filter(|job| job.purpose == Purpose::Record)
            .map(|job| (job.round, job.at, job.origin))
            .collect();
        let expected = (1 + u32::from(recorded), Some(start()), origin);
        assert_eq!(recordings, records.then_some(expected).as_slice());
        let save = queue.job(item(21));
        assert_eq!(
            (save.state, save.at, save.failure, save.attempts),
            (
                State::Waiting,
                Some(start() + hours(1)),
                Some(Failure::NotReady),
                0
            ),
            "{origin:?}"
        );
    }
}

#[test]
fn a_save_that_would_try_again_leaves_its_item_to_the_promotion_that_began_meanwhile() {
    let progress = || Progress::new(item(23), "video".into(), start(), start());
    for (outcome, settled, state) in [
        (failed(FailureReason::NotReady), false, None),
        (failed(FailureReason::Transient), false, None),
        (Outcome::Done, false, Some(State::Done)),
        (failed(FailureReason::NotReady), true, Some(State::Waiting)),
    ] {
        let mut queue = Queue::new();
        let mut promotion = progress();
        promotion.settled = settled.then_some(Settled {
            reason: SettleReason::Requested,
            at: start(),
        });
        lock(&queue.workspace).put_promotion(&promotion).unwrap();
        queue.enqueue(item(23), Origin::User);
        queue.run(queue.now, |_| outcome.clone());
        let left = lock(&queue.workspace)
            .job(item(23), Purpose::Media)
            .unwrap();
        assert_eq!(left.map(|job| job.state), state, "{outcome:?}");
    }

    // The capture was handed off, and the first run of its promotion waits for the runner.
    let mut queue = Queue::new();
    queue.enqueue(item(23), Origin::User);
    run_next(
        &queue.workspace,
        &queue.anonymous,
        &queue.signed_in,
        &queue.account,
        &[],
        start,
        |job| {
            hand_off(&mut lock(&queue.workspace), item(23), Origin::User, start()).unwrap();
            Some((failed(FailureReason::Transient), job.context))
        },
    )
    .unwrap();
    let open = open_jobs(&lock(&queue.workspace)).unwrap();
    let purposes: Vec<_> = open.iter().map(|job| job.purpose).collect();
    assert_eq!(purposes, [Purpose::Promote]);
}

#[test]
fn a_save_that_found_its_stream_live_stays_until_the_recording_starts() {
    let mut queue = Queue::new();
    queue.enqueue(item(22), Origin::User);
    let next = run_next(
        &queue.workspace,
        &queue.anonymous,
        &queue.signed_in,
        &queue.account,
        &[],
        start,
        |job| Some((live(), job.context)),
    );
    let Next::Recording { save, record } = next.unwrap() else {
        panic!("the save queued no recording");
    };
    assert_eq!(queue.job(item(22)), save);

    // The stream ended before a probe found it live, so the save checks for its replay.
    queue.miss(item(22));
    assert_eq!(queue.job(item(22)), save);

    // It came back, and this time the recording starts.
    queue.run(start() + hours(1), |job| match job.purpose {
        Purpose::Media => live(),
        _ => Outcome::Done,
    });
    let workspace = &mut lock(&queue.workspace);
    let running = crate::live::jobs::running(workspace, item(22)).unwrap();
    let running = running.unwrap();
    assert_eq!(
        (running.id, running.round, running.state),
        (record.id, 2, State::Running)
    );
    assert_eq!(workspace.job(item(22), Purpose::Media).unwrap(), None);
}

#[test]
fn a_bot_check_backs_off_like_a_rate_limit() {
    let mut queue = Queue::new();
    queue.enqueue(item(3), Origin::User);
    let mut checks = 1;
    queue.run(start() + hours(2), |_| {
        if checks > 0 {
            checks -= 1;
            failed(FailureReason::BotCheck)
        } else {
            Outcome::Done
        }
    });
    assert_eq!(
        queue.ran,
        [start(), start() + SignedDuration::from_mins(15)]
    );
    let job = queue.job(item(3));
    assert_eq!((job.state, job.attempts), (State::Done, 1));
}

#[test]
fn a_chat_limit_backs_off_its_own_context() {
    let mut queue = Queue::new();
    queue.enqueue(item(3), Origin::User);
    let mut limits = 1;
    queue.run(start() + hours(2), |_| {
        if limits > 0 {
            limits -= 1;
            failed(FailureReason::ChatLimited)
        } else {
            Outcome::Done
        }
    });
    assert_eq!(
        queue.ran,
        [start(), start() + SignedDuration::from_mins(15)]
    );

    // A signed-in limit waits for the signed-in backoff alone.
    let mut queue = Queue::new();
    queue.enqueue(item(4), Origin::User);
    let until = start() + SignedDuration::from_mins(30);
    let mut limits = 1;
    queue.run(start() + hours(2), |_| {
        if limits > 0 {
            limits -= 1;
            Outcome::SignedInLimited {
                until,
                reason: FailureReason::ChatLimited,
                detail: "limited".into(),
            }
        } else {
            Outcome::Done
        }
    });
    assert_eq!(queue.ran, [start(), until]);
    assert_eq!(*lock(&queue.anonymous), Backoff::default());
    let job = queue.job(item(4));
    assert_eq!((job.state, job.attempts), (State::Done, 1));
}

#[test]
fn chat_that_retries_alone_follows_the_account_and_the_signed_in_backoff() {
    let queue = Queue::new();
    queue.account.signed_in.store(true, Ordering::Relaxed);
    let until = start() + SignedDuration::from_mins(30);
    let limited = Outcome::SignedInLimited {
        until,
        reason: FailureReason::ChatLimited,
        detail: "limited".into(),
    };
    let job = retry_alone(
        &mut lock(&queue.workspace),
        &media(item(13)),
        Purpose::Chat,
        limited,
        Context::SignedIn,
        &queue.account,
        queue.now,
    )
    .unwrap();
    assert_eq!(
        (job.state, job.at, job.attempts, job.context),
        (State::Waiting, Some(until), 0, Context::SignedIn)
    );

    let job = retry_alone(
        &mut lock(&queue.workspace),
        &Job {
            sign_in: Some(0),
            ..media(item(14))
        },
        Purpose::Chat,
        failed(FailureReason::SignInRequired),
        Context::SignedIn,
        &queue.account,
        queue.now,
    )
    .unwrap();
    assert_eq!(
        (job.state, job.failure),
        (State::Ended, Some(Failure::NotEntitled))
    );
}

#[test]
fn chat_that_youtube_turned_off_ends_at_once() {
    let mut queue = Queue::new();
    queue.enqueue(item(5), Origin::Rule(RuleId(1)));
    queue.run(start() + hours(200), |_| failed(FailureReason::ChatOff));
    let job = queue.job(item(5));
    assert_eq!(
        (job.state, job.failure, queue.ran.len()),
        (State::Ended, Some(Failure::Unsupported), 1)
    );
}

#[test]
fn expired_cookies_wait_for_a_new_sign_in_while_still_signed_in() {
    let mut queue = Queue::new();
    queue.account.signed_in.store(true, Ordering::Relaxed);
    queue.enqueue(item(6), Origin::User);
    queue.run(start() + hours(1), |_| failed(FailureReason::Expired));
    let job = queue.job(item(6));
    assert_eq!((job.state, job.attempts), (State::Blocked, 0));

    queue.account.session.store(1, Ordering::Relaxed);
    account_changed(&mut lock(&queue.workspace), &queue.account, queue.now).unwrap();
    queue.run(queue.now, |_| Outcome::Done);
    assert_eq!(queue.job(item(6)).state, State::Done);
}

#[test]
fn sign_in_waits_for_the_account_and_a_member_check_ends_the_job() {
    let mut queue = Queue::new();
    queue.enqueue(item(6), Origin::User);
    queue.run(start() + hours(1), |_| {
        failed(FailureReason::SignInRequired)
    });
    let job = queue.job(item(6));
    assert_eq!(
        (job.state, job.attempts, queue.ran.len()),
        (State::Blocked, 0, 1)
    );
    // Saving by hand cannot help until the account changes.
    queue.enqueue(item(6), Origin::User);
    assert_eq!(queue.job(item(6)).state, State::Blocked);

    queue.account.signed_in.store(true, Ordering::Relaxed);
    queue.account.session.store(1, Ordering::Relaxed);
    account_changed(&mut lock(&queue.workspace), &queue.account, queue.now).unwrap();
    queue.run(queue.now, |_| failed(FailureReason::SignInRequired));
    let job = queue.job(item(6));
    assert_eq!(
        (job.state, job.failure, queue.ran.len()),
        (State::Ended, Some(Failure::NotEntitled), 2)
    );
}

#[test]
fn a_restart_resumes_running_jobs_and_an_update_retries_outdated_ones_once() {
    let mut queue = Queue::new();
    queue.enqueue(item(7), Origin::User);
    // The app quits during the first attempt.
    let next = run_next(
        &queue.workspace,
        &queue.anonymous,
        &queue.signed_in,
        &queue.account,
        &[],
        || queue.now,
        |_| None,
    )
    .unwrap();
    assert!(matches!(
        next,
        Next::Abandoned(Job {
            state: State::Running,
            ..
        })
    ));
    recover(&mut lock(&queue.workspace), queue.now).unwrap();
    assert_eq!(queue.job(item(7)).state, State::Waiting);
    queue.run(queue.now, |_| failed(FailureReason::Outdated));
    let job = queue.job(item(7));
    assert_eq!((job.state, job.attempts), (State::Waiting, 2));
    for _ in 0..2 {
        tool_updated(&mut lock(&queue.workspace), queue.now).unwrap();
    }
    let job = queue.job(item(7));
    assert_eq!(
        (job.at, job.attempts, job.extra),
        (Some(queue.now), 1, true)
    );
    queue.run(queue.now, |_| Outcome::Done);
    assert_eq!(queue.job(item(7)).state, State::Done);
}

#[test]
fn cancelling_a_waiting_job_stops_it_and_a_running_one_is_left_to_the_runner() {
    let mut queue = Queue::new();
    queue.enqueue(item(8), Origin::User);
    let job = cancel(&mut lock(&queue.workspace), item(8), Purpose::Media).unwrap();
    assert_eq!(job.map(|job| job.state), Some(State::Cancelled));
    queue.run(queue.now, |_| Outcome::Done);
    assert!(queue.ran.is_empty());
    assert!(open_jobs(&lock(&queue.workspace)).unwrap().is_empty());
}

#[test]
fn a_retry_counts_from_the_end_of_a_long_attempt() {
    let mut queue = Queue::new();
    queue.took = hours(3);
    queue.enqueue(item(9), Origin::User);
    queue.run(start() + hours(4), |_| failed(FailureReason::Transient));
    let gap = queue.ran[0].duration_until(queue.ran[1]);
    assert!(gap >= hours(3) + SignedDuration::from_mins(4), "{gap:?}");
}

#[test]
fn waiting_without_attempts_starts_no_retry_window() {
    let mut queue = Queue::new();
    queue.enqueue(item(10), Origin::User);
    // Processing for 80 hours, then one network error.
    let mut checks = 0;
    queue.run(start() + hours(81), |_| {
        checks += 1;
        if checks <= 81 {
            failed(FailureReason::NotReady)
        } else {
            failed(FailureReason::Transient)
        }
    });
    let job = queue.job(item(10));
    assert_eq!(
        (job.state, job.attempts, job.failure),
        (State::Waiting, 1, Some(Failure::Other))
    );
}

#[test]
fn unavailable_after_other_failures_takes_the_next_slot_after_the_first_failure() {
    let mut queue = Queue::new();
    queue.enqueue(item(11), Origin::User);
    let mut attempts = 0;
    // The fourth attempt lands after the first hour.
    queue.run(start() + hours(2), |_| {
        attempts += 1;
        if attempts <= 3 {
            failed(FailureReason::Transient)
        } else {
            failed(FailureReason::Unavailable)
        }
    });
    let job = queue.job(item(11));
    assert_eq!(
        (job.state, job.at),
        (State::Waiting, Some(start() + hours(24)))
    );
}

#[test]
fn a_missed_attachment_retries_alone_like_other_failures() {
    let mut queue = Queue::new();
    let job = retry_alone(
        &mut lock(&queue.workspace),
        &media(item(12)),
        Purpose::Attachments,
        failed(FailureReason::MissingAttachments),
        Context::Anonymous,
        &queue.account,
        queue.now,
    )
    .unwrap();
    assert_eq!(
        (job.purpose, job.state, job.attempts, job.failure),
        (
            Purpose::Attachments,
            State::Waiting,
            1,
            Some(Failure::Other)
        )
    );
    queue.run(start() + hours(100), |_| {
        failed(FailureReason::MissingAttachments)
    });
    assert_eq!(queue.ran.len(), 7);
    let job = lock(&queue.workspace)
        .job(item(12), Purpose::Attachments)
        .unwrap()
        .unwrap();
    assert_eq!((job.state, job.attempts), (State::Ended, 8));
}

#[test]
fn an_interrupted_attempt_spends_nothing() {
    let mut queue = Queue::new();
    queue.enqueue(item(13), Origin::User);
    let mut interrupted = false;
    queue.run(queue.now, |_| {
        if interrupted {
            Outcome::Done
        } else {
            interrupted = true;
            Outcome::Interrupted
        }
    });
    let job = queue.job(item(13));
    assert_eq!((job.state, job.attempts), (State::Done, 1));
}

#[test]
fn signing_in_during_an_attempt_runs_it_again_with_the_new_account() {
    for reason in [FailureReason::SignInRequired, FailureReason::Expired] {
        let queue = Queue::new();
        let workspace = &queue.workspace;
        enqueue(
            &mut lock(workspace),
            item(8),
            Purpose::Media,
            Quality::Best,
            Origin::User,
            queue.now,
        )
        .unwrap();
        let next = run_next(
            workspace,
            &queue.anonymous,
            &queue.signed_in,
            &queue.account,
            &[],
            || queue.now,
            |_| {
                // The person signs in while the signed-out attempt runs, and the account's
                // change runs before the attempt ends, when the job is not yet blocked.
                queue.account.sign_in_again();
                account_changed(&mut lock(workspace), &queue.account, queue.now).unwrap();
                Some((failed(reason), Context::Anonymous))
            },
        )
        .unwrap();
        let Next::Ran(job) = next else {
            panic!("the job ran");
        };
        assert_eq!(
            (job.state, job.attempts, job.at),
            (State::Waiting, 0, Some(queue.now)),
            "{reason:?}"
        );
    }
}

#[test]
fn a_session_refresh_during_an_attempt_still_ends_a_non_member_save() {
    let queue = Queue::new();
    queue.account.signed_in.store(true, Ordering::Relaxed);
    let workspace = &queue.workspace;
    enqueue(
        &mut lock(workspace),
        item(9),
        Purpose::Media,
        Quality::Best,
        Origin::User,
        queue.now,
    )
    .unwrap();
    let next = run_next(
        workspace,
        &queue.anonymous,
        &queue.signed_in,
        &queue.account,
        &[],
        || queue.now,
        |_| {
            // Refreshing the profile during the attempt renews the session's cookies.
            queue.account.session.store(1, Ordering::Relaxed);
            Some((failed(FailureReason::SignInRequired), Context::SignedIn))
        },
    )
    .unwrap();
    let Next::Ran(job) = next else {
        panic!("the job ran");
    };
    assert_eq!(
        (job.state, job.failure),
        (State::Ended, Some(Failure::NotEntitled))
    );
}

#[test]
fn only_an_idle_save_of_a_rule_waits_while_its_item_is_hidden() {
    let mut queue = Queue::new();
    let by_rule = queue.enqueue(item(1), Origin::Rule(RuleId(1)));
    let hidden = HashSet::from([item(1)]);
    let waits = |change: fn(&mut Job)| {
        let mut job = by_rule.clone();
        change(&mut job);
        assert_eq!(job.is_held(&hidden), job.waits_while_hidden());
        job.waits_while_hidden()
    };
    assert!(waits(|_| {}));
    assert!(waits(|job| job.purpose = Purpose::Record));
    assert!(waits(|job| job.state = State::Blocked));
    assert!(!waits(|job| job.origin = Origin::User));
    assert!(!waits(|job| job.purpose = Purpose::Chat));
    assert!(!waits(|job| job.state = State::Running));
    assert!(!by_rule.is_held(&HashSet::new()));
}

#[test]
fn a_held_purpose_waits_without_spending_or_waking_until_nothing_is_held() {
    let queue = Queue::new();
    let workspace = &queue.workspace;
    let promotion = promote(&mut lock(workspace), item(1), Purpose::Promote, queue.now).unwrap();
    let mut later = enqueue(
        &mut lock(workspace),
        item(2),
        Purpose::Media,
        Quality::Best,
        Origin::User,
        queue.now,
    )
    .unwrap();
    later.at = Some(queue.now + hours(1));
    lock(workspace).put_job(&mut later).unwrap();
    let held = [Purpose::Promote];
    for _ in 0..3 {
        let next = run_next(
            workspace,
            &queue.anonymous,
            &queue.signed_in,
            &queue.account,
            &held,
            || queue.now,
            |_| panic!("a held job never runs"),
        )
        .unwrap();
        // The due promotion does not wake the runner before the media save.
        assert_eq!(next, Next::At(queue.now + hours(1)));
    }
    let waiting = lock(workspace)
        .job(item(1), Purpose::Promote)
        .unwrap()
        .unwrap();
    assert_eq!(waiting, promotion);
    let next = run_next(
        workspace,
        &queue.anonymous,
        &queue.signed_in,
        &queue.account,
        &[],
        || queue.now,
        |job| {
            assert_eq!(job.item, item(1));
            Some((Outcome::Done, Context::Anonymous))
        },
    )
    .unwrap();
    assert!(matches!(
        next,
        Next::Ran(Job {
            state: State::Done,
            ..
        })
    ));
}

#[test]
fn an_anonymous_limit_holds_back_only_saves_that_start_anonymous() {
    let mut queue = Queue::new();
    queue.account.sign_in_again();
    queue.enqueue(item(15), Origin::User);
    queue.enqueue(item(16), Origin::User);
    let minutes = SignedDuration::from_mins;
    let mut contexts = Vec::new();
    queue.run_in(start() + hours(1), |job| {
        contexts.push((job.item, job.context));
        match contexts.len() {
            // A members-only save needs the account, then fails for another reason.
            1 => (failed(FailureReason::Transient), Context::SignedIn),
            2 => (failed(FailureReason::Limited), Context::Anonymous),
            _ => (Outcome::Done, job.context),
        }
    });
    assert_eq!(
        contexts,
        [
            (item(15), Context::Anonymous),
            (item(16), Context::Anonymous),
            (item(15), Context::SignedIn),
            (item(16), Context::Anonymous),
        ]
    );
    // The signed-in save retries 5 minutes later, give or take 20%, inside the backoff.
    assert!(queue.ran[2] < start() + minutes(15), "{:?}", queue.ran);
    assert_eq!(queue.ran[3], start() + minutes(15));
    assert_eq!(*lock(&queue.signed_in), Backoff::default());
    assert_eq!(*lock(&queue.anonymous), Backoff::default());
}

#[test]
fn a_signed_in_limit_holds_back_only_saves_that_start_signed_in() {
    let mut queue = Queue::new();
    queue.account.sign_in_again();
    queue.enqueue(item(17), Origin::User);
    queue.enqueue(item(18), Origin::User);
    let mut limits = 1;
    let mut ran = Vec::new();
    queue.run_in(start() + hours(1), |job| {
        ran.push(job.item);
        if job.item == item(17) && limits > 0 {
            limits -= 1;
            (failed(FailureReason::Limited), Context::SignedIn)
        } else {
            (Outcome::Done, job.context)
        }
    });
    let minutes = SignedDuration::from_mins;
    assert_eq!(ran, [item(17), item(18), item(17)]);
    assert_eq!(queue.ran, [start(), start(), start() + minutes(15)]);
    let job = queue.job(item(17));
    assert_eq!(
        (job.state, job.attempts, job.context),
        (State::Done, 1, Context::SignedIn)
    );
    assert_eq!(*lock(&queue.signed_in), Backoff::default());
    assert_eq!(*lock(&queue.anonymous), Backoff::default());
}

#[test]
fn a_signed_in_limit_holds_back_its_save_while_the_account_is_unconfirmed() {
    let mut queue = Queue::new();
    // A stored session hands out cookies before its first check confirms it.
    queue.enqueue(item(21), Origin::User);
    let mut limits = 1;
    queue.run_in(start() + hours(1), |_| {
        if limits > 0 {
            limits -= 1;
            (failed(FailureReason::Limited), Context::SignedIn)
        } else {
            (Outcome::Done, Context::SignedIn)
        }
    });
    assert_eq!(
        queue.ran,
        [start(), start() + SignedDuration::from_mins(15)]
    );
    assert_eq!(*lock(&queue.anonymous), Backoff::default());
}

#[test]
fn a_save_that_needed_a_sign_in_starts_anonymous_once_no_one_is_signed_in() {
    let mut queue = Queue::new();
    queue.account.sign_in_again();
    queue.enqueue(item(19), Origin::User);
    queue.run_in(start(), |_| {
        (failed(FailureReason::Transient), Context::SignedIn)
    });
    assert_eq!(queue.job(item(19)).context, Context::SignedIn);

    queue.account.signed_in.store(false, Ordering::Relaxed);
    lock(&queue.anonymous).throttled(queue.now);
    let until = lock(&queue.anonymous).until(queue.now).unwrap();
    let mut started = None;
    queue.run(start() + hours(1), |job| {
        started = Some(job.context);
        Outcome::Done
    });
    assert_eq!(started, Some(Context::Anonymous));
    assert_eq!(queue.ran.last(), Some(&until));
    assert_eq!(queue.job(item(19)).state, State::Done);
}

#[test]
fn signing_in_again_during_an_attempt_whose_cookies_expired_runs_it_under_the_new_sign_in() {
    for again in [true, false] {
        let mut queue = Queue::new();
        queue.account.sign_in_again();
        queue.enqueue(item(20), Origin::User);
        let next = run_next(
            &queue.workspace,
            &queue.anonymous,
            &queue.signed_in,
            &queue.account,
            &[],
            || queue.now,
            |_| {
                if again {
                    // The cookies expire, and the person signs in again before the attempt ends.
                    queue.account.sign_in_again();
                } else {
                    // Only a refresh renews the cookies, which still look signed in.
                    queue.account.session.fetch_add(1, Ordering::Relaxed);
                }
                Some((failed(FailureReason::Expired), Context::SignedIn))
            },
        )
        .unwrap();
        let Next::Ran(job) = next else {
            panic!("the job ran");
        };
        // The runner sees the account's change only after the attempt.
        account_changed(&mut lock(&queue.workspace), &queue.account, queue.now).unwrap();
        queue.run(queue.now, |_| Outcome::Done);
        let state = queue.job(item(20)).state;
        if again {
            assert_eq!((job.state, job.attempts), (State::Waiting, 0));
            assert_eq!(state, State::Done);
        } else {
            assert_eq!((job.state, state), (State::Blocked, State::Blocked));
        }
    }
}

mod captions;
mod chat;
