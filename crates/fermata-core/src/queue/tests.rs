use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;
use crate::monitor::{Listing, Sighting};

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
}

impl Account for Fake {
    fn signed_in(&self) -> bool {
        self.signed_in.load(Ordering::Relaxed)
    }

    fn session(&self) -> u64 {
        self.session.load(Ordering::Relaxed)
    }
}

/// A queue with a fake clock that answers every attempt with whatever `youtube` says.
struct Queue {
    _dir: tempfile::TempDir,
    workspace: Mutex<Workspace>,
    backoff: Mutex<Backoff>,
    account: Fake,
    now: Timestamp,
    /// When each attempt ran.
    ran: Vec<Timestamp>,
}

impl Queue {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        Self {
            _dir: dir,
            workspace: Mutex::new(workspace),
            backoff: Mutex::default(),
            account: Fake {
                signed_in: AtomicBool::new(false),
                session: AtomicU64::new(0),
            },
            now: start(),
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

    fn job(&self, item: ItemId) -> Job {
        lock(&self.workspace)
            .job(item, Purpose::Media)
            .unwrap()
            .unwrap()
    }

    /// Runs the queue until `until` or until nothing waits for a time.
    fn run(&mut self, until: Timestamp, mut youtube: impl FnMut(&Job) -> Outcome) {
        while self.now <= until {
            let next = run_next(
                &self.workspace,
                &self.backoff,
                &self.account,
                self.now,
                |job| {
                    self.ran.push(self.now);
                    Some(youtube(job))
                },
            )
            .unwrap();
            match next {
                Next::Ran(_) => {}
                Next::At(at) => self.now = at,
                Next::Idle => break,
            }
        }
    }
}

fn failed(failure: Failure) -> Outcome {
    Outcome::Failed {
        failure,
        detail: format!("{failure:?}"),
    }
}

fn hours(n: i64) -> SignedDuration {
    SignedDuration::from_hours(n)
}

#[test]
fn unavailable_retries_at_1_24_and_72_hours_and_only_a_person_reopens_it() {
    let mut queue = Queue::new();
    queue.enqueue(item(1), Origin::Rule("rule".into()));
    queue.run(start() + hours(200), |_| failed(Failure::Unavailable));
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
    queue.enqueue(item(1), Origin::Rule("rule".into()));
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
    queue.run(start() + hours(100), |_| failed(Failure::Other));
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
fn rate_limits_spend_no_attempt_and_back_off_the_whole_context() {
    let mut queue = Queue::new();
    queue.enqueue(item(3), Origin::User);
    queue.enqueue(item(4), Origin::User);
    let mut limits = 2;
    queue.run(start() + hours(2), |_| {
        if limits > 0 {
            limits -= 1;
            failed(Failure::Limited)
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
    assert_eq!(*lock(&queue.backoff), Backoff::default());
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
        seen: start(),
    };
    lock(&queue.workspace)
        .record_discovery(&listing, item(5), &sighting)
        .unwrap();
    queue.enqueue(item(5), Origin::User);
    queue.run(start() + hours(1000), |_| failed(Failure::NotReady));
    assert_eq!(&queue.ran[..3], [start(), scheduled, scheduled + hours(1)]);
    assert_eq!(*queue.ran.last().unwrap(), scheduled + hours(7 * 24));
    let job = queue.job(item(5));
    assert_eq!((job.state, job.attempts), (State::Ended, 0));
}

#[test]
fn sign_in_waits_for_the_account_and_a_member_check_ends_the_job() {
    let mut queue = Queue::new();
    queue.enqueue(item(6), Origin::User);
    queue.run(start() + hours(1), |_| failed(Failure::SignInRequired));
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
    queue.run(queue.now, |_| failed(Failure::SignInRequired));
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
        &queue.backoff,
        &queue.account,
        queue.now,
        |_| None,
    )
    .unwrap();
    assert!(matches!(
        next,
        Next::Ran(Job {
            state: State::Running,
            ..
        })
    ));
    recover(&mut lock(&queue.workspace), queue.now).unwrap();
    assert_eq!(queue.job(item(7)).state, State::Waiting);
    queue.run(queue.now, |_| failed(Failure::Outdated));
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
