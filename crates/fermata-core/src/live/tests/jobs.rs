//! What follows a recording job once it ends.

use jiff::SignedDuration;

use super::*;
use crate::live::jobs::{Ending, end};
use crate::queue::{self, Context, Failure, Job, Next, NoAccount, Outcome, Purpose, State};
use crate::rules::{BatchId, RuleId};
use crate::youtube::download::FailureReason;

const RULE: queue::Origin = queue::Origin::Rule(RuleId(1));

fn now() -> Timestamp {
    Timestamp::from_second(1_900_000_000).unwrap()
}

fn missed() -> Ending {
    Ending::Missed {
        detail: "ended".into(),
        context: Context::Anonymous,
    }
}

fn recorded(failed: bool) -> Ending {
    Ending::Recorded {
        detail: "ended".into(),
        failed,
    }
}

impl Fixture {
    fn enqueue(&self, item: ItemId, purpose: Purpose, origin: queue::Origin) -> Job {
        let workspace = &mut lock(&self.shared.workspace);
        queue::enqueue(workspace, item, purpose, Quality::Audio, origin, now()).unwrap()
    }

    /// Ends the item's recording job, and returns the job that follows.
    fn end(&self, item: ItemId, ending: Ending) -> Option<Job> {
        let archive = lock(&self.shared.archive);
        let workspace = &mut lock(&self.shared.workspace);
        end(&archive, workspace, item, ending, now()).unwrap().1
    }

    fn open_jobs(&self) -> Vec<Job> {
        queue::open_jobs(&lock(&self.shared.workspace)).unwrap()
    }

    /// Adds a version, which only a recording places on the broadcast clock.
    fn add_version(&self, item: ItemId, origin: Origin, live: Option<Live>) {
        let mut archive = lock(&self.shared.archive);
        let mut staged = archive.stage_media(MediaKind::Audio, origin).unwrap();
        std::fs::write(staged.path(), b"media").unwrap();
        if origin == Origin::Recording {
            staged.set_map(vec![Span::identity(60.0)]);
        }
        let workspace = &mut lock(&self.shared.workspace);
        let _ = archive
            .update_item(item, Some(&staged), &[], workspace, |record| {
                record.live = live;
            })
            .unwrap();
    }

    /// Runs the save runner until `until`, or until nothing waits for a time. Returns when each
    /// attempt ran.
    fn run(&self, until: Timestamp, outcome: &Outcome) -> Vec<Timestamp> {
        let (backoff, mut at, mut ran) = (Mutex::default(), now(), Vec::new());
        while at <= until {
            let work = |job: &Job| {
                ran.push(at);
                Some((outcome.clone(), job.context))
            };
            let workspace = &self.shared.workspace;
            let next = queue::run_next(workspace, &backoff, &backoff, &NoAccount, &[], || at, work);
            match next.unwrap() {
                Next::At(next) => at = next,
                Next::Idle => break,
                Next::Ran(_) | Next::Recording { .. } | Next::Abandoned(_) => {}
            }
        }
        ran
    }
}

fn failed(reason: FailureReason) -> Outcome {
    Outcome::Failed {
        reason,
        detail: "fake".into(),
    }
}

#[test]
fn a_missed_recording_becomes_a_media_save_with_its_quality_origin_and_context() {
    for origin in [queue::Origin::User, RULE] {
        for context in [Context::Anonymous, Context::SignedIn] {
            let fixture = Fixture::new();
            let item = fixture.item("missed");
            fixture.enqueue(item, Purpose::Record, origin);
            let detail = "ended".to_owned();
            let save = fixture.end(item, Ending::Missed { detail, context });
            let save = save.expect("a save follows");
            assert_eq!(
                (save.purpose, save.quality, save.origin, save.context),
                (Purpose::Media, Quality::Audio, origin, context)
            );
            assert_eq!((save.state, save.at), (State::Waiting, Some(now())));
            assert_eq!(fixture.open_jobs(), [save], "no promotion");
            let record = lock(&fixture.shared.workspace)
                .job(item, Purpose::Record)
                .unwrap()
                .unwrap();
            assert_eq!(
                (record.state, record.failure),
                (State::Ended, Some(Failure::NotReady))
            );
        }
    }
}

#[test]
fn a_replay_that_stays_unprocessed_is_checked_hourly_for_7_days() {
    let fixture = Fixture::new();
    let item = fixture.item("processing");
    fixture.enqueue(item, Purpose::Record, RULE);
    fixture.end(item, missed());
    let month = now() + SignedDuration::from_hours(30 * 24);
    let ran = fixture.run(month, &failed(FailureReason::NotReady));
    let hourly: Vec<_> = (0..=7 * 24)
        .map(|hour| now() + SignedDuration::from_hours(hour))
        .collect();
    assert_eq!(ran, hourly);
    assert_eq!(fixture.open_jobs(), []);
}

#[test]
fn a_replay_that_was_never_archived_or_is_private_ends_within_the_ordinary_limits() {
    for (reason, runs) in [
        (FailureReason::Unavailable, 4),
        (FailureReason::Transient, 8),
    ] {
        let fixture = Fixture::new();
        let item = fixture.item("gone");
        fixture.enqueue(item, Purpose::Record, RULE);
        fixture.end(item, missed());
        let month = now() + SignedDuration::from_hours(30 * 24);
        assert_eq!(fixture.run(month, &failed(reason)).len(), runs);
        assert_eq!(fixture.open_jobs(), []);
    }
}

#[test]
fn a_members_only_replay_waits_for_a_sign_in() {
    let fixture = Fixture::new();
    let item = fixture.item("members");
    fixture.enqueue(item, Purpose::Record, RULE);
    fixture.end(item, missed());
    let month = now() + SignedDuration::from_hours(30 * 24);
    let ran = fixture.run(month, &failed(FailureReason::SignInRequired));
    assert_eq!(ran, [now()]);
    let states: Vec<_> = (fixture.open_jobs().iter())
        .map(|job| (job.purpose, job.state))
        .collect();
    assert_eq!(states, [(Purpose::Media, State::Blocked)]);
}

#[test]
fn a_stream_that_resumes_records_again_only_for_a_save_by_hand() {
    for (origin, records) in [(queue::Origin::User, true), (RULE, false)] {
        let fixture = Fixture::new();
        let item = fixture.item("resumed");
        fixture.enqueue(item, Purpose::Record, origin);
        fixture.end(item, missed());
        let detail = "live".to_owned();
        fixture.run(now(), &Outcome::Live { detail });
        let open: Vec<_> = (fixture.open_jobs().iter())
            .map(|job| (job.purpose, job.round))
            .collect();
        let expected = [(Purpose::Record, 2), (Purpose::Media, 1)];
        assert_eq!(open, expected[usize::from(!records)..], "{origin:?}");

        // Missed again, the save that waits stays the only one, and checks on its own time.
        if records {
            fixture.end(item, missed());
            let open = fixture.open_jobs();
            assert_eq!(open.len(), 1);
            let hour = now() + SignedDuration::from_hours(1);
            assert_eq!((open[0].purpose, open[0].at), (Purpose::Media, Some(hour)));
        }
    }
}

#[test]
fn an_open_save_stays_as_it_is_when_the_recording_misses() {
    for origin in [queue::Origin::User, RULE, queue::Origin::Batch(BatchId(1))] {
        let fixture = Fixture::new();
        let item = fixture.item("saving");
        let save = fixture.enqueue(item, Purpose::Media, origin);
        fixture.enqueue(item, Purpose::Record, RULE);
        assert_eq!(fixture.end(item, missed()).as_ref(), Some(&save));
        assert_eq!(fixture.open_jobs(), [save]);
    }
}

#[test]
fn an_item_with_media_or_a_cancelled_recording_saves_nothing() {
    let fixture = Fixture::new();
    let saved = fixture.item("saved");
    fixture.add_version(saved, Origin::Download, None);
    let cancelled = fixture.item("cancelled");
    for (item, ending) in [(saved, missed()), (cancelled, Ending::Cancelled)] {
        fixture.enqueue(item, Purpose::Record, queue::Origin::User);
        assert_eq!(fixture.end(item, ending), None);
    }
    assert_eq!(fixture.open_jobs(), []);
}

#[test]
fn a_recording_that_the_item_holds_goes_to_its_promotion_until_it_settled() {
    let fixture = Fixture::new();
    for (video, live, promotes) in [
        ("captured", Some(Live::Provisional), true),
        ("settled", Some(Live::Settled), false),
    ] {
        let item = fixture.item(video);
        fixture.add_version(item, Origin::Recording, live);
        // A run after a crash that came before the job ended finds no parts, so it misses.
        for ending in [recorded(false), recorded(true), missed()] {
            fixture.enqueue(item, Purpose::Record, queue::Origin::User);
            let next = fixture.end(item, ending).map(|job| job.purpose);
            assert_eq!(next, promotes.then_some(Purpose::Promote), "{video}");
        }
    }
    // It broke before a part became a version.
    let broken = fixture.item("broken");
    fixture.enqueue(broken, Purpose::Record, queue::Origin::User);
    assert_eq!(fixture.end(broken, recorded(true)), None);
}

#[test]
fn a_relaunch_finds_the_save_of_a_missed_recording() {
    let fixture = Fixture::new();
    let item = fixture.item("relaunched");
    fixture.enqueue(item, Purpose::Record, RULE);
    let save = fixture.end(item, missed()).unwrap();
    // A second connection reads only what the first committed.
    let mut reopened = Workspace::open(fixture.dir.path().join("workspace.db")).unwrap();
    queue::recover(&mut reopened, now()).unwrap();
    assert_eq!(queue::open_jobs(&reopened).unwrap(), [save]);
}

#[test]
fn a_part_that_a_crash_left_empty_does_not_make_the_item_provisional() {
    let fixture = Fixture::new();
    let item = fixture.item("empty");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    part::write(&folder, 1, &part::Record::default()).unwrap();
    assert_eq!(part::list(&folder).unwrap().len(), 1);
    assert_eq!(fixture.finalize(item), []);
    let archive = lock(&fixture.shared.archive);
    assert_eq!(archive.catalog().items[&item].record.live, None);
}
