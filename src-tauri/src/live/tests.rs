use std::sync::mpsc;

use fermata_core::archive::{Item, SourceId};
use fermata_core::queue::{Origin, State};
use fermata_core::youtube::catalog::Broadcast;
use fermata_core::youtube::download::Quality;
use jiff::SignedDuration;

use super::plan::{Miss, Outcome, Plan, Watch, plan};
use super::supervisor::RETRY;
use super::*;
use crate::channels::tests::{open, registered};

/// An Archive with one item whose recording job waits.
struct Fixture {
    library: Arc<Library>,
    recorder: Arc<Recorder>,
    item: ItemId,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let channel = registered(&library).id;
        let item = Item::new("Live", Some(SourceId::youtube("fakevideo01")));
        let mut workspace = lock(&library.workspace);
        let _saved = lock(&library.archive)
            .create_item(channel, &item, None, &[], &mut workspace)
            .unwrap();
        drop(workspace);
        let recorder = Arc::new(Recorder::default());
        let fixture = Self {
            library,
            recorder,
            item: item.id(),
            dir,
        };
        fixture.record(Quality::Audio);
        fixture
    }

    /// Saves the item by hand while a Live tab lists it.
    fn record(&self, quality: Quality) {
        let job = queue::enqueue(
            &mut lock(&self.library.workspace),
            self.item,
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

    fn states(&self) -> [Option<State>; 3] {
        let workspace = lock(&self.library.workspace);
        [Purpose::Record, Purpose::Media, Purpose::Promote]
            .map(|purpose| workspace.job(self.item, purpose).unwrap())
            .map(|job| job.map(|job| job.state))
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
    assert!(lock(&fixture.recorder.state).finish.contains(&fixture.item));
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
    let look = |watch: &Watch, parts: bool, now: Timestamp| {
        let jobs = live_jobs::open(&lock(&library.workspace)).unwrap();
        assert_eq!(jobs[0].state, State::Waiting);
        plan(&jobs[0], Some(&Broadcast::Live), parts, watch, now)
    };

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
fn a_job_whose_end_cannot_be_written_is_not_tried_again_without_a_pause() {
    let fixture = Fixture::new();
    live_jobs::running(&mut lock(&fixture.library.workspace), fixture.item).unwrap();
    let file = std::fs::read_dir(fixture.dir.path().join("workspaces"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|kind| kind == "sqlite"));
    rusqlite::Connection::open(file.unwrap())
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER full BEFORE UPDATE ON jobs
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
        )
        .unwrap();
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
