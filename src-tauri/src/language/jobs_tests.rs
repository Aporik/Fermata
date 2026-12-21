use super::*;
use crate::language::tests::Fixture as Server;
use fermata_core::MediaKind;
use fermata_core::archive::{
    Archive, Channel, GeneratedTranscript, Item, Live, Origin, Segment, SpeechModel, TranscriptSpan,
};
use jiff::Timestamp;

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
            let channel = Channel::new("private-channel", vec![]);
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
        self.segments(&[(2., 4., text)]);
    }

    fn segments(&self, rows: &[(f64, f64, &str)]) {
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
        for &(start, end, text) in rows {
            if !text.is_empty() {
                transcript
                    .segments
                    .push(Segment::new(TranscriptSpan::new(start, end, None), text));
            }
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
        self.run_logged(scenario).0
    }

    /// The diagnostics and the requests the fake runtime saw.
    fn run_logged(&self, scenario: &str) -> (Vec<Event>, String) {
        let run = self.manual(false, &Cancel::default());
        let server = Server::new(scenario);
        let events = crate::diagnostics::capture(|| {
            run.execute(
                &self.library,
                |_| {
                    let opened = Opened {
                        _lease: std::fs::File::open(&server.model).unwrap(),
                        gguf: server.model.clone(),
                        model: "test".into(),
                        version: 1,
                        sha256: "a".repeat(64),
                    };
                    Ok((opened, server.runtime.clone()))
                },
                || true,
            );
        });
        (events, server.events())
    }

    fn stage(&self) -> SummaryStage {
        let jobs = lock(&self.library.summaries);
        let (request, stage) = jobs.ended.front().unwrap();
        assert_eq!(request.item, self.item);
        stage.clone()
    }

    fn snapshot(&self) -> summary::Snapshot {
        lock(&self.library.archive)
            .summary_snapshot(self.item, &self.sound, &[])
            .unwrap()
            .unwrap()
    }

    fn publish(&self) {
        let frozen = self.snapshot();
        let p = &frozen.passages[0];
        let (start, end) = p.bounds().unwrap();
        let record = Summary::new(
            &frozen,
            summary::Model {
                id: "test".into(),
                version: 1,
                sha256: "a".repeat(64),
            },
            3,
            summary::Decoding::default(),
            summary::Runtime {
                tag: super::super::tag(),
                device: summary::Device::Cpu,
            },
            Timestamp::now(),
            summary::Content {
                overview: vec!["인사한다.".into(), "소개한다.".into()],
                topics: vec![summary::Topic {
                    label: "인사".into(),
                    segments: vec![1],
                }],
                segments: vec![summary::Segment {
                    id: 1,
                    start,
                    end,
                    heading: "인사".into(),
                    sentences: vec![summary::Sentence {
                        text: "인사한다.".into(),
                        evidence: p.evidence(0..1).unwrap(),
                    }],
                }],
            },
        );
        self.manual(false, &Cancel::default()).finish(
            &self.library,
            Ok((record, frozen)),
            &self.sound,
        );
    }

    fn read(&self) -> summary::Reading {
        lock(&self.library.archive)
            .read_summary(self.item, &self.sound)
            .unwrap()
            .unwrap()
    }
}

#[test]
fn rejected_proposals_and_child_failures_never_log_content() {
    for scenario in ["invalid", "child-failure"] {
        let f = Fixture::new();
        let events = f.run(scenario);
        let log = serde_json::to_string(&events).unwrap();
        assert!(!log.contains("private-") && !log.contains("요약하세요") && !log.contains("gguf"));
        let Some(Event::Summary(event)) = events.last() else {
            panic!("missing summary event")
        };
        assert!(matches!(event.outcome, Outcome::Failed { .. }));
        assert_eq!(event.rejected, if scenario == "invalid" { 2 } else { 0 });
        assert_eq!(event.rejections.bounds, event.rejected);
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
fn each_device_publishes_after_resting_between_requests() {
    for (scenario, device, requests) in [
        (
            "summary",
            summary::Device::Vulkan,
            "segment Vulkan0\noverview Vulkan0\n",
        ),
        ("cpu", summary::Device::Cpu, "segment none\noverview none\n"),
        // A GPU failure in pass 2 discards the Vulkan attempt and reruns both passes on CPU.
        (
            "overview",
            summary::Device::Cpu,
            "segment Vulkan0\noverview Vulkan0\nsegment none\noverview none\n",
        ),
    ] {
        let f = Fixture::new();
        let (events, log) = f.run_logged(scenario);
        let calls: String = (log.lines())
            .filter(|line| line.starts_with("segment") || line.starts_with("overview"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(calls, requests, "{scenario}");
        let Some(Event::Summary(event)) = events.last() else {
            panic!("missing summary event")
        };
        assert!(event.paused_ms > 0, "{scenario}");
        assert_eq!(
            (event.segments, event.accepted, event.rejected),
            (1, 1, 0),
            "{scenario}"
        );
        assert_eq!(event.outcome, Outcome::Done, "{scenario}");
        let fallback = (scenario == "overview").then_some(fermata_core::language::Error::Backend);
        assert!(events.iter().any(|e| matches!(e,
            Event::LanguageRuntime(diagnostics::LanguageRuntime {
                device: d,
                fallback: f,
                outcome: diagnostics::RuntimeOutcome::Done,
                ..
            }) if *d == device && *f == fallback
        )));
        let record = f.read().record;
        assert_eq!(record.runtime.device, device, "{scenario}");
        assert_eq!(record.prompt, summaries::PROMPT_VERSION);
        assert_eq!(record.decoding, summaries::DECODING);
        assert_eq!(record.segments[0].heading, "private-제목");
        assert_eq!(
            record.segments[0].sentences[0].evidence.rows[0].text,
            "private-source"
        );
        assert_eq!(f.stage(), SummaryStage::Done { sentences: 1 });
    }
}

#[test]
fn cancel_failure_and_quit_keep_the_result_and_only_quit_resumes() {
    let f = Fixture::new();
    let events = crate::diagnostics::capture(|| f.publish());
    assert!(matches!(
        events.last(),
        Some(Event::Summary(diagnostics::Summary {
            outcome: Outcome::Done,
            ..
        }))
    ));
    let kept = f.read().record;
    assert!(crate::language::commands::enqueue(&f.library, f.item, false).is_err());
    let mut replacement = kept.clone();
    replacement.segments[0].sentences[0].text = "replacement".into();
    let library = &f.library;
    let stop = Cancel::default();
    let run = f.manual(true, &stop);
    lock(&library.summaries)
        .cancel(&mut lock(&library.workspace), f.item)
        .unwrap();
    run.finish(library, Ok((replacement.clone(), f.snapshot())), &f.sound);
    assert_eq!(f.read().record, kept);
    assert!(next(library, || true).is_none());
    f.manual(true, &stop)
        .finish(library, Err(Failure::Model), &f.sound);
    assert!(next(library, || true).is_none());
    assert_eq!(f.read().record, kept);
    let run = f.manual(true, &stop);
    stop.cancel();
    run.finish(library, Ok((replacement, f.snapshot())), &f.sound);
    assert_eq!(f.read().record, kept);
    assert!(next(library, || true).is_none(), "running is not queued");
    lock(&library.workspace).resume_summaries(false).unwrap();
    let pending = next(library, || true).unwrap();
    assert!(pending.manual && pending.regenerate);
    assert!(Run::claim(library, pending, &Cancel::default()).is_some());
}

/// The first saved sentence of a view, which these fixtures always hold.
fn first(
    view: &crate::language::commands::SummaryView,
) -> &crate::language::commands::SummarySentence {
    &view.segments[0].sentences[0]
}

#[test]
fn watch_reads_the_last_success_and_the_exact_occurrence_it_cited() {
    let f = Fixture::new();
    let view = || crate::language::commands::view(&f.library, f.item).unwrap();
    // Before a run the timeline shows where talk lies, without text.
    let before = view();
    assert!(before.playable && before.overview.is_none());
    assert!(!before.segments.is_empty());
    assert!(
        before
            .segments
            .iter()
            .all(|s| s.heading.is_none() && s.sentences.is_empty())
    );
    f.publish();
    let saved = view();
    let overview = saved.overview.as_ref().unwrap();
    assert!(!overview.sentences.is_empty());
    assert!(
        overview
            .topics
            .iter()
            .flat_map(|t| &t.segments)
            .all(|id| { saved.segments.iter().any(|s| s.id == *id) })
    );
    assert!(saved.segments[0].heading.is_some());
    // Opened in the default player: still summarized, but no citation seeks in the app.
    lock(&f.library.seekable).insert(f.sound[0].version, false);
    assert!(view().playable && first(&view()).seek.is_none());
    lock(&f.library.seekable).clear();
    let mut replacement = f.read().record;
    let old = replacement.segments[0].sentences[0].text.clone();
    f.segments(&[(0., 1., "またね"), (2., 4., "またね")]);
    let run = f.manual(true, &Cancel::default());
    assert!(view().stale);
    assert_eq!(first(&view()).text, old);
    let snapshot = f.snapshot();
    replacement.source = snapshot.source.clone();
    replacement.segments[0].start = 0.;
    replacement.segments[0].sentences[0].text = "다시 인사한다".into();
    replacement.segments[0].sentences[0].evidence = snapshot.passages[0].evidence(1..2).unwrap();
    run.finish(&f.library, Ok((replacement, f.snapshot())), &f.sound);
    let current = view();
    assert!(!current.stale);
    // The second of two identical phrases is the one cited.
    let claim = first(&current);
    assert_eq!(claim.text, "다시 인사한다");
    assert_eq!(claim.rows[0].start, 2.);
    let seek = claim.seek.as_ref().unwrap();
    assert_eq!((seek.version, seek.start), (None, 2.));

    // A failed rerun after an edit keeps the stale result readable.
    f.transcribe("別の話");
    f.manual(true, &Cancel::default())
        .finish(&f.library, Err(Failure::Model), &f.sound);
    let stale = view();
    assert!(stale.stale);
    assert_eq!(first(&stale).text, claim.text);
    assert_eq!(first(&stale).rows[0].text, "またね");
    f.transcribe("");
    assert!(!view().playable);
    assert_eq!(first(&view()).rows[0].start, 2.);
}

#[test]
fn watch_uses_excerpt_seconds_and_keeps_the_quote_when_the_sound_is_gone() {
    use fermata_core::archive::{DefectKind, Span};

    let f = Fixture::new();
    f.publish();
    let view = || crate::language::commands::view(&f.library, f.item).unwrap();
    let (version, path) = {
        let mut archive = lock(&f.library.archive);
        let mut excerpt = archive
            .stage_media(MediaKind::Audio, Origin::Excerpt)
            .unwrap();
        tone(excerpt.path());
        excerpt.set_defect(DefectKind::Silence);
        excerpt.set_map(vec![Span {
            at: 0.25,
            broadcast: 2.,
            length: 2.,
            estimated: false,
        }]);
        let _ = archive
            .update_item(
                f.item,
                Some(&excerpt),
                &[],
                &mut lock(&f.library.workspace),
                |item| {
                    item.live = Some(Live::Settled);
                    assert!(item.set_map(
                        f.sound[0].version,
                        vec![Span {
                            at: 0.,
                            broadcast: 0.,
                            length: 5.,
                            estimated: false,
                        }]
                    ));
                },
            )
            .unwrap();
        let folder = &archive.catalog().items[&f.item].folder;
        (
            excerpt.version().id,
            archive
                .root()
                .join(folder)
                .join(excerpt.version().file_name()),
        )
    };
    let available = view();
    let claim = first(&available);
    let seek = claim.seek.as_ref().unwrap();
    assert_eq!(claim.rows[0].start, 2.);
    // The bar plays the excerpt's sound at 0.25 seconds into it, under the representative.
    assert_eq!((seek.version, seek.start), (None, 2.));
    assert_ne!(version, f.sound[0].version);
    std::fs::remove_file(path).unwrap();
    let missing = view();
    assert!(first(&missing).seek.is_none());
    assert_eq!(first(&missing).rows[0].text, claim.rows[0].text);
}

#[test]
fn stale_results_in_a_fresh_workspace_never_queue() {
    let f = Fixture::new();
    f.publish();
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
        let channel = Channel::new("private-channel", vec![]);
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
