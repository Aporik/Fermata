use std::collections::VecDeque;
use std::sync::mpsc;

use fermata_core::MediaKind;
use fermata_core::archive::{self, Item, SourceId};
use fermata_core::live::{self, Ended, Pace, Probe, Probed, Status, Unknown};
use fermata_core::queue::{Origin, State};
use fermata_core::youtube::account::{Answer, Innertube};
use fermata_core::youtube::catalog::Broadcast;
use fermata_core::youtube::download::Quality;
use jiff::SignedDuration;

use super::plan::{Miss, Outcome, Plan, Watch, plan};
use super::recording::Stream;
use super::supervisor::{Look, RETRY};
use super::*;
use crate::channels::ChannelRuntime;
use crate::channels::tests::{on_workspace, open, registered};

/// How the Workspace keeps that a Live tab lists a stream as live.
const LIVE: &str = r#"{"state":"live"}"#;

/// An Archive with one item whose recording job waits.
struct Fixture {
    library: Arc<Library>,
    recorder: Arc<Recorder>,
    runtime: Arc<ChannelRuntime>,
    item: ItemId,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let item = added(&library, registered(&library).id, "fakevideo01");
        let recorder = Arc::new(Recorder::default());
        let fixture = Self {
            library,
            recorder,
            runtime: Arc::default(),
            item,
            dir,
        };
        fixture.record(Quality::Audio);
        fixture
    }

    /// Another item of the same channel whose recording job waits.
    fn another(&self, video: &str) -> ItemId {
        let channel = lock(&self.library.archive).catalog().items[&self.item].owner;
        let item = added(&self.library, channel, video);
        self.record_item(item, Quality::Audio);
        item
    }

    /// Has the last Live tab listing show `item` as `broadcast`, in the Workspace's words.
    fn list(&self, item: ItemId, broadcast: &str) {
        let channel = lock(&self.library.archive).catalog().items[&item].owner;
        on_workspace(
            &self.dir,
            &format!(
                "INSERT OR REPLACE INTO discoveries (item, channel, class, first_seen, broadcast)
                 VALUES ('{item}', '{channel}', 'new', '2026-01-01T00:00:00Z', '{broadcast}')"
            ),
        );
        let mut workspace = lock(&self.library.workspace);
        let listed = workspace.discovery(item).unwrap().unwrap().broadcast;
        if let Some(Broadcast::Upcoming {
            scheduled: Some(at),
        }) = listed
        {
            workspace.note_schedule(item, at).unwrap();
        }
    }

    /// Leaves a part of `item`'s recording, as an earlier run that quit does.
    fn leave_part(&self, item: ItemId) {
        let folder = lock(&self.library.archive).item_folder(item).unwrap();
        let folder = folder.join(live::part::FOLDER);
        std::fs::create_dir_all(&folder).unwrap();
        let part = live::part::Record::default();
        std::fs::write(folder.join("001.json"), serde_json::to_vec(&part).unwrap()).unwrap();
    }

    fn look_at(&self, now: Timestamp) -> Look {
        self.recorder.look(&self.library, now).unwrap()
    }

    /// Has the supervisor send the probe that goes first at `now`, if one is due.
    fn probe(&self, script: &Arc<Script>, now: Timestamp) {
        let Some(due) = self.look_at(now).due else {
            return;
        };
        let pages = Pages {
            background: Arc::default(),
            runtime: self.runtime.clone(),
            owner: Arc::new(Launching),
            prober: script.clone(),
        };
        let stream = Stream::of(&self.library, due.job.item).unwrap();
        (self.recorder).ask(&self.library, &pages, &stream, &due);
    }

    /// Saves the item by hand while a Live tab lists it.
    fn record(&self, quality: Quality) {
        self.record_item(self.item, quality);
    }

    fn record_item(&self, item: ItemId, quality: Quality) {
        let mut workspace = lock(&self.library.workspace);
        let job = queue::enqueue(
            &mut workspace,
            item,
            Purpose::Record,
            quality,
            Origin::User,
            Timestamp::now(),
        );
        asked(&self.recorder, &job.unwrap());
    }

    fn cancel(&self) {
        cancel(&lock(&self.library.workspace), &self.recorder, self.item).unwrap();
    }

    /// Ends the recording as the supervisor does after its stream was missed.
    fn miss(&self) {
        let missed = Outcome::Missed(Miss::Ended);
        let (ended, _) = self.recorder.end(&self.library, self.item, &missed, 0, 0);
        ended.unwrap();
    }

    /// Has the Workspace refuse to write jobs, as on a full disk, until [`Self::allow_ends`].
    fn refuse_ends(&self) {
        on_workspace(
            &self.dir,
            "CREATE TRIGGER full BEFORE UPDATE ON jobs
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
        );
    }

    fn allow_ends(&self) {
        on_workspace(&self.dir, "DROP TRIGGER full");
    }

    fn states(&self) -> [Option<State>; 3] {
        let workspace = lock(&self.library.workspace);
        [Purpose::Record, Purpose::Media, Purpose::Promote]
            .map(|purpose| workspace.job(self.item, purpose).unwrap())
            .map(|job| job.map(|job| job.state))
    }

    /// What the supervisor plans at `now` for the waiting job, whose stream is listed as live.
    fn look(&self, watch: &Watch, parts: bool, now: Timestamp) -> Plan {
        let jobs = live_jobs::open(&lock(&self.library.workspace)).unwrap();
        assert_eq!(jobs[0].state, State::Waiting);
        plan(&jobs[0], Some(&Broadcast::Live), None, parts, watch, now)
    }
}

fn added(library: &Library, channel: archive::ChannelId, video: &str) -> ItemId {
    let item = Item::new("Live", Some(SourceId::youtube(video)));
    let mut workspace = lock(&library.workspace);
    let _saved = lock(&library.archive)
        .create_item(channel, &item, None, &[], &mut workspace)
        .unwrap();
    item.id()
}

/// The account while its stored session still loads at launch: nothing says that it works, but
/// requests may already sign in.
struct Launching;

impl queue::Account for Launching {
    fn signed_in(&self) -> bool {
        false
    }

    fn session(&self) -> u64 {
        0
    }

    fn sign_in(&self) -> Option<u64> {
        None
    }
}

impl Innertube for Launching {
    fn signed_in(&self) -> bool {
        true
    }

    fn browse(&self, _body: serde_json::Value) -> Answer {
        Answer::SignedOut
    }
}

/// Answers each probe with the next status, and then with a network error. `None` is a probe that
/// was cancelled.
#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Option<Status>>>,
    /// The video of each probe, whether it signed in, and its pace.
    asked: Mutex<Vec<(String, bool, Pace)>>,
}

impl Script {
    fn new(answers: impl IntoIterator<Item = Option<Status>>) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers.into_iter().collect()),
            ..Self::default()
        })
    }

    fn asked(&self) -> Vec<(String, bool, Pace)> {
        lock(&self.asked).clone()
    }
}

impl Probe for Script {
    fn probe(
        &self,
        video: &str,
        signed_in: bool,
        pace: Pace,
        _stopped: &dyn Fn() -> bool,
    ) -> Option<Probed> {
        lock(&self.asked).push((video.to_owned(), signed_in, pace));
        let answer = lock(&self.answers).pop_front();
        Some(Probed {
            status: answer.unwrap_or(Some(Status::Unknown(Unknown::Network)))?,
            start: Timestamp::now(),
            took: Duration::ZERO,
            http: Some(200),
            sent: true,
            signed_in,
            backoff_until: None,
        })
    }
}

#[test]
fn an_interrupted_recording_resumes_before_a_stream_that_only_waits() {
    let fixture = Fixture::new();
    fixture.list(fixture.item, LIVE);
    let interrupted = fixture.another("fakevideo02");
    fixture.list(interrupted, LIVE);
    fixture.leave_part(interrupted);
    let script = Script::new([]);
    let now = Timestamp::now();
    fixture.probe(&script, now);
    // It stays offline, and its next probe comes due too before the other stream had one.
    fixture.probe(&script, now + SignedDuration::from_mins(1));
    fixture.probe(&script, now + SignedDuration::from_mins(1));
    assert_eq!(
        script.asked(),
        [
            ("fakevideo02".to_owned(), false, Pace::First),
            ("fakevideo01".to_owned(), false, Pace::First),
            ("fakevideo02".to_owned(), false, Pace::Paced),
        ]
    );
}

#[test]
fn only_a_stream_that_should_air_already_skips_the_spacing_of_its_first_probe() {
    let now = Timestamp::now();
    for (minutes, pace) in [(1, Pace::Paced), (-1, Pace::First)] {
        let fixture = Fixture::new();
        let at = now + SignedDuration::from_mins(minutes);
        let upcoming = format!(r#"{{"state":"upcoming","scheduled":"{at}"}}"#);
        fixture.list(fixture.item, &upcoming);
        let script = Script::new([]);
        fixture.probe(&script, now);
        assert_eq!(script.asked(), [("fakevideo01".to_owned(), false, pace)]);
    }
}

#[test]
fn a_members_stream_is_probed_signed_in_at_once_while_the_session_still_loads() {
    let fixture = Fixture::new();
    fixture.list(fixture.item, LIVE);
    let sign_in = || Some(Status::Unknown(Unknown::SignIn));
    let script = Script::new([sign_in(), sign_in()]);
    let now = Timestamp::now();
    for _ in 0..3 {
        fixture.probe(&script, now);
    }
    fixture.probe(&script, now + SignedDuration::from_mins(3));
    let asked: Vec<_> = (script.asked().into_iter())
        .map(|(_, signed_in, pace)| (signed_in, pace))
        .collect();
    assert_eq!(
        asked,
        [
            (false, Pace::First),
            (true, Pace::First),
            (true, Pace::Paced)
        ]
    );
}

#[test]
fn the_window_dates_a_stream_by_the_start_that_its_first_probe_gives() {
    let fixture = Fixture::new();
    fixture.list(fixture.item, LIVE);
    let told = Arc::new(Mutex::new(Vec::new()));
    let events = told.clone();
    fixture.runtime.subscribe(Events::new(move |body| {
        lock(&events).push(body.deserialize::<serde_json::Value>()?);
        Ok(())
    }));
    let start: Timestamp = "2026-12-25T16:00:00Z".parse().unwrap();
    let live = |start| {
        Some(Status::Live(live::Airing {
            start: Some(start),
            ..live::Airing::default()
        }))
    };
    let later = start + SignedDuration::from_mins(1);
    let script = Script::new([live(start), live(later)]);
    let now = Timestamp::now();
    fixture.probe(&script, now);
    fixture.probe(&script, now + SignedDuration::from_mins(3));
    assert_eq!(script.asked().len(), 2);
    let archive = lock(&fixture.library.archive);
    let entry = &archive.catalog().items[&fixture.item];
    assert_eq!(entry.record.started(), Some(start));
    // Only the first one changed the date.
    assert_eq!(
        *lock(&told),
        [serde_json::json!({"state": "discovered", "channelId": entry.owner})]
    );
}

#[test]
fn a_waiting_room_open_for_over_a_week_is_recorded_when_its_schedule_was_recent() {
    let now = Timestamp::now();
    for (scheduled, airs) in [
        (Some(now - SignedDuration::from_hours(1)), true),
        (None, false),
    ] {
        let fixture = Fixture::new();
        fixture.list(fixture.item, r#"{"state":"upcoming","scheduled":null}"#);
        // The job counts its wait from this look.
        fixture.look_at(now - SignedDuration::from_hours(9 * 24));
        if let Some(at) = scheduled {
            let mut workspace = lock(&fixture.library.workspace);
            workspace.note_schedule(fixture.item, at).unwrap();
        }
        fixture.list(fixture.item, LIVE);
        let look = fixture.look_at(now);
        assert_eq!(look.due.is_some(), airs);
        let ends: Vec<_> = look.ends.into_iter().map(|(_, outcome)| outcome).collect();
        let missed = (!airs).then_some(Outcome::Missed(Miss::NeverAired));
        assert_eq!(ends, Vec::from_iter(missed));
    }
}

#[test]
fn only_a_stream_being_captured_counts_as_recording() {
    let fixture = Fixture::new();
    assert!(fixture.recorder.recording().is_empty());
    for state in [capturing(), RecordingStateDto::Finalizing] {
        fixture.recorder.emit(fixture.item, state);
        assert_eq!(fixture.recorder.recording(), [fixture.item]);
    }
    fixture
        .recorder
        .emit(fixture.item, RecordingStateDto::Cancelled);
    assert!(fixture.recorder.recording().is_empty());
}

#[test]
fn a_cancel_while_a_missed_recording_concludes_leaves_no_save() {
    let fixture = Fixture::new();
    // The concluding thread, which no longer looks at its control.
    let concluding = fixture.recorder.spawn(Arc::default(), |_| {});
    lock(&fixture.recorder.state)
        .active
        .insert(fixture.item, concluding);
    fixture.cancel();
    fixture.miss();
    assert_eq!(fixture.states(), [Some(State::Cancelled), None, None]);
}

#[test]
fn a_cancel_outlasts_a_storage_error() {
    let fixture = Fixture::new();
    fixture.cancel();
    (fixture.recorder).interrupted(&fixture.library, fixture.item, "the drive went away");
    assert!(
        lock(&fixture.recorder.state)
            .finish
            .contains_key(&fixture.item)
    );
}

#[test]
fn a_job_that_waits_again_is_looked_at_as_soon_as_its_thread_ends() {
    let fixture = Fixture::new();
    let (recorder, item) = (&fixture.recorder, fixture.item);
    live_jobs::running(&mut lock(&fixture.library.workspace), item).unwrap();
    let (waits, waiting) = mpsc::channel();
    let (end, ending) = mpsc::channel::<()>();
    let library = fixture.library.clone();
    let active = recorder.spawn(Arc::default(), move |recorder| {
        recorder.interrupted(&library, item, "the drive went away");
        waits.send(()).unwrap();
        let _ = ending.recv();
    });
    lock(&recorder.state).active.insert(item, active);
    waiting.recv().unwrap();
    assert_eq!(fixture.states(), [Some(State::Waiting), None, None]);

    // The supervisor finds the thread alive, so it skips the job and has nothing to wake it.
    let seen = lock(&recorder.state).generation;
    recorder.reap(&fixture.library);
    assert!(lock(&recorder.state).active.contains_key(&item));
    let (looks, looked) = mpsc::channel();
    let (supervisor, library) = (recorder.clone(), fixture.library.clone());
    thread::spawn(move || {
        supervisor.wait(seen, None);
        supervisor.reap(&library);
        let skipped = lock(&supervisor.state).active.contains_key(&item);
        looks.send(skipped).unwrap();
    });
    end.send(()).unwrap();
    assert_eq!(looked.recv_timeout(LONGEST_WAIT / 3), Ok(false));
}

#[test]
fn nothing_starts_for_an_item_once_quitting_stopped_what_ran() {
    let fixture = Fixture::new();
    let (recorder, item) = (&fixture.recorder, fixture.item);
    let running = Arc::new(Control::default());
    recorder.occupy(item, running.clone(), |_| {});
    recorder.stop();
    assert!(running.is_ended());

    let other = fixture.another("fakevideo02");
    let (starts, started) = mpsc::channel::<()>();
    recorder.occupy(other, Arc::default(), move |_| starts.send(()).unwrap());
    // Dropped unsent with the work that never ran.
    assert_eq!(started.recv(), Err(mpsc::RecvError));
    assert!(!lock(&recorder.state).active.contains_key(&other));
}

/// A recording's state, as the window shows it.
fn capturing() -> RecordingStateDto {
    RecordingStateDto::Recording {
        started: String::new(),
        delay: None,
        part: 1,
        bytes: 0,
        gaps: Vec::new(),
        signed_in: false,
    }
}

#[test]
fn a_job_whose_thread_panics_is_taken_up_again_at_once_but_not_without_a_pause() {
    let fixture = Fixture::new();
    let (recorder, library, item) = (&fixture.recorder, &fixture.library, fixture.item);
    // Panics in a thread that shows `state`, and returns what the supervisor then knows.
    let panics = |state: RecordingStateDto, last: Timestamp| -> Watch {
        live_jobs::running(&mut lock(&library.workspace), item).unwrap();
        recorder.emit(item, state);
        {
            let mut shared = lock(&recorder.state);
            shared.watches.entry(item).or_default().last = Some(last);
            shared.finalizing.insert(item);
        }
        let seen = lock(&recorder.state).generation;
        let (go, going) = mpsc::channel::<()>();
        let active = recorder.spawn(Arc::default(), move |_| {
            going.recv().unwrap();
            panic!("a recording's thread");
        });
        lock(&recorder.state).active.insert(item, active);
        let started = Instant::now();
        go.send(()).unwrap();
        recorder.wait(seen, None);
        assert!(started.elapsed() < LONGEST_WAIT / 3);
        recorder.reap(library);
        let shared = lock(&recorder.state);
        assert!(shared.active.is_empty() && shared.finalizing.is_empty());
        shared.watches[&item].clone()
    };
    let look = |watch: &Watch, parts, now| fixture.look(watch, parts, now);

    // A recording that ran for an hour resumes at once.
    let now = Timestamp::now();
    let watch = panics(capturing(), now - SignedDuration::from_hours(1));
    assert!(matches!(look(&watch, true, now), Plan::Probe(at) if at <= now));
    assert!(recorder.recording().is_empty());

    // One that panics again right after its probe waits for the next one on the cadence.
    let last = Timestamp::now();
    let watch = panics(capturing(), last);
    let soon = last + SignedDuration::from_secs(30);
    for parts in [true, false] {
        assert_eq!(look(&watch, parts, last), Plan::Probe(soon));
        assert!(matches!(look(&watch, parts, soon), Plan::Probe(at) if at <= soon));
    }

    // A conclusion has no probe that would pace it. One of a window that closed needs none.
    let now = Timestamp::now();
    lock(&recorder.state).watches.get_mut(&item).unwrap().found =
        Some(now - SignedDuration::from_hours(3));
    let watch = panics(
        RecordingStateDto::Finalizing,
        now - SignedDuration::from_hours(1),
    );
    let Plan::Probe(again) = look(&watch, true, now) else {
        panic!("{watch:?}");
    };
    assert!(again >= now + RETRY);
    assert_eq!(look(&watch, true, again), Plan::Finish);
}

#[test]
fn a_recording_that_a_storage_error_ends_is_probed_again_soon_with_or_without_parts() {
    let fixture = Fixture::new();
    let (recorder, library, item) = (&fixture.recorder, &fixture.library, fixture.item);
    // Has `fail` end a recording last probed at `last`, and returns what the supervisor then knows.
    let ends = |last: Timestamp, fail: fn(&Recorder, &Library, ItemId, &str)| -> Watch {
        live_jobs::running(&mut lock(&library.workspace), item).unwrap();
        recorder.emit(item, capturing());
        let watch = Watch {
            last: Some(last),
            ..Watch::default()
        };
        lock(&recorder.state).watches.insert(item, watch);
        fail(recorder, library, item, "the disk is full");
        lock(&recorder.state).watches[&item].clone()
    };

    // One that fails right after its probe, as on a full disk, waits until 30 seconds after it,
    // and one that ran for an hour is due at once.
    let now = Timestamp::now();
    let (recent, long_ago) = (
        now - SignedDuration::from_secs(5),
        now - SignedDuration::from_hours(1),
    );
    let soon = recent + SignedDuration::from_secs(30);
    for parts in [false, true] {
        let watch = ends(recent, Recorder::broke_off);
        assert_eq!(fixture.look(&watch, parts, now), Plan::Probe(soon));
        let due = fixture.look(&watch, parts, soon);
        assert!(matches!(due, Plan::Probe(at) if at <= soon), "{due:?}");

        let watch = ends(long_ago, Recorder::broke_off);
        let now = Timestamp::now();
        let due = fixture.look(&watch, parts, now);
        assert!(matches!(due, Plan::Probe(at) if at <= now), "{due:?}");
    }

    // A conclusion, whose stream may be over, keeps the cadence.
    let watch = ends(recent, Recorder::interrupted);
    assert_eq!((watch.airs, watch.hold), (None, None));
    let cadence = Plan::Probe(recent + SignedDuration::from_mins(2));
    assert_eq!(fixture.look(&watch, false, now), cadence);
}

#[test]
fn a_job_whose_end_cannot_be_written_is_not_tried_again_without_a_pause() {
    let fixture = Fixture::new();
    live_jobs::running(&mut lock(&fixture.library.workspace), fixture.item).unwrap();
    fixture.refuse_ends();
    let now = Timestamp::now();
    let missed = Outcome::Missed(Miss::Ended);
    let (ended, _) = (fixture.recorder).end(&fixture.library, fixture.item, &missed, 0, 0);
    assert!(ended.is_err());
    assert_eq!(fixture.states(), [Some(State::Running), None, None]);
    let hold = || lock(&fixture.recorder.state).watches[&fixture.item].hold;
    assert!(hold().is_some_and(|at| at >= now + RETRY));
    // A press looks again at once.
    let job = lock(&fixture.library.workspace)
        .job(fixture.item, Purpose::Record)
        .unwrap();
    asked(&fixture.recorder, &job.unwrap());
    assert_eq!(hold(), None);
}

#[test]
fn a_cancel_whose_end_cannot_be_written_is_kept_and_tried_again_after_a_pause() {
    // One that was recording, and one that only waited.
    for (outcome, stays) in [
        (Outcome::Ended(Ended::Finished), State::Running),
        (Outcome::Finished, State::Waiting),
    ] {
        let fixture = Fixture::new();
        let (recorder, item) = (&fixture.recorder, fixture.item);
        if stays == State::Running {
            live_jobs::running(&mut lock(&fixture.library.workspace), item).unwrap();
        }
        recorder.airs(item, true);
        let finishes = |now| lock(&recorder.state).finishes(item, now);
        let end = || recorder.end(&fixture.library, item, &outcome, 0, 0).0;
        let now = Timestamp::now();
        assert_eq!(finishes(now), None);
        fixture.cancel();
        assert_eq!(finishes(now), Some(now));

        fixture.refuse_ends();
        let before = Timestamp::now();
        assert!(end().is_err());
        assert_eq!(fixture.states(), [Some(stays), None, None]);
        let again = finishes(before).unwrap();
        assert!(again >= before + RETRY);
        assert!(lock(&recorder.state).watches[&item].signed_in);
        // It is concluded once the pause ends, and a try that is interrupted is paced too.
        assert_eq!(finishes(again), Some(again));
        assert_eq!(finishes(again), Some(again + RETRY));
        // Another cancel does not wait.
        fixture.cancel();
        assert_eq!(finishes(now), Some(now));

        fixture.allow_ends();
        end().unwrap();
        assert_eq!(fixture.states(), [Some(State::Cancelled), None, None]);
        let state = lock(&recorder.state);
        assert!(state.finish.is_empty() && state.watches.is_empty());
    }
}

#[test]
fn a_save_by_hand_outranks_a_cancel_whose_end_could_not_be_written() {
    let fixture = Fixture::new();
    fixture.cancel();
    fixture.refuse_ends();
    let end = || {
        let finished = Outcome::Finished;
        (fixture.recorder).end(&fixture.library, fixture.item, &finished, 0, 0)
    };
    assert!(end().0.is_err());
    fixture.allow_ends();
    fixture.record(Quality::Audio);
    let state = lock(&fixture.recorder.state);
    assert!(state.finish.is_empty());
    assert_eq!(state.watches[&fixture.item].hold, None);
    drop(state);

    // A cancel that a thread is still carrying out stays.
    let (go, going) = mpsc::channel::<()>();
    let concluding = (fixture.recorder).spawn(Arc::default(), move |_| {
        let _ = going.recv();
    });
    lock(&fixture.recorder.state)
        .active
        .insert(fixture.item, concluding);
    fixture.cancel();
    fixture.record(Quality::Audio);
    assert!(!lock(&fixture.recorder.state).finish.is_empty());
    drop(go);
}

#[test]
fn a_recording_saved_before_its_end_could_be_written_is_promoted_by_the_next_try() {
    let fixture = Fixture::new();
    let (library, item) = (&fixture.library, fixture.item);
    live_jobs::running(&mut lock(&library.workspace), item).unwrap();
    {
        let mut archive = lock(&library.archive);
        let recording = archive::Origin::Recording;
        let mut media = archive.stage_media(MediaKind::Audio, recording).unwrap();
        media.set_map(vec![archive::Span {
            at: 0.0,
            broadcast: 0.0,
            length: 60.0,
            estimated: false,
        }]);
        std::fs::write(media.path(), b"payload").unwrap();
        let _saved = archive
            .update_item(
                item,
                Some(&media),
                &[],
                &mut lock(&library.workspace),
                |item| {
                    item.live = Some(archive::Live::Provisional);
                },
            )
            .unwrap();
    }
    fixture.cancel();
    fixture.refuse_ends();
    let finished = Outcome::Ended(Ended::Finished);
    let (ended, _) = fixture.recorder.end(library, item, &finished, 1, 0);
    assert!(ended.is_err());
    fixture.allow_ends();
    // The first try turned the parts into versions, so this one finds none.
    let (ended, shown) = (fixture.recorder).end(library, item, &Outcome::Finished, 0, 0);
    ended.unwrap();
    assert!(matches!(
        shown,
        RecordingStateDto::Ended { versions: 1, .. }
    ));
    assert_eq!(
        fixture.states(),
        [Some(State::Done), None, Some(State::Waiting)]
    );
}

#[test]
fn a_cancel_after_a_missed_recording_ended_finds_its_save() {
    let fixture = Fixture::new();
    fixture.miss();
    let waiting = [Some(State::Ended), Some(State::Waiting), None];
    assert_eq!(fixture.states(), waiting);
    fixture.cancel();
    let mut workspace = lock(&fixture.library.workspace);
    queue::cancel_save(&mut workspace, fixture.item, Purpose::Media).unwrap();
    drop(workspace);
    let cancelled = [Some(State::Ended), Some(State::Cancelled), None];
    assert_eq!(fixture.states(), cancelled);
    // It left nothing behind that would end the next recording.
    fixture.record(Quality::Best);
    assert!(lock(&fixture.recorder.state).finish.is_empty());
}

#[test]
fn a_missed_recording_that_probed_signed_in_saves_signed_in() {
    let fixture = Fixture::new();
    fixture.recorder.airs(fixture.item, true);
    fixture.miss();
    let job = lock(&fixture.library.workspace)
        .job(fixture.item, Purpose::Media)
        .unwrap()
        .unwrap();
    assert_eq!(
        (job.context, job.quality, job.origin),
        (queue::Context::SignedIn, Quality::Audio, Origin::User)
    );
}

#[test]
fn a_wait_whose_job_is_gone_is_told_cancelled() {
    let fixture = Fixture::new();
    let open = || live_jobs::open(&lock(&fixture.library.workspace)).unwrap();
    let waits = || lock(&fixture.recorder.state).states.len();
    fixture.recorder.forget(&open());
    assert_eq!(waits(), 1);

    fixture.recorder.forget(&[]);
    assert_eq!(waits(), 0);
    assert!(lock(&fixture.recorder.state).watches.is_empty());
}

#[test]
fn station_probe_tells_stations_from_ordinary_streams_and_retries_signed_in() {
    use fermata_core::live::Airing;

    let run = |answers: Vec<Option<Status>>, signed_in, has_account| {
        let script = Script::new(answers);
        let mut seen = Vec::new();
        let result = recording::probe_station_with(
            &*script,
            "fakevideo01",
            signed_in,
            has_account,
            &|| false,
            |probed, _| seen.push(probed.signed_in),
        );
        (result, seen)
    };

    assert_eq!(
        run(vec![Some(Status::Station)], false, false),
        (StationCheck::Station, vec![false])
    );
    assert_eq!(
        run(vec![Some(Status::Live(Airing::default()))], false, true),
        (StationCheck::Other, vec![false])
    );
    assert_eq!(
        run(
            vec![
                Some(Status::Unknown(Unknown::SignIn)),
                Some(Status::Station)
            ],
            false,
            true
        ),
        (StationCheck::Station, vec![false, true])
    );
    assert_eq!(
        run(vec![Some(Status::Unknown(Unknown::SignIn))], false, false),
        (StationCheck::Other, vec![false])
    );
    assert_eq!(
        run(vec![None], false, false),
        (StationCheck::Cancelled, vec![])
    );
}
