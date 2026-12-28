//! What follows a recording job once it ends.

use jiff::SignedDuration;

use super::*;
use crate::archive::Tab;
use crate::discovery::{Listing, Sighting};
use crate::live::jobs::{Ending, end};
use crate::promotion::{self, Probe, SettleReason, Settled, Stage, Watch};
use crate::queue::{
    self, Context, Failure, Job, Next, NoAccount, Outcome, Purpose, SaveEnd, State,
};
use crate::rules::{self, BatchId, RuleId, Saving};
use crate::youtube::catalog::Broadcast;
use crate::youtube::download::FailureReason;

const RULE: queue::Origin = queue::Origin::Rule(RuleId(1));

fn now() -> Timestamp {
    Timestamp::from_second(1_900_000_000).unwrap()
}

fn missed() -> Ending {
    Ending::Missed {
        detail: "ended".into(),
        context: Context::Anonymous,
        over: Some(Replay::None),
    }
}

fn recorded(failed: bool) -> Ending {
    Ending::Recorded {
        detail: "ended".into(),
        failed,
        over: Some(Replay::None),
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
        end(&archive, workspace, item, ending, now()).unwrap().next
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
            let save = fixture.end(
                item,
                Ending::Missed {
                    detail,
                    context,
                    over: None,
                },
            );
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

impl Fixture {
    /// Ends the item's recording job as a Station, which leaves nothing open and the item off the
    /// air. Returns what became of its save.
    fn end_station(&self, item: ItemId) -> Option<SaveEnd> {
        let archive = lock(&self.shared.archive);
        let workspace = &mut lock(&self.shared.workspace);
        let ended = end(&archive, workspace, item, Ending::Station, now()).unwrap();
        assert_eq!((ended.next, ended.began), (None, None));
        let record = ended.record.unwrap();
        assert_eq!(station_failure(&record), STATION);
        assert_eq!(workspace.job(item, Purpose::Record).unwrap(), Some(record));
        assert_eq!(queue::open_jobs(workspace).unwrap(), []);
        let discovery = workspace.discovery(item).unwrap().unwrap();
        assert_eq!(discovery.broadcast, None);
        ended.save
    }
}

const STATION: (State, Option<Failure>, Option<FailureReason>) = (
    State::Ended,
    Some(Failure::Unsupported),
    Some(FailureReason::Station),
);

fn station_failure(job: &Job) -> (State, Option<Failure>, Option<FailureReason>) {
    (job.state, job.failure, job.reason)
}

#[test]
fn a_station_drops_the_save_of_a_rule() {
    for waits in [true, false] {
        let fixture = Fixture::new();
        let item = fixture.item("station");
        fixture.list(item, Broadcast::Live);
        if waits {
            fixture.enqueue(item, Purpose::Media, RULE);
        }
        fixture.enqueue(item, Purpose::Record, RULE);
        let dropped = waits.then_some(SaveEnd::Dropped);
        assert_eq!(fixture.end_station(item), dropped);
        let workspace = lock(&fixture.shared.workspace);
        assert_eq!(workspace.job(item, Purpose::Media).unwrap(), None);
    }
}

#[test]
fn a_station_fails_the_save_that_a_person_or_a_batch_asked_for() {
    let batch = queue::Origin::Batch(BatchId(1));
    for (save, record, origin) in [
        (None, queue::Origin::User, queue::Origin::User),
        (Some(RULE), queue::Origin::User, queue::Origin::User),
        (
            Some(queue::Origin::User),
            queue::Origin::User,
            queue::Origin::User,
        ),
        (Some(queue::Origin::User), RULE, queue::Origin::User),
        (Some(batch), RULE, batch),
    ] {
        let fixture = Fixture::new();
        let item = fixture.item("station");
        fixture.list(item, Broadcast::Live);
        let waiting = save.map(|origin| fixture.enqueue(item, Purpose::Media, origin));
        fixture.enqueue(item, Purpose::Record, record);
        let Some(SaveEnd::Failed(failed)) = fixture.end_station(item) else {
            panic!("{save:?} beside {record:?} did not fail");
        };
        assert_eq!(station_failure(&failed), STATION);
        assert_eq!(
            (failed.quality, failed.origin, failed.at),
            (Quality::Audio, origin, None)
        );
        if let Some(waiting) = waiting {
            assert_eq!(failed.id, waiting.id);
        }
        let kept = lock(&fixture.shared.workspace).job(item, Purpose::Media);
        assert_eq!(kept.unwrap(), Some(failed));
        let month = now() + SignedDuration::from_hours(30 * 24);
        assert_eq!(fixture.run(month, &Outcome::Done), []);
    }
}

#[test]
fn a_running_save_that_finishes_after_its_recording_found_a_station_ends_too() {
    let batch = queue::Origin::Batch(BatchId(1));
    let live = Outcome::Live {
        detail: "is_live".into(),
    };
    for (origin, kept) in [(RULE, false), (queue::Origin::User, true), (batch, true)] {
        let fixture = Fixture::new();
        let item = fixture.item("station");
        fixture.enqueue(item, Purpose::Media, origin);
        fixture.enqueue(item, Purpose::Record, RULE);
        let backoff = Mutex::default();
        let ran = queue::run_next(
            &fixture.shared.workspace,
            &backoff,
            &backoff,
            &NoAccount,
            &[],
            now,
            |_| {
                let archive = lock(&fixture.shared.archive);
                let workspace = &mut lock(&fixture.shared.workspace);
                let ended = end(&archive, workspace, item, Ending::Station, now()).unwrap();
                assert_eq!(ended.save, None);
                Some((live.clone(), Context::Anonymous))
            },
        )
        .unwrap();
        let Next::Ran(job) = ran else {
            panic!("expected Ran for {origin:?}, got {ran:?}");
        };
        let stored = lock(&fixture.shared.workspace)
            .job(item, Purpose::Media)
            .unwrap();
        if kept {
            assert_eq!(station_failure(&job), STATION);
            assert_eq!(stored, Some(job));
        } else {
            assert!(job.state.is_open());
            assert_eq!(stored, None);
        }
        assert_eq!(fixture.open_jobs(), []);
    }
}

#[test]
fn a_recording_saved_before_its_stream_was_called_a_station_is_still_promoted() {
    let fixture = Fixture::new();
    let item = fixture.item("captured");
    fixture.add_version(item, Origin::Recording, Some(Live::Provisional));
    fixture.enqueue(item, Purpose::Record, queue::Origin::User);
    let next = fixture.end(item, Ending::Station).unwrap();
    assert_eq!(next.purpose, Purpose::Promote);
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
    let entry = &archive.catalog().items[&item];
    assert_eq!(entry.record.live, None);
    assert!(entry.folder.ends_with(&format!("/catalog/{item}")));
}

impl Fixture {
    /// Lists `item` in the channel's Live tab with `broadcast`, as a poll does.
    fn list(&self, item: ItemId, broadcast: Broadcast) {
        let mut archive = lock(&self.shared.archive);
        let workspace = &mut lock(&self.shared.workspace);
        let video = archive.catalog().items[&item]
            .record
            .youtube_source()
            .unwrap()
            .id
            .clone();
        let _saved = archive
            .update_channel(self.channel, workspace, |channel| {
                channel.set_order(SourceId::youtube("UC-creator"), Tab::Live, vec![video]);
            })
            .unwrap();
        let listing = Listing {
            channel: self.channel,
            subscribed: now(),
            scanned: true,
        };
        let sighting = Sighting {
            published: None,
            broadcast: Some(Some(broadcast)),
            aired: false,
            seen: now(),
        };
        workspace
            .record_discovery(&listing, item, &sighting)
            .unwrap();
    }

    fn save(&self, item: ItemId, quality: Quality) -> Saving {
        let archive = lock(&self.shared.archive);
        let workspace = &mut lock(&self.shared.workspace);
        rules::save(&archive, workspace, item, quality, now()).unwrap()
    }

    /// Reads the watch page of `item` for its promotion, and returns the jobs it queued.
    fn see(&self, item: ItemId, watch: Watch, at: Timestamp) -> Vec<Purpose> {
        let probe = Probe {
            watch,
            started: None,
            chat_replay: false,
            height: None,
        };
        let archive = lock(&self.shared.archive);
        let workspace = &mut lock(&self.shared.workspace);
        let observed = promotion::observe(&archive, workspace, item, Some(probe), at).unwrap();
        (observed.unwrap().queued.iter())
            .map(|job| job.purpose)
            .collect()
    }

    /// An item whose capture ended with `over`, handed off to its promotion.
    fn captured(&self, video: &str, over: Replay) -> ItemId {
        let item = self.item(video);
        self.list(item, Broadcast::Live);
        assert!(matches!(
            self.save(item, Quality::Best),
            Saving::Queued(job) if job.purpose == Purpose::Record
        ));
        crate::live::jobs::running(&mut lock(&self.shared.workspace), item).unwrap();
        self.add_version(item, Origin::Recording, Some(Live::Provisional));
        let next = self.end(item, ended(over)).unwrap();
        assert_eq!(next.purpose, Purpose::Promote);
        item
    }

    fn promotion(&self, item: ItemId) -> Option<promotion::Progress> {
        lock(&self.shared.workspace).promotion(item).unwrap()
    }

    fn purposes(&self) -> Vec<(Purpose, State)> {
        (self.open_jobs().iter())
            .map(|job| (job.purpose, job.state))
            .collect()
    }
}

fn ended(over: Replay) -> Ending {
    Ending::Recorded {
        detail: "ended".into(),
        failed: false,
        over: Some(over),
    }
}

#[test]
fn a_page_that_said_the_stream_ended_outranks_an_older_listing_and_yields_to_a_newer_one() {
    let fixture = Fixture::new();
    for over in [Replay::None, Replay::PostLive, Replay::Processed] {
        let item = fixture.item(&format!("{over:?}"));
        fixture.list(item, Broadcast::Live);
        fixture.save(item, Quality::Best);
        let missed = Ending::Missed {
            detail: "ended".into(),
            context: Context::Anonymous,
            over: Some(over),
        };
        let save = fixture.end(item, missed).unwrap();
        assert_eq!(save.purpose, Purpose::Media);
        // Pressed again while the replay is processed, even once a slow Live tab lists it again.
        for listed in [false, true] {
            if listed {
                fixture.list(item, Broadcast::Live);
            }
            let Saving::Queued(again) = fixture.save(item, Quality::Best) else {
                panic!("nothing promotes it");
            };
            // Listed again, it may have come back, so a probe tells which.
            assert_eq!(again.purpose == Purpose::Record, listed);
            let media = lock(&fixture.shared.workspace).job(item, Purpose::Media);
            let media = media.unwrap().unwrap();
            assert_eq!((media.id, media.at), (save.id, Some(now())));
        }
        // It had not, and the save goes on.
        let missed = Ending::Missed {
            detail: "ended".into(),
            context: Context::Anonymous,
            over: Some(over),
        };
        assert_eq!(fixture.end(item, missed).map(|save| save.id), Some(save.id));
        let workspace = &mut lock(&fixture.shared.workspace);
        let mut save = workspace.job(item, Purpose::Media).unwrap().unwrap();
        save.state = State::Ended;
        workspace.put_job(&mut save).unwrap();
    }
    assert_eq!(fixture.purposes(), []);
    // The stream came back.
    let item = lock(&fixture.shared.archive)
        .catalog()
        .item_by_source(&SourceId::youtube("None"))
        .unwrap();
    fixture.list(item, Broadcast::Live);
    fixture.save(item, Quality::Best);
    assert_eq!(fixture.purposes(), [(Purpose::Record, State::Waiting)]);
}

#[test]
fn a_capture_whose_last_page_served_the_replay_saves_it_without_reading_another() {
    let fixture = Fixture::new();
    let item = fixture.captured("replay", Replay::PostLive);
    let progress = fixture.promotion(item).unwrap();
    assert_eq!(progress.save, Some(Stage::PostLive));
    assert!(progress.probe > Some(now()));
    assert_eq!(fixture.purposes(), [(Purpose::Promote, State::Waiting)]);
    // Another ending leaves the page to the promotion.
    let item = fixture.captured("processed", Replay::Processed);
    let progress = fixture.promotion(item).unwrap();
    assert_eq!((progress.save, progress.probe), (None, Some(now())));
}

#[test]
fn saving_again_joins_the_recording_or_the_promotion() {
    let fixture = Fixture::new();
    let item = fixture.item("pressed");
    fixture.list(item, Broadcast::Live);
    fixture.save(item, Quality::Best);
    let audio = Quality::Audio;
    // During the recording.
    crate::live::jobs::running(&mut lock(&fixture.shared.workspace), item).unwrap();
    fixture.save(item, audio);
    assert_eq!(fixture.purposes(), [(Purpose::Record, State::Running)]);
    fixture.add_version(item, Origin::Recording, Some(Live::Provisional));
    fixture.end(item, ended(Replay::None));
    // The Live tab lags behind the end throughout.
    fixture.list(item, Broadcast::Live);
    let promoted = [(Purpose::Promote, State::Waiting)];
    // Even while the promotion waits for the save runner, its page is read now, which records
    // the stream if it goes on.
    assert!(matches!(
        fixture.save(item, audio),
        Saving::Promoted(Some(_))
    ));
    assert_eq!(fixture.purposes(), promoted);
    assert_eq!(fixture.promotion(item).unwrap().asked, Some(audio));

    // Between reads of the page: the next one comes now.
    {
        let archive = lock(&fixture.shared.archive);
        let workspace = &mut lock(&fixture.shared.workspace);
        promotion::begin(&archive, workspace, item, now(), now()).unwrap();
        let mut job = workspace.job(item, Purpose::Promote).unwrap().unwrap();
        job.state = State::Done;
        workspace.put_job(&mut job).unwrap();
    }
    assert_eq!(fixture.see(item, Watch::Unprocessed, now()), []);
    assert!(fixture.promotion(item).unwrap().probe > Some(now()));
    assert_eq!(fixture.save(item, audio), Saving::Promoted(None));
    let progress = fixture.promotion(item).unwrap();
    assert_eq!((progress.probe, progress.asked), (Some(now()), Some(audio)));
    assert_eq!(fixture.purposes(), []);

    // While the replay's save waits or runs, and after a failure that stopped its tries.
    assert_eq!(
        fixture.see(item, Watch::PostLive, now()),
        [Purpose::Promote]
    );
    assert_eq!(fixture.promotion(item).unwrap().asked, None);
    for state in [State::Waiting, State::Running] {
        let mut job = fixture.open_jobs().remove(0);
        job.state = state;
        job.at = Some(now() + SignedDuration::from_hours(1));
        lock(&fixture.shared.workspace).put_job(&mut job).unwrap();
        fixture.save(item, Quality::Best);
        assert_eq!(fixture.purposes(), [(Purpose::Promote, state)]);
        let at = fixture.open_jobs()[0].at;
        assert_eq!(at == Some(now()), state == State::Waiting, "it runs now");
    }

    // A settled item is saved again as any other.
    let mut progress = fixture.promotion(item).unwrap();
    progress.settled = Some(Settled {
        reason: SettleReason::VodCompared,
        at: now(),
    });
    let workspace = &fixture.shared.workspace;
    lock(workspace).put_promotion(&progress).unwrap();
    let mut job = fixture.open_jobs().remove(0);
    job.state = State::Done;
    lock(workspace).put_job(&mut job).unwrap();
    lock(workspace).broadcast_ended(item).unwrap();
    fixture.save(item, Quality::Best);
    assert_eq!(fixture.purposes(), [(Purpose::Media, State::Waiting)]);
}

#[test]
fn a_save_that_joined_records_the_stream_once_its_page_shows_it_airs_again() {
    for (watch, listed, records) in [
        (Watch::Live, false, true),
        (Watch::Unprocessed, true, false),
        (Watch::PostLive, true, false),
        // Members-only, which a signed-out page does not show.
        (Watch::SignInRequired, false, false),
        (Watch::SignInRequired, true, true),
    ] {
        let fixture = Fixture::new();
        let item = fixture.captured("resumed", Replay::None);
        {
            let archive = lock(&fixture.shared.archive);
            let workspace = &mut lock(&fixture.shared.workspace);
            promotion::begin(&archive, workspace, item, now(), now()).unwrap();
            let mut job = workspace.job(item, Purpose::Promote).unwrap().unwrap();
            job.state = State::Done;
            workspace.put_job(&mut job).unwrap();
        }
        if listed {
            fixture.list(item, Broadcast::Live);
        }
        // Nothing records it unasked.
        let unasked = fixture.see(item, Watch::Live, now());
        assert_eq!(unasked, []);
        fixture.save(item, Quality::Audio);
        let queued = fixture.see(item, watch, now());
        let record = lock(&fixture.shared.workspace)
            .job(item, Purpose::Record)
            .unwrap()
            .unwrap();
        assert_eq!(
            queued.contains(&Purpose::Record),
            records,
            "{watch:?} {listed}"
        );
        let expected = if records {
            (State::Waiting, 2, Quality::Audio)
        } else {
            (State::Done, 1, Quality::Best)
        };
        assert_eq!((record.state, record.round, record.quality), expected);
        // Only a save signs in to a page that a signed-out read cannot see, and saves by hand go
        // on to it.
        let signs_in = watch == Watch::SignInRequired && !listed;
        assert_eq!(queued.contains(&Purpose::Media), signs_in);
        if signs_in {
            let again = fixture.save(item, Quality::Best);
            assert!(matches!(again, Saving::Queued(job) if job.purpose == Purpose::Media));
        }
        if records {
            // Its capture ends as the first did, and the same promotion goes on.
            fixture.add_version(item, Origin::Recording, Some(Live::Provisional));
            fixture.end(item, ended(Replay::PostLive));
            assert_eq!(fixture.promotion(item).unwrap().save, Some(Stage::PostLive));
            assert_eq!(fixture.purposes(), [(Purpose::Promote, State::Waiting)]);
        }
    }
}

#[test]
fn a_save_left_waiting_beside_a_promotion_is_dropped() {
    let fixture = Fixture::new();
    let item = fixture.captured("beside", Replay::PostLive);
    fixture.enqueue(item, Purpose::Media, queue::Origin::User);
    let batched = fixture.captured("batched", Replay::PostLive);
    fixture.enqueue(batched, Purpose::Media, queue::Origin::Batch(BatchId(1)));
    let other = fixture.item("other");
    fixture.enqueue(other, Purpose::Media, queue::Origin::User);
    // As a relaunch does.
    let dropped = promotion::drop_saves(&mut lock(&fixture.shared.workspace)).unwrap();
    assert_eq!(dropped, [item]);
    let media: Vec<_> = (fixture.open_jobs().iter())
        .filter(|job| job.purpose == Purpose::Media)
        .map(|job| job.item)
        .collect();
    assert_eq!(media, [batched, other]);
}
