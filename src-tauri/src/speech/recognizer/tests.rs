//! The worker against a fake decoder and a fake model, on a file of 12 chunks.

use std::fs;
use std::ops::Range;
use std::thread;

use fermata_core::MediaKind;
use fermata_core::archive::{
    Archive, Attachment, AttachmentKind, Channel as Maker, Live, Origin, SourceId, Span,
};
use fermata_core::promotion;
use serde_json::{Value, json};
use tauri::ipc::InvokeResponseBody;

use super::super::commands;
use super::super::package::tests::{install, installed, until};
use super::*;
use crate::media::captions::tests::{srt, tone};

/// Seconds of the item's file.
const LENGTH: u32 = 300;
const CHUNKS: u32 = 12;
const AUTOMATIC: &str = "automatic.ja.srt";

/// What the fakes did, and how they go on.
#[derive(Default)]
struct Script {
    /// The blocks in the order they were decoded.
    blocks: Vec<u32>,
    /// The chunks in the order they were recognized.
    chunks: Vec<u32>,
    loads: u32,
    unloads: u32,
    /// The model waits before it answers.
    holds: bool,
    /// The decoder waits until it is cancelled.
    stalls: bool,
    cancelled: u32,
    refuses_to_load: bool,
    /// Chunks that the model fails on.
    fails: Range<u32>,
    /// What each chunk takes, in milliseconds.
    takes: u64,
    writing: bool,
    translating: bool,
    recording: bool,
}

type Shared = Arc<Mutex<Script>>;

struct Fake(Shared);

impl Engine for Fake {
    /// Names the second where the chunk starts, which its samples tell.
    fn recognize(&mut self, audio: &[f32], cancel: &Cancel) -> Result<Vec<Cue>, Error> {
        let start = audio[0];
        let chunk = ((start + 3.0) / 26.0) as u32;
        let (fails, takes) = {
            let mut script = lock(&self.0);
            script.chunks.push(chunk);
            (script.fails.contains(&chunk), script.takes)
        };
        pause(takes);
        while lock(&self.0).holds {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            pause(1);
        }
        if fails {
            return Err(Error::Model);
        }
        Ok(vec![Cue {
            start: 0.5,
            end: 2.0,
            text: format!("{chunk}"),
        }])
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        lock(&self.0).unloads += 1;
    }
}

fn parts(script: &Shared) -> Parts {
    let (loads, decodes) = (script.clone(), script.clone());
    Parts {
        load: Box::new(move |_| {
            let mut script = lock(&loads);
            if script.refuses_to_load {
                return Err("no model".into());
            }
            script.loads += 1;
            Ok(Box::new(Fake(loads.clone())))
        }),
        decode: Box::new(move |file, length, index, cancelled| {
            assert!(file.is_file());
            lock(&decodes).blocks.push(index);
            while lock(&decodes).stalls {
                if cancelled() {
                    lock(&decodes).cancelled += 1;
                    return Err(Error::Cancelled);
                }
                pause(1);
            }
            // Each sample is its second, so the quietest point of a window is its start.
            Block::cut(index, length, |seconds| {
                let size = ((seconds.end - seconds.start) * RATE as f64).round() as usize;
                let second = |at| (seconds.start + at as f64 / RATE as f64) as f32;
                Ok((0..size).map(second).collect())
            })
        }),
    }
}

#[expect(clippy::disallowed_methods, reason = "the fakes report only when read")]
fn pause(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

struct Fixture {
    recognizer: Recognizer,
    library: Library,
    item: ItemId,
    version: VersionId,
    script: Shared,
    events: Arc<Mutex<Vec<Value>>>,
    dir: tempfile::TempDir,
}

impl Fixture {
    /// The model is installed, and the item is asked for.
    fn new() -> Self {
        let f = Self::without_model();
        // The recognizer shares the folder that the install goes to.
        f.recognizer.speech.download().unwrap();
        until("the install", || installed(&f.recognizer.speech));
        f.ask();
        f
    }

    fn without_model() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::create(dir.path().join("archive")).unwrap();
        let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
        let mut item = Item::new("Stream", Some(SourceId::youtube("synthetic01")));
        item.live = Some(Live::Provisional);
        let version = {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            let maker = Maker::new("Fixture", vec![]);
            let _ = archive.create_channel(&maker, &mut workspace).unwrap();
            let mut media = (archive.stage_media(MediaKind::Audio, Origin::Recording)).unwrap();
            media.set_map(vec![Span {
                at: 0.0,
                broadcast: 0.0,
                length: LENGTH.into(),
                estimated: false,
            }]);
            tone(media.path(), LENGTH);
            let captions = archive
                .stage_attachment(Attachment {
                    file: AUTOMATIC.into(),
                    kind: AttachmentKind::AutomaticCaptions("ja".into()),
                    chat: None,
                })
                .unwrap();
            // No cue, as YouTube's track of a silent stream.
            fs::write(captions.path(), "").unwrap();
            let files = [captions];
            let _ = archive
                .create_item(maker.id(), &item, Some(&media), &files, &mut workspace)
                .unwrap();
            media.version().id
        };
        let script = Shared::default();
        let asks = |ask: fn(&Script) -> bool| {
            let script = script.clone();
            move || ask(&lock(&script))
        };
        let recording = asks(|script| script.recording);
        let others = Others {
            writing: Box::new(asks(|script| script.writing)),
            translating: Box::new(asks(|script| script.translating)),
            recording: Box::new(move |_| recording()),
        };
        let speech = install(&dir.path().join("speech"));
        speech.remove().unwrap();
        let recognizer = Recognizer::with(Arc::new(speech), parts(&script), others);
        let events: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = events.clone();
        recognizer.listen(Channel::new(move |body| {
            if let InvokeResponseBody::Json(body) = body {
                lock(&heard).push(serde_json::from_str(&body).unwrap());
            }
            Ok(())
        }));
        Self {
            recognizer,
            library,
            item: item.id(),
            version,
            script,
            events,
            dir,
        }
    }

    fn ask(&self) {
        self.recognizer.ask(&self.library, self.item).unwrap();
    }

    fn stop(&self) {
        self.recognizer.stop(&self.library, self.item).unwrap();
    }

    /// The page plays second `at` with captions on.
    fn watch(&self, at: f64) {
        self.recognizer.want(Some(WantedRecognition {
            item: self.item,
            alone: None,
            at,
        }));
    }

    fn leave(&self) {
        self.recognizer.want(None);
    }

    /// Runs the thread while `act` plays the page. Returns what it logged.
    fn run(&self, act: impl FnOnce()) -> Vec<Recognition> {
        /// Ends the thread even when an assertion fails.
        struct Stop(Cancel);
        impl Drop for Stop {
            fn drop(&mut self) {
                self.0.cancel();
            }
        }
        let stop = Cancel::default();
        thread::scope(|scope| {
            let run = || self.recognizer.run(&self.library, &stop);
            let thread = scope.spawn(move || crate::diagnostics::capture(run));
            {
                let _stop = Stop(stop.clone());
                act();
            }
            (thread.join().unwrap().into_iter())
                .map(|event| match event {
                    Event::Recognition(round) => round,
                    event => panic!("{event:?}"),
                })
                .collect()
        })
    }

    fn script<T>(&self, change: impl FnOnce(&mut Script) -> T) -> T {
        change(&mut lock(&self.script))
    }

    fn chunks(&self) -> Vec<u32> {
        self.script(|script| script.chunks.clone())
    }

    /// Waits until `count` chunks reached the model.
    fn reaches(&self, count: usize) {
        until("the chunks", || self.chunks().len() >= count);
    }

    /// Each event since the last call: a state with its percent or reason, or `rows`.
    fn heard(&self) -> Vec<String> {
        (std::mem::take(&mut *lock(&self.events)).iter())
            .map(|event| {
                if event["kind"] == "rows" {
                    assert_eq!(event["item"], json!(self.item));
                    return "rows".into();
                }
                let state = &event["state"];
                let name = state["state"].as_str().unwrap();
                let idle = name == "idle";
                assert_eq!(event["item"].is_null(), idle, "{event}");
                match (&state["percent"], &state["reason"]) {
                    (Value::Number(percent), _) => format!("{name} {percent}"),
                    (_, Value::String(reason)) => format!("{name} {reason}"),
                    _ => name.to_owned(),
                }
            })
            .collect()
    }

    /// The states alone.
    fn states(&self) -> Vec<String> {
        let mut heard = self.heard();
        heard.retain(|event| event != "rows");
        heard
    }

    fn state(&self) -> State {
        lock(&self.recognizer.desk).state.1.clone()
    }

    /// Waits until the thread rests after it answered the page.
    fn rests(&self) {
        until("the end", || {
            let answered = lock(&self.events)
                .iter()
                .any(|event| event["kind"] == "state" && event["state"]["state"] != "idle");
            answered && self.state() == State::Idle
        });
    }

    /// What the page reads.
    fn read(&self) -> Value {
        let recording = self.script(|script| script.recording);
        let found =
            commands::Recognition::read(&self.library, self.item, recording, On::Item, None, None);
        serde_json::to_value(found.unwrap()).unwrap()
    }

    fn saved(&self) -> Vec<u32> {
        let chunks = lock(&self.library.workspace).recognized_chunks(&[self.version]);
        let mut chunks: Vec<_> = chunks.unwrap()[&self.version].iter().copied().collect();
        chunks.sort();
        chunks
    }

    fn asked(&self) -> bool {
        (lock(&self.library.workspace).recognition_asked(self.item)).unwrap()
    }

    /// YouTube's automatic track arrives.
    fn caption(&self) {
        let folder = lock(&self.library.archive).item_folder(self.item).unwrap();
        fs::write(folder.join(AUTOMATIC), srt(&[(1., 3., "published")])).unwrap();
    }
}

fn working(percents: &[u32]) -> Vec<String> {
    (percents.iter())
        .map(|percent| format!("working {percent}"))
        .collect()
}

const PERCENTS: [u32; 12] = [8, 16, 25, 33, 41, 50, 58, 66, 75, 83, 91, 100];

#[test]
fn an_asked_item_is_captioned_to_the_end() {
    let f = Fixture::new();
    let offer = |asked, percent| json!({"asked": asked, "percent": percent, "askAt": null});
    assert_eq!(f.read(), json!({"rows": false, "offer": offer(true, 0)}));
    assert_eq!(f.heard(), ["idle"]);
    let rounds = f.run(|| {
        f.watch(0.0);
        f.rests();
    });
    let heard = f.heard();
    let states: Vec<_> = heard.iter().filter(|event| *event != "rows").collect();
    let mut expected = vec!["preparing".to_owned()];
    expected.extend(working(&PERCENTS));
    expected.push("idle".into());
    assert_eq!(states, expected.iter().collect::<Vec<_>>());
    // At once for what starts within two minutes, and then only at the end.
    let rows: Vec<_> = (heard.iter().enumerate())
        .filter(|(_, event)| *event == "rows")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(rows, [1, 3, 5, 7, 9, heard.len() - 2]);

    assert_eq!(f.chunks(), (0..CHUNKS).collect::<Vec<_>>());
    assert_eq!(f.script(|script| script.blocks.clone()), [0, 1, 2]);
    assert_eq!(f.read(), json!({"rows": true, "offer": offer(true, 100)}));
    let rows = lock(&f.library.workspace).recognized(&[f.version]).unwrap();
    let cues = &rows[0].1;
    assert_eq!(cues.len(), CHUNKS as usize);
    // On the seconds of the file.
    assert!((cues[1].start - 24.65).abs() < 0.01, "{:?}", cues[1]);
    assert!((cues[1].end - 26.15).abs() < 0.01, "{:?}", cues[1]);

    let [round] = &*rounds else {
        panic!("{rounds:?}");
    };
    assert_eq!((round.item, round.chunks), (f.item, CHUNKS));
    assert!(round.load_ms.is_some() && round.rested_ms == 0);
    assert!((round.audio_seconds - f64::from(LENGTH)).abs() < 0.1);
    assert_eq!(round.outcome, RecognitionOutcome::Done);
}

#[test]
fn a_file_that_claims_an_absurd_length_is_not_offered() {
    let f = Fixture::new();
    assert!(f.read()["offer"].is_object());
    for length in [1e300, f64::INFINITY, f64::NAN, -1.0, 31.0 * 86_400.0] {
        let mut probed = lock(&f.library.probed);
        probed.get_mut(&f.version).unwrap().facts.length = Some(length);
        drop(probed);
        assert_eq!(f.read()["offer"], Value::Null, "{length}");
    }
}

#[test]
fn nothing_runs_unasked() {
    let f = Fixture::new();
    f.stop();
    let rounds = f.run(|| {
        f.watch(0.0);
        pause(300);
        assert_eq!(f.state(), State::Idle);
        // The press alone starts it.
        f.ask();
        f.rests();
    });
    assert_eq!(f.chunks().len(), CHUNKS as usize);
    assert_eq!(rounds.len(), 1);
}

#[test]
fn the_page_hears_another_state_before_idle_on_every_visit() {
    let f = Fixture::new();
    f.run(|| {
        f.watch(0.0);
        f.rests();
        f.heard();
        // All is made.
        f.leave();
        f.watch(0.0);
        f.rests();
        assert_eq!(f.heard(), ["preparing", "idle"]);
        f.ask();
        f.rests();
        assert_eq!(f.heard(), ["preparing", "idle"]);
        // Nothing can be made, as the item is being recorded.
        f.leave();
        f.script(|script| script.recording = true);
        f.watch(0.0);
        f.rests();
        assert_eq!(f.heard(), ["preparing", "idle"]);
        f.leave();
        f.script(|script| script.recording = false);
        f.caption();
        f.watch(0.0);
        f.rests();
        assert_eq!(f.heard(), ["preparing", "rows", "idle"]);
    });
    assert!(!f.asked());

    // Twice before the thread looks, and again while it says so already.
    let f = Fixture::new();
    f.script(|script| script.holds = true);
    f.run(|| {
        f.watch(0.0);
        f.leave();
        f.watch(0.0);
        f.reaches(1);
        f.heard();
        f.stop();
        f.ask();
        f.script(|script| script.holds = false);
        f.rests();
    });
    let states = f.states();
    // The chunk in progress is kept.
    assert_eq!(states[..2], ["working 8", "preparing"]);
}

#[test]
fn a_seek_is_followed_after_the_chunk_in_progress() {
    let f = Fixture::new();
    f.script(|script| script.holds = true);
    f.run(|| {
        f.watch(150.0);
        f.reaches(1);
        f.watch(220.0);
        f.watch(30.0);
        f.script(|script| script.holds = false);
        f.rests();
    });
    assert_eq!(f.chunks(), [5, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 0]);
    assert_eq!(f.saved(), (0..CHUNKS).collect::<Vec<_>>());
}

#[test]
fn work_ends_with_the_chunk_in_progress_and_goes_on_later() {
    for stops in [false, true] {
        let f = Fixture::new();
        f.script(|script| script.holds = true);
        let rounds = f.run(|| {
            f.watch(0.0);
            f.reaches(1);
            if stops {
                f.stop()
            } else {
                f.leave()
            }
            f.script(|script| script.holds = false);
            f.rests();
            assert_eq!(f.chunks(), [0]);
            assert_eq!(f.asked(), !stops);
            assert_eq!(f.read()["rows"], true);
            assert_eq!(f.read()["offer"]["percent"], 8);
            f.heard();
            if stops {
                f.ask()
            } else {
                f.watch(0.0)
            }
            f.rests();
        });
        assert_eq!(f.chunks(), (0..CHUNKS).collect::<Vec<_>>());
        let outcomes: Vec<_> = rounds.iter().map(|round| round.outcome).collect();
        assert_eq!(
            outcomes,
            [RecognitionOutcome::Stopped, RecognitionOutcome::Done]
        );
        // The model stayed loaded.
        assert_eq!(rounds[1].load_ms, None);
    }
}

#[test]
fn a_decode_ends_once_its_item_is_not_wanted() {
    let f = Fixture::new();
    f.script(|script| script.stalls = true);
    f.run(|| {
        for round in 1..=3 {
            f.watch(0.0);
            until("the decode", || {
                f.script(|script| script.blocks.len() as u32 == round)
            });
            match round {
                1 => f.leave(),
                2 => f.stop(),
                _ => f.recognizer.want(Some(WantedRecognition {
                    item: Item::new("Another", None).id(),
                    alone: None,
                    at: 0.0,
                })),
            }
            until("the end", || f.script(|script| script.cancelled == round));
            until("idle", || f.state() == State::Idle);
            // The promotion gets the item at once.
            let gate = &f.library.analyzing;
            assert!(gate.apply(f.item, &Cancel::default()).is_some());
            f.leave();
            f.ask();
        }
    });
    assert!(f.chunks().is_empty());
}

#[test]
fn a_decode_that_stalls_fails_its_chunk_and_lets_the_promotion_in() {
    let mut f = Fixture::new();
    f.recognizer.decode = Duration::from_millis(500);
    f.script(|script| script.stalls = true);
    f.run(|| {
        f.watch(0.0);
        until("the decode", || f.script(|script| script.blocks.len() == 1));
        let plan = f.library.analyzing.apply(f.item, &Cancel::default());
        assert!(plan.is_some());
        f.script(|script| {
            assert_eq!(script.cancelled, 1);
            script.stalls = false;
        });
        drop(plan);
        f.rests();
    });
    assert_eq!(f.saved(), (1..CHUNKS).collect::<Vec<_>>());

    let mut f = Fixture::new();
    f.recognizer.decode = Duration::from_millis(20);
    f.script(|script| script.stalls = true);
    let rounds = f.run(|| {
        f.watch(0.0);
        until("the failure", || matches!(f.state(), State::Failed { .. }));
    });
    assert_eq!(f.states(), ["idle", "preparing", "failed sound"]);
    assert_eq!(f.script(|script| script.cancelled), FAILURES);
    assert_eq!(rounds[0].chunks, 0);
}

#[test]
fn quitting_ends_the_chunk_in_progress() {
    let f = Fixture::new();
    f.script(|script| script.holds = true);
    let rounds = f.run(|| {
        f.watch(0.0);
        f.reaches(1);
    });
    assert!(f.saved().is_empty());
    assert!(f.asked());
    assert_eq!(rounds[0].outcome, RecognitionOutcome::Stopped);
}

#[test]
fn work_rests_beside_a_save_and_away_from_the_playhead_beside_a_translation() {
    let f = Fixture::new();
    f.script(|script| {
        script.takes = 20;
        script.writing = true;
    });
    let rounds = f.run(|| {
        f.watch(0.0);
        f.rests();
    });
    let [round] = &*rounds else {
        panic!("{rounds:?}");
    };
    // After every chunk but the last, for as long as it took.
    assert!(round.rested_ms >= 11 * 20, "{round:?}");

    let f = Fixture::new();
    f.script(|script| {
        script.takes = 20;
        script.translating = true;
    });
    let rounds = f.run(|| {
        f.watch(0.0);
        until("the rest", || f.saved().len() == CHUNKS as usize);
        f.rests();
    });
    // Chunks 3 to 11 start more than a minute ahead.
    let rested = rounds[0].rested_ms;
    assert!(rested >= 9 * 20, "{rested}");

    let f = Fixture::new();
    f.script(|script| script.translating = true);
    for chunk in 3..CHUNKS {
        (lock(&f.library.workspace).save_recognized(f.version, chunk, &[])).unwrap();
    }
    let rounds = f.run(|| {
        f.watch(0.0);
        f.rests();
    });
    assert_eq!((rounds[0].chunks, rounds[0].rested_ms), (3, 0));
}

#[test]
fn song_detection_waits_only_while_captions_near_the_playhead_are_missing() {
    let f = Fixture::new();
    f.script(|script| script.holds = true);
    assert!(!f.recognizer.near());
    f.run(|| {
        f.watch(0.0);
        f.reaches(1);
        assert!(f.recognizer.near());
        f.script(|script| script.holds = false);
        f.rests();
        assert!(!f.recognizer.near());
    });
    // Of chunks that played before, and of those far ahead.
    let f = Fixture::new();
    for chunk in 4..8 {
        (lock(&f.library.workspace).save_recognized(f.version, chunk, &[])).unwrap();
    }
    f.script(|script| script.holds = true);
    f.run(|| {
        f.watch(110.0);
        f.reaches(1);
        assert!(!f.recognizer.near());
    });
    assert_eq!(f.chunks(), [8]);
}

#[test]
fn a_chunk_that_fails_is_passed_over_until_the_next_visit() {
    let f = Fixture::new();
    f.script(|script| script.fails = 4..6);
    f.run(|| {
        f.watch(0.0);
        f.rests();
        assert_eq!(f.saved(), [0, 1, 2, 3, 6, 7, 8, 9, 10, 11]);
        assert_eq!(f.read()["offer"]["percent"], 83);
        f.script(|script| script.fails = 0..0);
        f.heard();
        f.ask();
        f.rests();
        assert_eq!(f.read()["offer"]["percent"], 100);
    });
    assert_eq!(f.chunks()[CHUNKS as usize..], [4, 5]);
}

#[test]
fn three_failures_in_a_row_end_the_round_until_the_person_asks_again() {
    let f = Fixture::new();
    f.script(|script| script.fails = 1..CHUNKS);
    let rounds = f.run(|| {
        f.watch(0.0);
        until("the failure", || matches!(f.state(), State::Failed { .. }));
        assert_eq!(f.chunks(), [0, 1, 2, 3]);
        // The playhead alone changes nothing.
        f.watch(200.0);
        pause(1200);
        assert_eq!(f.chunks().len(), 4);
        f.script(|script| script.fails = 0..0);
        f.ask();
        f.rests();
    });
    assert_eq!(f.states()[..3], ["idle", "preparing", "working 8"]);
    let failed = RecognitionOutcome::Failed {
        failure: Failure::Sound,
    };
    assert_eq!(rounds[0].outcome, failed);
    assert_eq!(f.saved().len(), CHUNKS as usize);
}

#[test]
fn a_model_that_does_not_start_and_rows_that_cannot_be_saved_end_the_round() {
    let f = Fixture::new();
    f.script(|script| script.refuses_to_load = true);
    f.run(|| {
        f.watch(0.0);
        until("the failure", || matches!(f.state(), State::Failed { .. }));
    });
    assert_eq!(f.states(), ["idle", "preparing", "failed start"]);

    let f = Fixture::new();
    let id = lock(&f.library.archive).id();
    let database = f.dir.path().join(format!("workspaces/{id}.sqlite"));
    (rusqlite::Connection::open(database).unwrap())
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON recognized_captions
             BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .unwrap();
    f.run(|| {
        f.watch(0.0);
        until("the failure", || matches!(f.state(), State::Failed { .. }));
    });
    assert_eq!(f.heard(), ["idle", "preparing", "failed save"]);
    assert_eq!(f.chunks(), [0]);
}

#[test]
fn an_asked_item_starts_once_the_model_is_installed() {
    let f = Fixture::without_model();
    f.ask();
    f.run(|| {
        f.watch(0.0);
        pause(300);
        assert_eq!(f.heard(), ["idle"]);
        f.recognizer.speech.download().unwrap();
        f.rests();
    });
    assert_eq!(f.states()[..2], ["preparing", "working 8"]);
    assert_eq!(f.saved().len(), CHUNKS as usize);
}

#[test]
fn deleting_the_model_ends_the_work_and_keeps_what_it_made() {
    let f = Fixture::new();
    f.script(|script| script.holds = true);
    f.run(|| {
        f.watch(0.0);
        f.reaches(1);
        f.recognizer.speech.remove().unwrap();
        f.script(|script| script.holds = false);
        until("the sessions", || f.script(|script| script.unloads == 1));
        assert_eq!(f.state(), State::Idle);
        assert_eq!((f.saved(), f.asked()), (vec![0], true));
        // Nothing of it is left on the disk.
        until("the files", || !f.dir.path().join("speech").exists());
        f.heard();
        f.recognizer.speech.download().unwrap();
        f.rests();
    });
    assert_eq!(f.states()[..2], ["preparing", "working 16"]);
    assert_eq!(f.script(|script| script.loads), 2);
}

#[test]
fn an_unused_model_unloads() {
    let mut f = Fixture::new();
    f.recognizer.idle = Duration::from_millis(50);
    f.run(|| {
        f.watch(0.0);
        f.rests();
        until("the unload", || f.script(|script| script.unloads == 1));
    });
    assert_eq!(f.script(|script| script.loads), 1);
}

#[test]
fn a_published_track_ends_the_work_and_the_ask() {
    let f = Fixture::new();
    f.script(|script| script.holds = true);
    f.run(|| {
        f.watch(0.0);
        f.reaches(1);
        f.caption();
        f.script(|script| script.holds = false);
        f.rests();
    });
    // The rest of the block is made.
    assert_eq!(f.chunks(), [0, 1, 2, 3]);
    assert!(!f.asked());
    assert_eq!(f.read(), json!({"rows": false, "offer": null}));
    let heard = f.heard();
    assert_eq!(heard[heard.len() - 2..], ["rows", "idle"]);
}

#[test]
fn a_promotion_comes_first_and_the_work_goes_on_after_it() {
    let f = Fixture::new();
    f.script(|script| script.holds = true);
    f.run(|| {
        f.watch(0.0);
        f.reaches(1);
        // The chunks in memory need no file, so the plan does not wait for them.
        let plan = f.library.analyzing.apply(f.item, &Cancel::default());
        f.script(|script| script.holds = false);
        until("the wait", || {
            f.chunks().len() == 4 && f.state() == State::Preparing
        });
        assert!(!f.recognizer.near());
        assert_eq!(f.script(|script| script.blocks.clone()), [0]);
        drop(plan);
        f.rests();
    });
    assert_eq!(f.saved().len(), CHUNKS as usize);
    let states = f.states();
    assert_eq!(
        states[4..8],
        ["working 25", "working 33", "preparing", "working 41"]
    );
}

#[test]
fn a_save_that_the_promotion_still_has_to_do_stops_nothing() {
    let f = Fixture::new();
    {
        let archive = lock(&f.library.archive);
        let mut workspace = lock(&f.library.workspace);
        let now = Timestamp::now();
        let _ = promotion::begin(&archive, &mut workspace, f.item, now, now).unwrap();
        let probe = promotion::Probe {
            watch: promotion::Watch::Processed,
            started: None,
            chat_replay: false,
            height: None,
        };
        let _ = promotion::observe(&archive, &mut workspace, f.item, Some(probe), now).unwrap();
        let record = &archive.catalog().items[&f.item].record;
        assert!(!workspace.may_analyze(record, true).unwrap());
    }
    f.run(|| {
        f.watch(0.0);
        f.rests();
    });
    assert_eq!(f.saved().len(), CHUNKS as usize);
}

#[test]
fn a_version_alone_is_captioned_on_its_own_seconds() {
    let f = Fixture::new();
    f.run(|| {
        f.recognizer.want(Some(WantedRecognition {
            item: f.item,
            alone: Some(f.version),
            at: 280.0,
        }));
        f.reaches(1);
        f.rests();
    });
    assert_eq!(f.chunks()[..2], [10, 11]);
}

#[test]
fn the_end_of_a_recording_starts_the_work() {
    let f = Fixture::new();
    f.script(|script| script.recording = true);
    f.run(|| {
        f.watch(0.0);
        f.rests();
        assert_eq!(f.read()["offer"], Value::Null);
        assert!(f.chunks().is_empty());
        f.script(|script| script.recording = false);
        f.reaches(CHUNKS as usize);
        until("the end", || f.state() == State::Idle);
    });
}
