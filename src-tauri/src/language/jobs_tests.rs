use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::*;
use crate::language::api::Api;
use crate::language::api::tests::{Answer as Reply, Server as Fake, refuses, said};
use crate::language::catalog::SUMMARY;
use crate::language::tests::Fixture as Server;
use fermata_core::MediaKind;
use fermata_core::archive::{
    Archive, Channel, GeneratedTranscript, Item, Live, Origin, Segment, SpeechModel, TranscriptSpan,
};
use jiff::Timestamp;
use serde_json::Value;

pub(in crate::language) fn tone(path: &std::path::Path, seconds: u32) {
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
                &format!("sine=duration={seconds}:sample_rate=8000"),
                "-f",
                "matroska"
            ])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

pub(in crate::language) struct Fixture {
    pub library: Library,
    pub item: ItemId,
    sound: [Audio; 1],
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self::with_sound(5);
        fixture.transcribe("private-source");
        fixture
    }

    /// An item without a transcript.
    pub fn with_sound(seconds: u32) -> Self {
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
            tone(media.path(), seconds);
            let _ = archive
                .create_item(channel.id(), &item, Some(&media), &[], &mut workspace)
                .unwrap();
            media.version().id
        };
        Self {
            library,
            item: item.id(),
            sound: [Audio {
                version,
                length: seconds.into(),
            }],
            _dir: dir,
        }
    }

    fn transcribe(&self, text: &str) {
        self.segments(&[(2., 4., text)]);
    }

    pub fn segments(&self, rows: &[(f64, f64, &str)]) {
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
        let request = next(&self.library, false, || true).unwrap();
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
                    let opened = crate::language::models::Opened {
                        gguf: server.model.clone(),
                        id: "test",
                        version: 1,
                        sha256: &"a".repeat(64).leak()[..],
                        _hold: None,
                    };
                    Ok(Engine::Local {
                        opened,
                        runtime: server.runtime.clone(),
                    })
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
            summary::Model::Local {
                id: "test".into(),
                version: 1,
                sha256: "a".repeat(64),
            },
            3,
            summary::Decoding::default(),
            summary::Runtime::Local {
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
        assert!(next(&f.library, false, || true).is_none());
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
        assert_eq!(
            record.runtime,
            summary::Runtime::Local {
                tag: crate::language::tag(),
                device
            },
            "{scenario}"
        );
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
    assert!(next(library, false, || true).is_none());
    f.manual(true, &stop)
        .finish(library, Err(Failure::Model.into()), &f.sound);
    assert!(next(library, false, || true).is_none());
    assert_eq!(f.read().record, kept);
    let run = f.manual(true, &stop);
    stop.cancel();
    run.finish(library, Ok((replacement, f.snapshot())), &f.sound);
    assert_eq!(f.read().record, kept);
    assert!(
        next(library, false, || true).is_none(),
        "running is not queued"
    );
    lock(&library.workspace).resume_summaries(false).unwrap();
    let pending = next(library, false, || true).unwrap();
    assert!(pending.manual && pending.regenerate);
    assert!(Run::claim(library, pending, &Cancel::default()).is_some());
}

/// Accepts anything and answers each pass with the text a run would keep.
fn writes(body: &Value) -> Reply {
    let schema = &body["response_format"]["json_schema"]["schema"]["properties"];
    said(if schema.get("overview").is_some() {
        r#"{"overview":["private-가","private-나"],"topics":[{"label":"private-주제","segments":[1]}]}"#
    } else {
        r#"{"sentences":[{"first":1,"last":1,"text":"private-문장"}],"keywords":["private-제목"]}"#
    })
}

/// A connection that passed its check, then meets `answer`.
struct Service {
    api: Api,
    server: Fake,
    turned: Arc<AtomicBool>,
    _dir: tempfile::TempDir,
}

impl Service {
    fn new(answer: impl Fn(&Value) -> Reply + Send + Sync + 'static) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let turned = Arc::new(AtomicBool::new(false));
        let shared = turned.clone();
        let server = Fake::chat(&["private-model"], move |body| {
            if shared.load(Relaxed) {
                answer(body)
            } else {
                writes(body)
            }
        });
        let api = Api::load(dir.path().join("api"));
        let checked = api.check(
            &SUMMARY,
            &server.root,
            Some("private-key"),
            "",
            &summaries::probe(),
        );
        assert!(api.keep(checked.result.ok().unwrap()).unwrap());
        turned.store(true, Relaxed);
        Self {
            api,
            server,
            turned,
            _dir: dir,
        }
    }

    fn open(&self, cancel: &Cancel) -> Result<Engine, Stopped> {
        assert!(self.turned.load(Relaxed));
        (self.api.open(&SUMMARY, cancel))
            .map(Engine::Api)
            .map_err(Stopped::by_api)
    }

    /// Runs `during` once the service holds a request of the run.
    fn run(&self, f: &Fixture, run: Run, during: impl FnOnce() + Send) -> Vec<Event> {
        let before = self.server.seen().len();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while self.server.seen().len() == before {
                    std::thread::yield_now();
                }
                during();
            });
            crate::diagnostics::capture(|| {
                run.execute(&f.library, |cancel| self.open(cancel), || true);
            })
        })
    }
}

#[test]
fn a_run_through_an_api_saves_what_wrote_it_and_logs_no_content() {
    let f = Fixture::new();
    let service = Service::new(writes);
    let run = f.manual(false, &Cancel::default());
    let events = service.run(&f, run, || {});
    assert_eq!(f.stage(), SummaryStage::Done { sentences: 1 });
    let [Event::LanguageApi(api), Event::Summary(event)] = &events[..] else {
        panic!("no other runtime starts: {events:?}")
    };
    assert_eq!(
        (api.check, api.requests, &api.outcome),
        (false, 2, &RuntimeOutcome::Done)
    );
    assert_eq!((event.segments, event.accepted, event.rejected), (1, 1, 0));
    assert_eq!(event.model_version, None);
    // It leaves the PC to a capture like a local run.
    assert!(event.paused_ms > 0);
    let log = serde_json::to_string(&events).unwrap();
    assert!(!log.contains("private-") && !log.contains("127.0.0.1"));

    let record = f.read().record;
    assert_eq!(
        record.model,
        summary::Model::Api {
            id: "private-model".into()
        }
    );
    let service_name = summary::Runtime::Api {
        service: "127.0.0.1".into(),
    };
    assert_eq!(record.runtime, service_name);
    assert_eq!(record.prompt, summaries::PROMPT_VERSION);
    assert_eq!(record.segments[0].heading, "private-제목");
    let cited = &record.segments[0].sentences[0].evidence.rows[0];
    assert_eq!(cited.text, "private-source");
    // Plain messages, without the local model's turn markers.
    for seen in service.server.seen() {
        assert!(!seen.body.to_string().contains("turn|"));
    }

    // A fresh Workspace reads it without the connection.
    drop(service);
    let mut fresh = Workspace::open(f._dir.path().join("fresh.db")).unwrap();
    lock(&f.library.archive).reindex(&mut fresh).unwrap();
    *lock(&f.library.workspace) = fresh;
    let view = crate::language::commands::view(&f.library, f.item).unwrap();
    assert!(!view.stale && first(&view).text == "private-문장");
}

#[test]
fn a_segment_the_service_cannot_write_is_counted_and_left_out() {
    let f = Fixture::with_sound(400);
    let other = "말".repeat(40);
    f.segments(&[
        (2., 4., &"話".repeat(40)),
        (250., 252., &other),
        (390., 392., "おわり"),
    ]);
    let service = Service::new(move |body| {
        if body["messages"].to_string().contains(&other) {
            said(r#"{"sentences":[],"keywords":[]}"#)
        } else {
            writes(body)
        }
    });
    let run = f.manual(false, &Cancel::default());
    let events = service.run(&f, run, || {});
    let Some(Event::Summary(event)) = events.last() else {
        panic!("missing summary event")
    };
    assert_eq!((event.segments, event.omitted, event.rejected), (1, 1, 2));
    assert_eq!(event.outcome, Outcome::Done);
    let segments = f.read().record.segments;
    let bounds: Vec<_> = segments.iter().map(|s| (s.start, s.end)).collect();
    assert_eq!(bounds, [(2., 4.)]);
}

#[test]
fn a_failed_run_through_an_api_says_what_to_fix_and_uses_nothing_else() {
    let refused: fn(&Value) -> Reply = |_| refuses(401, "private-key is wrong");
    let wrong: fn(&Value) -> Reply =
        |_| said(r#"{"sentences":[{"first":1,"last":99,"text":"private"}],"keywords":["말"]}"#);
    for (answer, problem, rejected) in [
        (refused, ApiProblem::Key, 0),
        (wrong, ApiProblem::Unusable, 2),
    ] {
        let f = Fixture::new();
        let service = Service::new(answer);
        let run = f.manual(false, &Cancel::default());
        let events = service.run(&f, run, || {});
        assert_eq!(
            f.stage(),
            SummaryStage::Failed {
                failure: Failure::Model,
                problem: Some(problem)
            }
        );
        let [Event::LanguageApi(_), Event::Summary(event)] = &events[..] else {
            panic!("no other runtime starts: {events:?}")
        };
        assert_eq!(event.rejected, rejected);
        assert!(!serde_json::to_string(&events).unwrap().contains("private"));
        assert!(next(&f.library, false, || true).is_none());
        let saved = lock(&f.library.archive)
            .read_summary(f.item, &f.sound)
            .unwrap();
        assert!(saved.is_none());
    }
}

#[test]
fn cancel_and_quit_end_a_request_to_a_service_and_only_quit_resumes() {
    let f = Fixture::new();
    f.publish();
    let kept = f.read().record;
    let service = Service::new(|_| None);
    let library = &f.library;
    let started = Instant::now();
    let run = f.manual(true, &Cancel::default());
    service.run(&f, run, || {
        lock(&library.summaries)
            .cancel(&mut lock(&library.workspace), f.item)
            .unwrap();
    });
    assert_eq!(f.stage(), SummaryStage::Cancelled);
    assert!(next(library, false, || true).is_none());
    let quit = Cancel::default();
    let run = f.manual(true, &quit);
    service.run(&f, run, || quit.cancel());
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "neither waits for the service"
    );
    lock(&library.workspace).resume_summaries(false).unwrap();
    assert!(next(library, false, || true).is_some());
    assert_eq!(f.read().record, kept);
}

#[test]
fn an_answer_about_an_older_transcript_is_not_saved() {
    let f = Fixture::new();
    let edited = Arc::new(AtomicBool::new(false));
    let shared = edited.clone();
    let service = Service::new(move |body| {
        while !shared.load(Relaxed) {
            std::thread::yield_now();
        }
        writes(body)
    });
    let run = f.manual(false, &Cancel::default());
    service.run(&f, run, || {
        f.transcribe("別の話");
        edited.store(true, Relaxed);
    });
    // Nothing about the service needs fixing.
    assert_eq!(
        f.stage(),
        SummaryStage::Failed {
            failure: Failure::Storage,
            problem: None
        }
    );
    let saved = lock(&f.library.archive)
        .read_summary(f.item, &f.sound)
        .unwrap();
    assert!(saved.is_none());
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
    let version = f.sound[0].version;
    (lock(&f.library.probed).get_mut(&version).unwrap())
        .facts
        .seekable = false;
    assert!(view().playable && first(&view()).seek.is_none());
    lock(&f.library.probed).clear();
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
        .finish(&f.library, Err(Failure::Model.into()), &f.sound);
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
        tone(excerpt.path(), 5);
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
    assert!(next(&f.library, false, || panic!("nothing to summarize")).is_none());
    f.transcribe("speech");
    f.due();
    assert!(next(&f.library, false, || true).is_some());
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
    assert!(next(library, false, || panic!("not due yet")).is_none());
    live(Live::Settled);
    assert!(next(library, false, || false).is_none());
    let request = next(library, false, || true).unwrap();
    assert!(!request.manual && !request.regenerate);
    lock(&library.workspace)
        .set_automatic_summary(false)
        .unwrap();
    assert!(Run::claim(library, request, &Cancel::default()).is_none());
    lock(&library.workspace)
        .set_automatic_summary(true)
        .unwrap();
    assert!(next(library, false, || true).is_none());
    f.due();
    let request = next(library, false, || true).unwrap();
    let stop = Cancel::default();
    let run = Run::claim(library, request, &stop).unwrap();
    stop.cancel();
    run.finish(library, Err(Failure::Model.into()), &[]);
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
        tone(media.path(), 5);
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
    assert!(next(library, false, || false).is_none());
    let request = next(library, false, || true).unwrap();
    assert!(request.manual && !request.regenerate);
    assert_eq!(request.item, saved.id());
}

#[test]
fn a_local_file_path_never_reaches_the_record() {
    for (model, kept) in [
        ("org/model", "org/model"),
        ("org/team/model:free", "org/team/model:free"),
        ("gemma-4-E4B", "gemma-4-E4B"),
        ("C:/Users/person/m.gguf", "m.gguf"),
        ("d:\\models\\person\\m", "m"),
        ("\\\\nas\\person\\m.gguf", "m.gguf"),
        ("/home/person/models/m/", "m"),
        ("~/models/m", "m"),
        ("person/models/m.GGUF", "m.GGUF"),
        ("/", "model"),
    ] {
        assert_eq!(recorded(model), kept);
    }
}
