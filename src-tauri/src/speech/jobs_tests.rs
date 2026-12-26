use super::*;
use fermata_core::MediaKind;
use fermata_core::archive::{Archive, Channel, Origin, Span};
use fermata_core::index::AudioResult;
use fermata_core::music::detection::Analysis;
use std::sync::Arc;

/// Answers as the installed model `version` would, after `during` runs mid-transcription.
struct Fake<F> {
    version: u32,
    during: F,
}

impl<F: Fn(&Cancel) -> Result<(), Failure>> Engine for Fake<F> {
    fn transcribe(
        &self,
        input: &Input,
        cancel: &Cancel,
        model: &mut Option<SpeechModel>,
        progress: &mut dyn FnMut(f64, Duration),
    ) -> Result<Vec<Segment>, Failure> {
        *model = Some(SpeechModel {
            name: "Haas-ja-v1.5".into(),
            version: self.version,
        });
        progress(5.0, Duration::ZERO);
        (self.during)(cancel)?;
        if cancel.is_cancelled() {
            return Err(Failure::Decode);
        }
        let span = |start, end| TranscriptSpan::new(start, end, Some(input.version));
        Ok(vec![
            Segment::new(span(12.0, 13.5), format!("v{}", self.version)),
            Segment::new(span(2.0, 3.0), "first"),
        ])
    }
}

fn ok(_: &Cancel) -> Result<(), Failure> {
    Ok(())
}

struct Fixture {
    library: Arc<Library>,
    item: ItemId,
    version: VersionId,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::create(dir.path().join("archive")).unwrap();
        let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
        let item = Item::new("Talk", None);
        let version = {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            let channel = Channel::new("Fixture", vec![]);
            let _ = archive.create_channel(&channel, &mut workspace).unwrap();
            let media = (archive.stage_media(MediaKind::Audio, Origin::Download)).unwrap();
            std::fs::write(media.path(), b"synthetic").unwrap();
            let _ = (archive.create_item(channel.id(), &item, Some(&media), &[], &mut workspace))
                .unwrap();
            media.version().id
        };
        Self {
            library: Arc::new(library),
            item: item.id(),
            version,
            _dir: dir,
        }
    }

    fn request(&self) -> TranscriptRequest {
        assert!(
            lock(&self.library.workspace)
                .request_transcript(self.item)
                .unwrap()
        );
        next(&self.library, || true, |_| HashSet::new()).unwrap()
    }

    fn run(&self, stop: &Cancel, engine: &impl Engine) {
        let run = Run::claim(&self.library, self.request(), stop).unwrap();
        run.execute(&self.library, engine, || false);
    }

    fn generated(&self) -> Option<GeneratedTranscript> {
        lock(&self.library.archive)
            .read_transcript(self.item)
            .unwrap()
            .generated
    }

    fn stage(&self) -> TranscriptStage {
        let jobs = lock(&self.library.transcription);
        assert!(jobs.stage(self.item).is_none());
        let ended = jobs.ended().find(|(id, _)| *id == self.item);
        ended.unwrap().1.clone()
    }

    fn pending(&self) -> usize {
        lock(&self.library.workspace)
            .pending_transcripts()
            .unwrap()
            .len()
    }
}

#[test]
fn a_rerun_after_a_model_update_replaces_the_result() {
    let f = Fixture::new();
    let stop = Cancel::default();
    f.run(
        &stop,
        &Fake {
            version: 1,
            during: ok,
        },
    );
    let first = f.generated().unwrap();
    assert_eq!(first.model.version, 1);
    assert_eq!(first.input, f.version);
    assert_eq!(first.singing, None);
    assert_eq!(
        first
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>(),
        ["first", "v1"]
    );
    assert_eq!(
        first.segments[0].span().version(),
        None,
        "placed on the item's clock"
    );
    assert_eq!(f.stage(), TranscriptStage::Done { segments: 2 });
    assert_eq!(f.pending(), 0);
    assert!(
        lock(&f.library.workspace)
            .has_generated_transcript(f.item)
            .unwrap()
    );

    // Updating the model queues nothing. `다시 생성` runs with the new one.
    f.run(
        &stop,
        &Fake {
            version: 2,
            during: ok,
        },
    );
    let second = f.generated().unwrap();
    assert_eq!(second.model.version, 2);
    assert_eq!(second.segments[1].text, "v2");
}

#[test]
fn cancelling_or_failing_keeps_the_last_result_and_spends_the_request() {
    let f = Fixture::new();
    let stop = Cancel::default();
    f.run(
        &stop,
        &Fake {
            version: 1,
            during: ok,
        },
    );
    let kept = f.generated();

    let library = f.library.clone();
    let item = f.item;
    f.run(
        &stop,
        &Fake {
            version: 2,
            during: move |cancel: &Cancel| {
                let mut jobs = lock(&library.transcription);
                jobs.cancel(&mut lock(&library.workspace), item).unwrap();
                assert!(cancel.is_cancelled());
                Ok(())
            },
        },
    );
    assert_eq!(f.generated(), kept);
    assert_eq!(f.stage(), TranscriptStage::Cancelled);
    assert_eq!(f.pending(), 0);

    f.run(
        &stop,
        &Fake {
            version: 2,
            during: |_: &Cancel| Err(Failure::Decode),
        },
    );
    assert_eq!(f.generated(), kept);
    assert_eq!(
        f.stage(),
        TranscriptStage::Failed {
            failure: Failure::Decode
        }
    );
    assert_eq!(f.pending(), 0, "nothing retries by itself");
}

#[test]
fn clearing_an_ended_run_keeps_its_result_and_a_run_that_waits() {
    let f = Fixture::new();
    let engine = Fake {
        version: 1,
        during: ok,
    };
    f.run(&Cancel::default(), &engine);
    let _ = f.request();
    lock(&f.library.transcription).dismiss(&[f.item]);
    assert_eq!(lock(&f.library.transcription).ended().count(), 0);
    assert!(f.generated().is_some());
    assert_eq!(f.pending(), 1);
}

#[test]
fn a_quit_keeps_the_last_result_and_starts_over_at_launch() {
    let f = Fixture::new();
    f.run(
        &Cancel::default(),
        &Fake {
            version: 1,
            during: ok,
        },
    );
    let kept = f.generated();
    let stop = Cancel::default();
    let quit = stop.clone();
    f.run(
        &stop,
        &Fake {
            version: 2,
            during: move |_: &Cancel| {
                quit.cancel();
                Ok(())
            },
        },
    );
    assert_eq!(f.generated(), kept);
    lock(&f.library.workspace).prune_transcripts().unwrap();
    let request = next(&f.library, || true, |_| HashSet::new()).unwrap();
    assert!(request.manual);
    let run = Run::claim(&f.library, request, &Cancel::default()).unwrap();
    run.execute(
        &f.library,
        &Fake {
            version: 2,
            during: ok,
        },
        || false,
    );
    assert_eq!(f.generated().unwrap().model.version, 2);
}

#[test]
fn a_cancelled_waiting_run_never_starts() {
    let f = Fixture::new();
    let request = f.request();
    let mut jobs = lock(&f.library.transcription);
    jobs.cancel(&mut lock(&f.library.workspace), f.item)
        .unwrap();
    drop(jobs);
    assert_eq!(f.stage(), TranscriptStage::Cancelled);
    assert!(Run::claim(&f.library, request, &Cancel::default()).is_none());
}

#[test]
fn a_run_waits_for_the_model_and_singing_detection() {
    let f = Fixture::new();
    let _ = f.request();
    let model = next(&f.library, || false, |_| HashSet::new());
    assert!(model.is_none(), "the model downloads");
    let singing = next(&f.library, || true, |items| items.iter().copied().collect());
    assert!(singing.is_none());
    assert!(next(&f.library, || true, |_| HashSet::new()).is_some());
}

#[test]
fn skipped_singing_comes_from_the_input_else_another_placed_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let channel = Channel::new("Fixture", vec![]);
    let _ = archive.create_channel(&channel, &mut workspace).unwrap();
    let span = |at, broadcast, length| Span {
        at,
        broadcast,
        length,
        estimated: false,
    };
    let staged = |map| {
        let mut media = (archive.stage_media(MediaKind::Audio, Origin::Recording)).unwrap();
        std::fs::write(media.path(), b"synthetic").unwrap();
        media.set_map(map);
        media
    };
    // The input has a cut at 60 seconds.
    let first = staged(vec![span(0.0, 0.0, 60.0), span(60.0, 500.0, 100.0)]);
    // A later version placed 10 seconds in, with cuts.
    let later = staged(vec![
        span(0.0, 10.0, 20.0),
        span(25.0, 40.0, 20.0),
        span(45.0, 500.0, 20.0),
    ]);
    let mut item = Item::new("Singing", None);
    item.live = Some(fermata_core::archive::Live::Settled);
    let _ = (archive.create_item(channel.id(), &item, Some(&first), &[], &mut workspace)).unwrap();
    let _ = (archive.update_item(item.id(), Some(&later), &[], &mut workspace, |_| {})).unwrap();
    let item = archive.catalog().items[&item.id()].record.clone();
    let input = item.representative().unwrap().clone();
    assert_eq!(input.id, first.version().id);
    let other = later.version().id;
    let analysis = |spans: Vec<Range>| AudioResult {
        model_version: 2,
        audio: Analysis {
            duration: 60.0,
            spans,
        },
    };
    let range = |start, end| Range { start, end };

    assert_eq!(skips(&workspace, &item, &input).unwrap(), (None, vec![]));
    let mapped = analysis(vec![range(5.0, 35.0)]);
    (workspace.save_audio(&AudioInput::Local(other), &mapped)).unwrap();
    let (singing, skipped) = skips(&workspace, &item, &input).unwrap();
    assert_eq!(singing, Some(2));
    assert_eq!(skipped, [range(15.0, 30.0), range(40.0, 50.0)]);

    // A span that lands on both sides of the input's cut stays split there.
    let across = analysis(vec![range(25.0, 65.0)]);
    (workspace.save_audio(&AudioInput::Local(other), &across)).unwrap();
    let (_, skipped) = skips(&workspace, &item, &input).unwrap();
    assert_eq!(skipped, [range(40.0, 60.0), range(60.0, 80.0)]);

    let own = analysis(vec![range(1.0, 2.0)]);
    (workspace.save_audio(&AudioInput::Local(input.id), &own)).unwrap();
    assert_eq!(
        skips(&workspace, &item, &input).unwrap().1,
        [range(1.0, 2.0)]
    );
}

#[test]
fn both_kinds_of_success_queue_only_with_acceptance_and_the_setting() {
    for (manual, accepted, automatic) in [
        (true, true, true),
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        let f = Fixture::new();
        let library = &f.library;
        let request = {
            let archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            assert!(workspace.automatic_summary().unwrap());
            workspace.set_automatic_summary(automatic).unwrap();
            if manual {
                workspace.request_transcript(f.item).unwrap();
            } else {
                workspace.transcript_media(f.item).unwrap();
                workspace.transcript_due(&archive, f.item).unwrap();
            }
            workspace.pending_transcripts().unwrap()[0]
        };
        assert_eq!(request.manual, manual);
        let run = Run::claim(library, request, &Cancel::default()).unwrap();
        let now = Timestamp::now();
        let mut record = GeneratedTranscript::new(
            f.item,
            SpeechModel {
                name: "fixture".into(),
                version: 1,
            },
            f.version,
            now,
            now,
        );
        record
            .segments
            .push(Segment::new(TranscriptSpan::new(1., 2., None), "source"));
        run.finish(library, Ok(record), Instant::now(), accepted);
        assert_eq!(f.stage(), TranscriptStage::Done { segments: 1 });
        let mut workspace = lock(&library.workspace);
        workspace.set_automatic_summary(true).unwrap();
        let pending = workspace.pending_summaries().unwrap();
        assert_eq!(pending.len(), usize::from(accepted && automatic));
        assert!(pending.iter().all(|r| !r.manual && r.item == f.item));
        workspace.set_automatic_summary(false).unwrap();
        assert!(workspace.pending_summaries().unwrap().is_empty());
    }
}
