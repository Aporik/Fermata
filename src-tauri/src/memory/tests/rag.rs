//! Answers from what a search found.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use fermata_core::import::Cancel;
use fermata_core::language::{Error, Model, Request};
use fermata_core::memory::rag::RagBullet;
use serde_json::{Value, json};

use super::super::rag::{
    Job, MemoryRagCitation, MemoryRagOutcome, RagEngine, RagRuns, SummaryRagEngine, summarize,
};
use super::*;
use crate::language::api::ApiProblem;
use crate::language::choice::tests::{installed, through_api};
use crate::language::choice::{Halt, ModelChoice, SummaryTier};
use crate::language::pc::Gpu;

/// No model suits.
pub(super) struct Nobody;

impl RagEngine for Nobody {
    fn tier(&self) -> Option<SummaryTier> {
        None
    }

    fn run(&self, _: &SummaryTier, _: &Cancel, _: &mut Job<'_>) -> Result<Vec<RagBullet>, Halt> {
        panic!("no model was to be loaded");
    }
}

const LOCAL: SummaryTier = SummaryTier::Local {
    id: "model",
    memory: 1,
};

struct Fake {
    tier: SummaryTier,
    reply: Result<Value, Error>,
    /// How many of the next runs last until they are cancelled.
    held: AtomicU32,
    loads: AtomicU32,
    /// The prompts it got.
    asked: Mutex<Vec<String>>,
}

impl Fake {
    fn new(tier: SummaryTier, reply: Result<Value, Error>) -> Self {
        Self {
            tier,
            reply,
            held: AtomicU32::new(0),
            loads: AtomicU32::new(0),
            asked: Mutex::default(),
        }
    }

    fn wait_for_load(&self) {
        let start = Instant::now();
        while self.loads.load(Ordering::Relaxed) == 0 {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }
}

struct Loaded<'a>(&'a Fake);

impl Model for Loaded<'_> {
    fn tokens(&mut self, _: &str) -> Result<usize, Error> {
        Ok(1)
    }

    fn generate(&mut self, request: &Request<'_>) -> Result<Value, Error> {
        lock(&self.0.asked).push(request.prompt.into());
        self.0.reply.clone()
    }
}

impl RagEngine for Fake {
    fn tier(&self) -> Option<SummaryTier> {
        Some(self.tier.clone())
    }

    fn run(
        &self,
        tier: &SummaryTier,
        cancel: &Cancel,
        job: &mut Job<'_>,
    ) -> Result<Vec<RagBullet>, Halt> {
        assert_eq!(*tier, self.tier);
        let held = (self.held)
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok();
        self.loads.fetch_add(1, Ordering::Relaxed);
        let start = Instant::now();
        while held && !cancel.is_cancelled() {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::park_timeout(Duration::from_millis(5));
        }
        job(&mut Loaded(self)).map_err(|error| Halt::of(tier, error))
    }
}

fn cites(cites: &[u8]) -> Value {
    json!({
        "has_evidence": true,
        "bullets": [{ "claim": "수족관에 갔다", "cites": cites }],
    })
}

/// A summary that got done.
struct Told {
    bullets: Vec<RagBullet>,
    citations: Vec<MemoryRagCitation>,
    estimated: bool,
}

fn told(outcome: MemoryRagOutcome) -> Told {
    match outcome {
        MemoryRagOutcome::Done {
            bullets,
            citations,
            estimated,
        } => Told {
            bullets,
            citations,
            estimated,
        },
        other => panic!("{other:?}"),
    }
}

/// Keeps the embedder's folder until the end, without a model in it.
fn embedder() -> (tempfile::TempDir, Embedder) {
    let dir = tempfile::tempdir().unwrap();
    let embedder = Embedder::new(dir.path());
    (dir, embedder)
}

impl Fixture {
    fn ask(&self, engine: &dyn RagEngine, runs: &RagRuns, query: &str) -> MemoryRagOutcome {
        self.ask_with(engine, &runs.start(self.channel), query)
            .unwrap()
    }

    fn ask_with(
        &self,
        engine: &dyn RagEngine,
        cancel: &Cancel,
        query: &str,
    ) -> Result<MemoryRagOutcome, String> {
        let (_dir, embedder) = embedder();
        self.ask_through(&embedder, engine, cancel, query)
    }

    fn ask_through(
        &self,
        embedder: &Embedder,
        engine: &dyn RagEngine,
        cancel: &Cancel,
        query: &str,
    ) -> Result<MemoryRagOutcome, String> {
        let question = Question {
            channel: self.channel,
            query,
            filter: &SearchFilter::default(),
            today: utc(),
        };
        summarize(&self.library, embedder, engine, cancel, &question)
    }

    /// A broadcast of a day in January 2026.
    fn broadcast(&self, day: i8, title: &str, text: &str) -> ItemId {
        let mut item = Item::new(title, Some(SourceId::youtube(format!("video{day}"))));
        item.keep_started(format!("2026-01-{day:02}T12:00:00Z").parse().unwrap());
        let mut edits = TranscriptEdits::new(item.id());
        let span = TranscriptSpan::new(1.0, 2.0, None);
        edits.segments.push(EditSegment::new(span, text));
        let mut archive = lock(&self.library.archive);
        let mut workspace = lock(&self.library.workspace);
        let _: archive::Saved = archive
            .create_item(self.channel, &item, None, &[], &mut workspace)
            .unwrap();
        let _: archive::Saved = archive
            .save_transcript_edits(&mut edits, Timestamp::now(), &mut workspace)
            .unwrap();
        item.id()
    }
}

#[test]
fn the_overview_tells_whether_a_search_can_be_summed_up() {
    const GB: u64 = 1_000_000_000;
    let f = fixture();
    let (_dir, embedder) = embedder();
    let mut tools = tools(&f.library, embedder);
    let mut told = |(_dir, summary): (tempfile::TempDir, ModelChoice)| {
        tools.rag = Arc::new(SummaryRagEngine {
            summary: Arc::new(summary),
        });
        let work = Work::of(&MemoryIndexer::default(), &tools, f.channel);
        let overview = view::overview(&f.library, f.channel, utc(), work).unwrap();
        tools.rag = Arc::new(Nobody);
        overview.can_summarize
    };
    let own = |own| Some(Gpu::Vulkan { own });
    let large = "gemma-4-12B-it-qat-q4_0";
    assert!(!told(installed("gemma-4-E2B-it-qat-q4_0", None)));
    assert!(!told(installed("gemma-4-E4B-it-qat-q4_0", None)));
    assert!(!told(installed(large, Some(Gpu::None))));
    assert!(told(installed(large, own(12 * GB))));
    assert!(told(through_api("{}")));
}

#[test]
fn nothing_is_answered_without_a_model_that_suits() {
    let f = fixture();
    f.sync(&no_korean);
    let asked = f.ask(&Nobody, &RagRuns::default(), "水族館");
    assert_eq!(asked, MemoryRagOutcome::Unavailable);
}

#[test]
fn an_answer_cites_distinct_hits_without_lyrics_and_with_read_chat_marked() {
    let chat = [say("水族館に行きました？", 2_000)];
    let f = fixture_with(&chat, "1:00 Sora / Kumo\n6:30 Ame / Kumo");
    f.transcribe(&[
        (10.0, 14.0, "皆さん水族館に行きました"),
        (30.0, 34.0, "楽しかった"),
        (62.0, 66.0, "水族館ラララ"),
        (302.0, 306.0, "水族館のグッズの告知です"),
        (308.0, 312.0, "買ってください"),
        // The silence before it starts another chunk.
        (330.0, 334.0, "水族館はまた行きたい"),
        (400.0, 404.0, "ラララ"),
    ]);
    let _ = crate::chat::opened(&f.library, f.item).unwrap();
    let other = f.broadcast(5, "朝", "水族館");
    f.sync(&no_korean);
    let (_dir, embedder) = embedder();
    let hits = f.search(&embedder, "水族館", &SearchFilter::default()).hits;
    let mut starts: Vec<_> = (hits.iter().map(|one| one.hit.line.start_s))
        .filter(|at| *at > 300.0)
        .collect();
    starts.sort_by(f64::total_cmp);
    assert!(
        starts.len() == 2 && starts[1] - starts[0] <= 30.0,
        "{starts:?}"
    );

    let fake = Fake::new(LOCAL, Ok(cites(&[1, 3, 9])));
    let answer = told(f.ask(&fake, &RagRuns::default(), "水族館"));
    assert!(answer.estimated);
    assert_eq!(answer.bullets[0].cites, [1, 3]);
    let numbers: Vec<_> = answer.citations.iter().map(|one| one.n).collect();
    assert_eq!(numbers, [1, 2, 3]);
    let mut items: Vec<_> = answer.citations.iter().map(|one| one.item).collect();
    items.sort_unstable();
    let mut both = [f.item, f.item, other];
    both.sort_unstable();
    assert_eq!(items, both);

    let prompts = lock(&fake.asked);
    assert!(!prompts[0].contains("ラララ"));
    let read = "[시청자 채팅 원문: 「水族館に行きました？」] 皆さん水族館に行きました\n楽しかった";
    assert!(prompts[0].contains(read));
    // Each number heads the talk that its citation quotes.
    let (_, blocks) = prompts[0].split_once("[발췌]\n").unwrap();
    let blocks: Vec<_> = blocks.split("\n\n").collect();
    assert_eq!(blocks.len(), 3);
    for (block, one) in blocks.iter().zip(&answer.citations) {
        assert!(block.starts_with(&format!("[{}] ", one.n)) && block.contains(&one.quote));
    }
}

#[test]
fn a_passage_tells_its_day_its_kind_of_broadcast_and_the_song_before_it() {
    let f = fixture();
    f.broadcast(5, "歌枠", "告知");
    f.broadcast(6, "Minecraft 雑談", "告知");
    let together = f.broadcast(7, "雑談", "告知");
    f.broadcast(8, "雑談", "告知");
    f.broadcast(9, "朝", "告知");
    f.sync(&no_korean);
    f.sql(&format!(
        "INSERT INTO marks (item, collaboration) VALUES ('{together}', 1)"
    ));
    let fake = Fake::new(LOCAL, Ok(cites(&[1])));
    let answer = told(f.ask(&fake, &RagRuns::default(), "告知"));
    assert_eq!(answer.citations.len(), 6);
    let prompts = lock(&fake.asked);
    for head in [
        "(2026-01-05 · 노래방)",
        "(2026-01-06 · 게임)",
        "(2026-01-07 · 콜라보)",
        "(2026-01-08 · 잡담)",
        "(2026-01-09 · 방송)",
        "(2026-03-02 · 방송 · 「Sora」 부른 뒤)",
    ] {
        assert!(prompts[0].contains(head), "{head}");
    }
}

#[test]
fn at_most_eight_passages_are_shown() {
    let f = fixture();
    for day in 1..=10 {
        f.broadcast(day, "朝", "遊園地");
    }
    f.sync(&no_korean);
    let fake = Fake::new(LOCAL, Ok(cites(&[8])));
    let answer = told(f.ask(&fake, &RagRuns::default(), "遊園地"));
    let numbers: Vec<_> = answer.citations.iter().map(|one| one.n).collect();
    assert_eq!(numbers, (1..=8).collect::<Vec<_>>());
    assert_eq!(answer.bullets[0].cites, [8]);
}

#[test]
fn a_service_answers_through_the_real_connection() {
    let f = fixture();
    f.sync(&no_korean);
    let reply = r#"{"has_evidence":true,"bullets":[{"claim":"수족관","cites":[1]}]}"#;
    let (_dir, summary) = through_api(reply);
    let engine = SummaryRagEngine {
        summary: Arc::new(summary),
    };
    let mut answer = None;
    let events = crate::diagnostics::capture(|| {
        answer = Some(told(f.ask(&engine, &RagRuns::default(), "水族館")));
    });
    let answer = answer.unwrap();
    assert!(!answer.estimated);
    assert_eq!(answer.bullets[0].claim, "수족관");
    let cited = &answer.citations[0];
    assert_eq!((cited.item, cited.start_s), (f.item, 10.0));
    assert_eq!(cited.quote, "皆さん水族館に行きました");
    assert_eq!(cited.info.representative_version, Some(f.version));
    let sent = serde_json::to_value(&events).unwrap();
    assert_eq!(sent.as_array().unwrap().len(), 1);
    assert_eq!(
        (&sent[0]["requests"], &sent[0]["outcome"]),
        (&json!(1), &json!("done"))
    );
}

#[test]
fn an_unanswerable_question_gets_an_abstention() {
    let f = fixture();
    f.sync(&no_korean);
    let runs = RagRuns::default();
    let abstains = json!({ "has_evidence": false, "bullets": [] });
    let fake = Fake::new(LOCAL, Ok(abstains));
    assert!(told(f.ask(&fake, &runs, "水族館")).bullets.is_empty());
    assert_eq!(fake.loads.load(Ordering::Relaxed), 1);

    // Without a hit, no model is loaded to say so.
    let answer = told(f.ask(&fake, &runs, "宇宙旅行"));
    assert!(answer.bullets.is_empty() && answer.citations.is_empty());
    assert_eq!(fake.loads.load(Ordering::Relaxed), 1);
}

#[test]
fn a_newer_question_or_the_person_ends_a_run() {
    let f = fixture();
    f.sync(&no_korean);
    let runs = RagRuns::default();
    for superseded in [true, false] {
        let fake = Fake::new(LOCAL, Ok(cites(&[1])));
        fake.held.store(1, Ordering::Relaxed);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| f.ask(&fake, &runs, "水族館"));
            fake.wait_for_load();
            // Another channel's run is another matter.
            runs.cancel(Channel::new("Other", vec![]).id());
            assert!(!first.is_finished());
            if superseded {
                assert_eq!(told(f.ask(&fake, &runs, "告知")).bullets.len(), 1);
            } else {
                runs.cancel(f.channel);
            }
            assert_eq!(first.join().unwrap(), MemoryRagOutcome::Cancelled);
        });
        assert_eq!(told(f.ask(&fake, &runs, "水族館")).bullets.len(), 1);
    }
}

#[test]
fn a_run_that_is_cancelled_before_it_begins_loads_nothing() {
    let f = fixture();
    f.sync(&no_korean);
    let runs = RagRuns::default();
    let fake = Fake::new(LOCAL, Ok(cites(&[1])));
    let waiting = runs.start(f.channel);
    runs.cancel(f.channel);
    assert_eq!(
        f.ask_with(&fake, &waiting, "水族館"),
        Ok(MemoryRagOutcome::Cancelled)
    );
    assert_eq!(fake.loads.load(Ordering::Relaxed), 0);
}

#[test]
fn a_run_leaves_the_search_of_the_page_alone_and_its_cancel_ends_the_wait_for_meaning() {
    let f = fixture();
    let (_kept, working) = embedder::tests::working();
    let tools = tools(&f.library, working);
    let indexer = Arc::new(MemoryIndexer::default());
    indexer.start(&tools, f.channel, Effort::Full);
    assert_eq!(settled(&indexer, f.channel).done, 1);

    let (_busy_kept, busy) = embedder::tests::busy();
    let page = busy.next_search();
    let fake = Fake::new(LOCAL, Ok(cites(&[1])));
    let cancel = Cancel::default();
    std::thread::scope(|scope| {
        let run = scope.spawn(|| f.ask_through(&busy, &fake, &cancel, "水族館"));
        embedder::tests::wait_for_query(&busy);
        let start = Instant::now();
        cancel.cancel();
        assert_eq!(run.join().unwrap(), Ok(MemoryRagOutcome::Cancelled));
        // The documents would hold it for 2.5 seconds.
        assert!(start.elapsed() < Duration::from_secs(2));
    });
    assert!(!page.is_cancelled());
    assert_eq!(fake.loads.load(Ordering::Relaxed), 0);
}

#[test]
fn a_model_that_was_switched_meanwhile_answers_nothing() {
    let (_dir, choice) = through_api("{}");
    for tier in [
        LOCAL,
        SummaryTier::Api {
            model: "other".into(),
        },
    ] {
        let ran = choice.run(
            &tier,
            256,
            &Cancel::default(),
            |_, _| -> Result<(), Error> { panic!("another model was asked") },
        );
        assert!(matches!(ran, Err(Halt::Switched)), "{ran:?}");
    }
}

#[test]
fn a_full_gpu_a_service_and_other_failures_are_told_apart() {
    let f = fixture();
    f.sync(&no_korean);
    let ask = |tier: SummaryTier, error| {
        let fake = Fake::new(tier, Err(error));
        let told = f.ask_with(&fake, &Cancel::default(), "水族館");
        assert_eq!(fake.loads.load(Ordering::Relaxed), 1);
        told
    };
    let api = || SummaryTier::Api { model: "m".into() };
    let problem = |problem| Ok(MemoryRagOutcome::ApiError { problem });
    assert_eq!(
        ask(LOCAL, Error::Unavailable),
        Ok(MemoryRagOutcome::LowVram)
    );
    assert_eq!(
        ask(LOCAL, Error::Cancelled),
        Ok(MemoryRagOutcome::Cancelled)
    );
    assert_eq!(
        ask(LOCAL, Error::Backend),
        Err("the summary model failed: Backend".into())
    );
    assert_eq!(
        ask(api(), Error::Cancelled),
        Ok(MemoryRagOutcome::Cancelled)
    );
    assert_eq!(ask(api(), Error::KeyRefused), problem(ApiProblem::Key));
    assert_eq!(
        ask(api(), Error::Unavailable),
        problem(ApiProblem::Unusable)
    );
}
