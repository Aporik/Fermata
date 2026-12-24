use std::sync::mpsc;

use fermata_core::archive::{Item, SourceId};
use fermata_core::queue::{Origin, State};
use fermata_core::youtube::download::Quality;

use super::plan::{Miss, Outcome};
use super::*;
use crate::channels::tests::{open, registered};

/// An Archive with one item whose recording job waits.
struct Fixture {
    library: Arc<Library>,
    recorder: Arc<Recorder>,
    item: ItemId,
    _dir: tempfile::TempDir,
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
            _dir: dir,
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
    let capturing = RecordingStateDto::Recording {
        started: String::new(),
        delay: None,
        part: 1,
        bytes: 0,
        gaps: Vec::new(),
        signed_in: false,
    };
    for state in [capturing, RecordingStateDto::Finalizing] {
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
    recorder.reap();
    assert!(lock(&recorder.state).active.contains_key(&item));
    let (looks, looked) = mpsc::channel();
    let supervisor = recorder.clone();
    thread::spawn(move || {
        supervisor.wait(seen, None);
        supervisor.reap();
        let skipped = lock(&supervisor.state).active.contains_key(&item);
        looks.send(skipped).unwrap();
    });
    end.send(()).unwrap();
    assert_eq!(looked.recv_timeout(LONGEST_WAIT / 3), Ok(false));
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
