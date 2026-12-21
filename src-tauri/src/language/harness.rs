//! Runs both summary passes on every summarizable item of a disposable Archive copy with the
//! real runtime and model:
//!
//! ```text
//! FERMATA_SUMMARY_ARCHIVE=<Archive copy> FERMATA_SUMMARY_MODEL=<model.gguf> \
//!   FERMATA_SUMMARY_OUT=<folder outside the repo> \
//!   node tools/dev/run.mjs cargo test -p fermata language::harness -- --ignored --nocapture
//! ```
//!
//! Set `FERMATA_SUMMARY_DEVICE=cpu` to skip Vulkan. Set `FERMATA_SUMMARY_WORKSPACES` to a folder
//! holding a copy of the Archive's Workspace, `<archive-id>.sqlite`, to bound talk by its R6 songs
//! as the app does. Without it the run uses a fresh Workspace. Opening the copies takes their
//! locks and may tidy them, so never point it at an Archive or Workspace in use. It prints counts
//! and timings only. The files under `FERMATA_SUMMARY_OUT` hold transcript and generated text, so
//! keep them out of commits, issues and logs.
//!
//! `summarize_through_a_server` runs the app's own jobs through an API instead, on an invented
//! broadcast and, with `FERMATA_SUMMARY_ARCHIVE`, on the copy. Point `FERMATA_SUMMARY_API` at a
//! server on this PC, such as `llama-server`, and never at a service while the copy holds a real
//! broadcast. `FERMATA_SUMMARY_KEY` holds its key.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fermata_core::archive::{Archive, ItemId, summary};
use fermata_core::import::Cancel;
use fermata_core::language::{Gemma, Model, Request};
use fermata_core::music::On;
use fermata_core::summaries::{self, Broadcast, Progress, Rejections};
use serde_json::{Value, json};

use super::api::Api;
use super::catalog::SUMMARY;
use super::choice::{Engine, Stopped};
use super::jobs::tests::Fixture;
use super::jobs::{Run, audio, names, next};
use super::{Device, Result, Runtime, Session};
use crate::media::{Library, lock};
use crate::music::setlists;

fn path(variable: &str) -> PathBuf {
    let path = std::env::var_os(variable).unwrap_or_else(|| panic!("set {variable}"));
    std::path::absolute(path).unwrap()
}

/// Time spent in each pass's requests.
struct Timed<'a, M> {
    model: &'a mut M,
    talk: (usize, Duration),
    overview: (usize, Duration),
    /// The last two requests and replies, kept for a failure.
    last: Vec<Value>,
}

impl<M: Model> Model for Timed<'_, M> {
    fn tokens(&mut self, prompt: &str) -> Result<usize> {
        self.model.tokens(prompt)
    }

    fn generate(&mut self, request: &Request<'_>) -> Result<Value> {
        let start = Instant::now();
        let reply = self.model.generate(request);
        let pass = if request.json_schema["properties"]["overview"].is_null() {
            &mut self.talk
        } else {
            &mut self.overview
        };
        pass.0 += 1;
        pass.1 += start.elapsed();
        let seen = reply.as_ref().map_or(Value::Null, Clone::clone);
        self.last
            .push(json!({"prompt": request.prompt, "reply": seen}));
        if self.last.len() > 2 {
            self.last.remove(0);
        }
        reply
    }
}

#[test]
#[ignore = "needs a disposable Archive copy and the local model"]
fn summarize_a_disposable_archive() {
    let archive = Archive::open(path("FERMATA_SUMMARY_ARCHIVE")).unwrap();
    let model = path("FERMATA_SUMMARY_MODEL");
    let out = path("FERMATA_SUMMARY_OUT");
    std::fs::create_dir_all(&out).unwrap();
    let fresh = tempfile::tempdir().unwrap();
    let workspaces = std::env::var_os("FERMATA_SUMMARY_WORKSPACES")
        .map_or_else(|| fresh.path().to_owned(), PathBuf::from);
    let library = Library::new(archive, &workspaces).unwrap();
    let runtime = Runtime::bundled().unwrap();
    let cancel = Cancel::default();
    let device = match std::env::var("FERMATA_SUMMARY_DEVICE").as_deref() {
        Ok("cpu") => Device::Cpu,
        _ => runtime.device(&cancel).unwrap(),
    };
    let start = Instant::now();
    let server = (runtime.start(&model, summaries::CONTEXT_TOKENS, &cancel, device)).unwrap();
    let mut session = Session {
        server,
        context: summaries::CONTEXT_TOKENS,
    };
    session.verify().unwrap();
    println!(
        "prompt v{}, {device:?} loaded in {:.0?}",
        summaries::PROMPT_VERSION,
        start.elapsed()
    );
    let items: Vec<_> = (lock(&library.archive).catalog().items.keys().copied()).collect();
    for (number, id) in items.into_iter().enumerate() {
        let audio = audio(&library, id, &cancel);
        let played = setlists::played(&library, id, On::Item, None).unwrap();
        let (snapshot, title, channel) = {
            let archive = lock(&library.archive);
            let tracks = played
                .talk_tracks(&archive, &lock(&library.workspace), &library.songs)
                .unwrap();
            let (title, channel) = names(&archive, id).unwrap();
            let snapshot = archive.summary_snapshot(id, &audio, &tracks).unwrap();
            (snapshot, title, channel)
        };
        let Some(snapshot) = snapshot else {
            continue;
        };
        let hours = (audio.iter())
            .find(|a| a.version == snapshot.input)
            .map_or(0.0, |a| a.length / 3600.0);
        let rows: usize = snapshot.passages.iter().map(|p| p.rows.len()).sum();
        let mut timed = Timed {
            model: &mut session,
            talk: (0, Duration::ZERO),
            overview: (0, Duration::ZERO),
            last: Vec::new(),
        };
        let mut rejections = Rejections::default();
        let (mut duplicates, mut near, mut filler, mut omitted) = (0, 0, 0, 0);
        let broadcast = Broadcast {
            title: &title,
            channel: &channel,
        };
        let began = Instant::now();
        let result = summaries::generate(
            &snapshot,
            broadcast,
            &summaries::DECODING,
            &mut Gemma(&mut timed),
            |progress| match progress {
                Progress::Rejected(r) => rejections += r,
                Progress::Segment {
                    duplicates: d,
                    near_duplicates: n,
                    filler: f,
                    ..
                } => {
                    duplicates += d;
                    near += n;
                    filler += f;
                }
                Progress::Omitted => omitted += 1,
                _ => {}
            },
        );
        let elapsed = began.elapsed();
        println!(
            "item {number}: {:.2} media hours, {} passages, {rows} rows, {:.0?} in total, \
             {:.0?} per media hour",
            hours,
            snapshot.passages.len(),
            elapsed,
            elapsed.div_f64(hours.max(f64::EPSILON)),
        );
        println!(
            "  names and pass 1: {} requests in {:.0?}; pass 2: {} requests in {:.0?}",
            timed.talk.0, timed.talk.1, timed.overview.0, timed.overview.1
        );
        println!("  rejected {}: {rejections:?}", rejections.total());
        println!(
            "  duplicates {duplicates}, near duplicates {near}, filler {filler}, omitted {omitted}"
        );
        let complete = match result {
            Ok(complete) => complete,
            Err(error) => {
                println!("  failed: {error:?}");
                let file = out.join(format!("item-{number}-{device:?}-failed.json").to_lowercase());
                std::fs::write(file, serde_json::to_vec_pretty(&timed.last).unwrap()).unwrap();
                continue;
            }
        };
        let content = &complete.content;
        let sentences: Vec<_> = content.segments.iter().flat_map(|s| &s.sentences).collect();
        let cited: usize = sentences.iter().map(|s| s.evidence.rows.len()).sum();
        let at_cap = (content.segments.iter())
            .filter(|s| s.sentences.len() == summaries::MAX_SENTENCES)
            .count();
        let seconds: f64 = sentences
            .iter()
            .map(|s| s.evidence.end - s.evidence.start)
            .sum();
        println!(
            "  segments {} ({at_cap} at the sentence cap), sentences {}, {cited} of {rows} rows \
             cited, {:.1} rows and {:.1} s per citation, overview {}, topics {}",
            content.segments.len(),
            sentences.len(),
            cited as f64 / sentences.len() as f64,
            seconds / sentences.len() as f64,
            content.overview.len(),
            content.topics.len(),
        );
        let detail = json!({
            "device": device,
            "passages": complete.snapshot.passages.iter().map(|p| &p.rows).collect::<Vec<_>>(),
            "omitted": complete.snapshot.omitted,
            "overview": content.overview,
            "topics": content.topics,
            "segments": content.segments,
        });
        let file = out.join(format!("item-{number}-{device:?}.json").to_lowercase());
        std::fs::write(file, serde_json::to_vec_pretty(&detail).unwrap()).unwrap();
    }
}

/// An invented evening stream about baking bread and a trip to a lake.
const INVENTED: [&str; 24] = [
    "こんばんは、今日も来てくれてありがとう",
    "今日は昨日焼いたパンの話をしようと思います",
    "初めて自分で食パンを焼いてみたんですよ",
    "強力粉を300グラム使って、発酵に2時間かかりました",
    "一回目は全然ふくらまなくて、石みたいに固かったんです",
    "イーストを入れ忘れてたんですよね、びっくりしました",
    "二回目はちゃんとふくらんで、すごくいい匂いがしました",
    "焼きたてにバターを塗って食べたら最高でした",
    "次はくるみを入れて焼いてみたいです",
    "みんなはパンとごはん、どっちが好きですか",
    "ごはん派が多いですね、わかります",
    "じゃあ次の話題、先週の旅行の話です",
    "友達と二人で湖に行ってきました",
    "電車で3時間かけて行ったんですけど、景色がすごくきれいで",
    "湖でボートに乗ったら、友達がずっとこわがってました",
    "私がこぐ係だったので、次の日は腕が筋肉痛でした",
    "お昼は湖のそばのお店で焼き魚を食べました",
    "店長さんが親切で、おすすめの散歩道を教えてくれました",
    "その散歩道で小さい鳥をたくさん見ました",
    "写真を撮ったので、あとで投稿しますね",
    "夜は星がよく見えて、流れ星を2回見ました",
    "また秋に行きたいねって話してます",
    "来週の配信は土曜日の夜9時からの予定です",
    "それじゃあ今日はこのへんで、おやすみなさい",
];

#[test]
#[ignore = "needs a server that speaks chat completions"]
fn summarize_through_a_server() {
    let folder = tempfile::tempdir().unwrap();
    let api = Api::load(folder.path().join("api"));
    let address = std::env::var("FERMATA_SUMMARY_API").expect("set FERMATA_SUMMARY_API");
    let key = std::env::var("FERMATA_SUMMARY_KEY").ok();
    let start = Instant::now();
    let checked = api.check(&SUMMARY, &address, key.as_deref(), "", &summaries::probe());
    let proven = checked.result.expect("a connection");
    assert!(api.keep(proven).unwrap());
    println!("checked in {:.1?}", start.elapsed());

    let invented = Fixture::with_sound(600);
    let rows: Vec<_> = (INVENTED.iter().enumerate())
        .map(|(i, text)| (i as f64 * 24.0 + 2.0, i as f64 * 24.0 + 9.0, *text))
        .collect();
    invented.segments(&rows);
    println!("invented broadcast");
    run(&invented.library, &api, invented.item);

    if std::env::var_os("FERMATA_SUMMARY_ARCHIVE").is_some() {
        let archive = Archive::open(path("FERMATA_SUMMARY_ARCHIVE")).unwrap();
        let library = Library::new(archive, folder.path()).unwrap();
        let items: Vec<_> = (lock(&library.archive).catalog().items.keys().copied()).collect();
        for (number, item) in items.into_iter().enumerate() {
            let sound = audio(&library, item, &Cancel::default());
            let found = (lock(&library.archive).summary_snapshot(item, &sound, &[])).unwrap();
            if found.is_some() {
                println!("copied item {number}");
                run(&library, &api, item);
            }
        }
    }
}

/// One job of the app, with everything it saved read back.
fn run(library: &Library, api: &Api, item: ItemId) {
    let read = || {
        let sound = audio(library, item, &Cancel::default());
        lock(&library.archive).read_summary(item, &sound).unwrap()
    };
    let earlier = read().is_some();
    assert!((lock(&library.workspace).request_summary(item, earlier)).unwrap());
    let request = next(library, false, || true).unwrap();
    assert_eq!(request.item, item);
    let start = Instant::now();
    let events = crate::diagnostics::capture(|| {
        Run::claim(library, request, &Cancel::default())
            .unwrap()
            .execute(
                library,
                |cancel| {
                    (api.open(&SUMMARY, cancel))
                        .map(Engine::Api)
                        .map_err(Stopped::by_api)
                },
                || false,
            );
    });
    println!(
        "  {:.0?}, {}",
        start.elapsed(),
        serde_json::to_string(&events).unwrap()
    );
    let reading = read().expect("a summary");
    assert!(!reading.stale);
    let record = reading.record;
    assert!(matches!(record.model, summary::Model::Api { .. }));
    let sentences: Vec<_> = record.segments.iter().flat_map(|s| &s.sentences).collect();
    let korean = (sentences.iter())
        .filter(|s| s.text.chars().any(|c| ('가'..='힣').contains(&c)))
        .count();
    println!(
        "  runtime {:?}, segments {}, sentences {} ({korean} Korean), cited rows {}, overview {}, \
         topics {}",
        record.runtime,
        record.segments.len(),
        sentences.len(),
        sentences
            .iter()
            .map(|s| s.evidence.rows.len())
            .sum::<usize>(),
        record.overview.len(),
        record.topics.len(),
    );
}
