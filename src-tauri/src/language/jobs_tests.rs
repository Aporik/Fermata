use super::*;
use crate::language::tests::Fixture as Server;
use fermata_core::MediaKind;
use fermata_core::archive::{
    Archive, Channel, GeneratedTranscript, Item, Origin, Segment, SpeechModel, TranscriptSpan,
};

fn tone(path: &std::path::Path) {
    let ffmpeg = fermata_core::process::bundled(&crate::tools::bundled_folder(), "ffmpeg").unwrap();
    assert!(
        fermata_core::process::command(&ffmpeg)
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=5",
                "-f",
                "matroska"
            ])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

struct Fixture {
    library: Library,
    item: ItemId,
    sound: [Audio; 1],
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::create(dir.path().join("archive")).unwrap();
        let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
        let item = Item::new("private-title", None);
        let version = {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            workspace.set_automation(true).unwrap();
            let channel = Channel::new("Fixture", vec![]);
            let _ = archive.create_channel(&channel, &mut workspace).unwrap();
            let media = archive
                .stage_media(MediaKind::Audio, Origin::Download)
                .unwrap();
            tone(media.path());
            let _ = archive
                .create_item(channel.id(), &item, Some(&media), &[], &mut workspace)
                .unwrap();
            media.version().id
        };
        let fixture = Self {
            library,
            item: item.id(),
            sound: [Audio {
                version,
                length: 5.,
            }],
            _dir: dir,
        };
        fixture.transcribe("private-source");
        fixture
    }

    fn transcribe(&self, text: &str) {
        let mut archive = lock(&self.library.archive);
        let mut workspace = lock(&self.library.workspace);
        let now = Timestamp::now();
        let mut transcript = GeneratedTranscript::new(
            self.item,
            SpeechModel {
                name: "test".into(),
                version: 1,
            },
            self.sound[0].version,
            now,
            now,
        );
        if !text.is_empty() {
            transcript
                .segments
                .push(Segment::new(TranscriptSpan::new(2., 4., None), text));
        }
        let _ = archive
            .save_generated_transcript(&transcript, &mut workspace)
            .unwrap();
    }

    fn due(&self) {
        let archive = lock(&self.library.archive);
        lock(&self.library.workspace)
            .summary_due(&archive, self.item, self.sound[0].version)
            .unwrap();
    }

    fn manual(&self, regenerate: bool, stop: &Cancel) -> Run {
        assert!(
            lock(&self.library.workspace)
                .request_summary(self.item, regenerate)
                .unwrap()
        );
        let request = next(&self.library, || true).unwrap();
        Run::claim(&self.library, request, stop).unwrap()
    }

    fn run(&self, scenario: &str) -> Vec<Event> {
        let run = self.manual(false, &Cancel::default());
        let server = Server::new(scenario);
        crate::diagnostics::capture(|| {
            run.execute(
                &self.library,
                |_| {
                    let opened = Opened {
                        _lease: std::fs::File::open(&server.model).unwrap(),
                        gguf: server.model,
                        model: "test".into(),
                        version: 1,
                        sha256: "a".repeat(64),
                    };
                    Ok((opened, server.runtime))
                },
                || true,
            );
        })
    }

    fn read(&self) -> summary::Reading {
        lock(&self.library.archive)
            .read_summary(self.item, &self.sound)
            .unwrap()
            .unwrap()
    }
}

#[test]
fn rejected_claims_and_child_failures_never_log_content() {
    for scenario in ["invalid", "child-failure"] {
        let f = Fixture::new();
        let events = f.run(scenario);
        let log = serde_json::to_string(&events).unwrap();
        assert!(!log.contains("private-") && !log.contains("Summarize") && !log.contains("gguf"));
        let Some(Event::Summary(event)) = events.last() else {
            panic!("missing summary event")
        };
        assert!(matches!(event.outcome, Outcome::Failed { .. }));
        assert_eq!(event.rejected, if scenario == "invalid" { 2 } else { 0 });
        assert!(matches!(
            events[0],
            Event::LanguageRuntime(diagnostics::LanguageRuntime {
                outcome: diagnostics::RuntimeOutcome::Failed { .. },
                ..
            })
        ));
        assert_eq!(events.len(), if scenario == "invalid" { 2 } else { 3 });
        assert!(next(&f.library, || true).is_none());
    }
}

#[test]
fn cancel_failure_and_quit_keep_the_result_and_only_quit_resumes() {
    let f = Fixture::new();
    let events = f.run("summary");
    assert!(
        matches!(events.last(), Some(Event::Summary(diagnostics::Summary {
        chunks: 1, accepted: 1, rejected: 0, outcome: Outcome::Done, paused_ms, ..
    })) if *paused_ms > 0)
    );
    let kept = f.read().record;
    assert!(crate::language::commands::enqueue(&f.library, f.item, false).is_err());
    let mut replacement = kept.clone();
    replacement.claims[0].text = "replacement".into();
    let library = &f.library;
    let stop = Cancel::default();
    let run = f.manual(true, &stop);
    lock(&library.summaries)
        .cancel(&mut lock(&library.workspace), f.item)
        .unwrap();
    run.finish(library, Ok(replacement.clone()), &f.sound);
    assert_eq!(f.read().record, kept);
    assert!(next(library, || true).is_none());
    f.manual(true, &stop)
        .finish(library, Err(Failure::Model), &f.sound);
    assert!(next(library, || true).is_none());
    assert_eq!(f.read().record, kept);
    let run = f.manual(true, &stop);
    stop.cancel();
    run.finish(library, Ok(replacement), &f.sound);
    assert_eq!(f.read().record, kept);
    assert!(next(library, || true).is_none(), "running is not queued");
    lock(&library.workspace).resume_summaries(false).unwrap();
    let pending = next(library, || true).unwrap();
    assert!(pending.manual && pending.regenerate);
    assert!(Run::claim(library, pending, &Cancel::default()).is_some());
}

#[test]
fn stale_results_in_a_fresh_workspace_never_queue() {
    let f = Fixture::new();
    f.run("summary");
    f.transcribe("changed");
    assert!(f.read().stale);
    let mut workspace = Workspace::open(f._dir.path().join("fresh.db")).unwrap();
    lock(&f.library.archive).reindex(&mut workspace).unwrap();
    workspace.set_automation(true).unwrap();
    workspace
        .summary_due(&lock(&f.library.archive), f.item, f.sound[0].version)
        .unwrap();
    assert!(workspace.pending_summaries().unwrap().is_empty());
}

#[test]
fn an_empty_transcript_never_requests_the_model() {
    let f = Fixture::new();
    f.transcribe("");
    f.due();
    assert!(next(&f.library, || panic!("nothing to summarize")).is_none());
    f.transcribe("speech");
    f.due();
    assert!(next(&f.library, || true).is_some());
}

#[test]
fn provisional_media_and_model_downloads_leave_the_lane_free() {
    let f = Fixture::new();
    let library = &f.library;
    let live = |state| {
        let _ = lock(&library.archive)
            .update_item(f.item, None, &[], &mut lock(&library.workspace), |r| {
                r.live = Some(state)
            })
            .unwrap();
    };
    live(Live::Provisional);
    f.due();
    assert!(next(library, || panic!("not due yet")).is_none());
    live(Live::Settled);
    assert!(next(library, || false).is_none());
    let request = next(library, || true).unwrap();
    assert!(!request.manual && !request.regenerate);
    lock(&library.workspace)
        .set_automatic_summary(false)
        .unwrap();
    assert!(Run::claim(library, request, &Cancel::default()).is_none());
    lock(&library.workspace)
        .set_automatic_summary(true)
        .unwrap();
    assert!(next(library, || true).is_none());
    f.due();
    let request = next(library, || true).unwrap();
    let stop = Cancel::default();
    let run = Run::claim(library, request, &stop).unwrap();
    stop.cancel();
    run.finish(library, Err(Failure::Model), &[]);
    let mut workspace = lock(&library.workspace);
    workspace.set_automation(false).unwrap();
    workspace.resume_summaries(true).unwrap();
    assert!(workspace.pending_summaries().unwrap().is_empty());
}

#[test]
fn manual_demand_requires_saved_sound_but_captions_alone_supply_the_rows() {
    use crate::language::commands::enqueue;
    use fermata_core::archive::{Attachment, AttachmentKind};
    let f = Fixture::new();
    let library = &f.library;
    let saved = Item::new("captions", None);
    let online = Item::new("online", None);
    {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let channel = Channel::new("Fixture", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let media = archive
            .stage_media(MediaKind::Audio, Origin::Download)
            .unwrap();
        tone(media.path());
        for (item, file) in [(&saved, Some(&media)), (&online, None)] {
            let caption = archive
                .stage_attachment(Attachment {
                    file: "subtitles.ja.srt".into(),
                    kind: AttachmentKind::Subtitles(Some("ja".into())),
                    chat: None,
                })
                .unwrap();
            std::fs::write(caption.path(), "1\n00:00:01,000 --> 00:00:02,000\n字幕\n").unwrap();
            let _ = archive
                .create_item(channel.id(), item, file, &[caption], &mut workspace)
                .unwrap();
        }
    }
    assert!(enqueue(library, online.id(), false).is_err());
    enqueue(library, saved.id(), false).unwrap();
    assert!(next(library, || false).is_none());
    let request = next(library, || true).unwrap();
    assert!(request.manual && !request.regenerate);
    assert_eq!(request.item, saved.id());
}
