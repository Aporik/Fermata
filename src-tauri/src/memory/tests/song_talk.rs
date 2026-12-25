//! What a model finds in the talk after songs.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use fermata_core::import::Cancel;
use fermata_core::language::{Error, Model, Request};
use serde_json::{Value, json};

use super::super::song_talk::{Job, Talker, run};
use super::*;
use crate::language::choice::{Halt, SummaryTier};

/// No model suits.
pub(super) struct Nobody;

impl Talker for Nobody {
    fn tier(&self) -> Option<SummaryTier> {
        None
    }

    fn busy(&self) -> bool {
        false
    }

    fn run(&self, _: &SummaryTier, _: &Cancel, _: &mut Job<'_>) -> Result<(), Halt> {
        panic!("no model was to be loaded");
    }
}

type Reply = Result<Value, Error>;

struct Fake {
    key: Mutex<&'static str>,
    busy: AtomicBool,
    /// Something else fills the video memory.
    no_room: AtomicBool,
    loads: AtomicU32,
    /// The prompts it got.
    asked: Mutex<Vec<String>>,
    reply: Box<dyn Fn(&str) -> Reply + Send + Sync>,
}

impl Fake {
    fn new(reply: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Self {
        Self {
            key: Mutex::new("model"),
            busy: AtomicBool::new(false),
            no_room: AtomicBool::new(false),
            loads: AtomicU32::new(0),
            asked: Mutex::default(),
            reply: Box::new(reply),
        }
    }

    /// How often it loaded and was asked since the last call.
    fn work(&self) -> (u32, usize) {
        let asked = std::mem::take(&mut *lock(&self.asked)).len();
        (self.loads.swap(0, Ordering::Relaxed), asked)
    }
}

struct Loaded<'a>(&'a Fake);

impl Model for Loaded<'_> {
    fn tokens(&mut self, _: &str) -> Result<usize, Error> {
        Ok(1)
    }

    fn generate(&mut self, request: &Request<'_>) -> Reply {
        lock(&self.0.asked).push(request.prompt.into());
        (self.0.reply)(request.prompt)
    }
}

impl Talker for Fake {
    fn tier(&self) -> Option<SummaryTier> {
        let id = *lock(&self.key);
        Some(SummaryTier::Local { id, memory: 1 })
    }

    fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    fn run(&self, tier: &SummaryTier, _: &Cancel, job: &mut Job<'_>) -> Result<(), Halt> {
        self.loads.fetch_add(1, Ordering::Relaxed);
        if self.no_room.load(Ordering::Relaxed) {
            return Err(Halt::of(tier, Error::Unavailable));
        }
        job(&mut Loaded(self), &mut Duration::default()).map_err(|error| Halt::of(tier, error))
    }
}

const TALK: &str = "この曲は学生の頃に毎日聴いていました";

/// Two songs, each with talk after it.
fn sung() -> Fixture {
    let f = fixture();
    f.transcribe(&[
        (10.0, 14.0, "皆さん水族館に行きました"),
        (65.0, 69.0, "ラララ"),
        (302.0, 306.0, TALK),
        (400.0, 404.0, "ラララ"),
        (640.0, 644.0, "次の配信は来週の土曜日を予定しています"),
    ]);
    f.sync(&no_korean);
    f
}

fn yes() -> Reply {
    Ok(json!({ "is_song_talk": true, "reason_ko": "학생 때 매일 들은 곡" }))
}

fn no() -> Reply {
    Ok(json!({ "is_song_talk": false, "reason_ko": "공지" }))
}

fn about_song(prompt: &str) -> Reply {
    if prompt.contains(TALK) { yes() } else { no() }
}

impl Fixture {
    fn talk(&self, talker: &dyn Talker) -> Result<(), String> {
        run(&self.library, talker, self.channel, &Cancel::default())
    }

    fn talks(&self) -> Vec<(f64, String, Option<String>)> {
        let moments = self.detail().moments.into_iter();
        moments
            .filter(|one| one.moment.kind == MomentKind::SongTalk)
            .map(|one| (one.moment.t_s, one.moment.label, one.song_title))
            .collect()
    }
}

#[test]
fn talk_about_a_song_is_found_once_and_survives_new_korean() {
    let f = sung();
    let fake = Fake::new(about_song);
    let found = [(
        302.0,
        "학생 때 매일 들은 곡".to_owned(),
        Some("Sora".to_owned()),
    )];
    assert_eq!(f.talk(&fake), Ok(()));
    assert_eq!(f.talks(), found);
    assert_eq!(fake.work(), (1, 2));

    assert_eq!(f.talk(&fake), Ok(()));
    assert_eq!(fake.work(), (0, 0));

    lock(&f.library.workspace)
        .set_position(f.item, 5.0)
        .unwrap();
    let before = f.stamp();
    f.sync(&|_, _| Some(vec![(302.0, 306.0, "학생 때 매일 들었어요".to_owned())]));
    assert_ne!(f.stamp(), before);
    assert_eq!(f.talks(), found);
    let detail = f.detail();
    let quoted = (detail.moments.iter()).find(|one| one.moment.kind == MomentKind::SongTalk);
    assert_eq!(
        quoted.unwrap().moment.quote_ko.as_deref(),
        Some("학생 때 매일 들었어요")
    );
    assert_eq!(f.talk(&fake), Ok(()));
    assert_eq!(fake.work(), (0, 0));

    // Another model reads it anew.
    *lock(&fake.key) = "other";
    assert_eq!(f.talk(&fake), Ok(()));
    assert_eq!(fake.work(), (1, 2));
}

#[test]
fn a_refused_window_is_skipped_and_a_failure_leaves_the_item_for_the_next_run() {
    let f = sung();
    let refusals = [
        (Error::Rejected, "a"),
        (Error::OutputLimit, "b"),
        (Error::InvalidInput, "c"),
        (Error::Protocol, "d"),
    ];
    for (refusal, key) in refusals {
        let fake = Fake::new(move |prompt| {
            if prompt.contains(TALK) {
                yes()
            } else {
                Err(refusal)
            }
        });
        *lock(&fake.key) = key;
        assert_eq!(f.talk(&fake), Ok(()));
        assert_eq!((f.talks().len(), fake.work()), (1, (1, 2)));
    }
    let failing = Fake::new(|_| Err(Error::Backend));
    assert!(f.talk(&failing).is_err());
    assert_eq!(f.talks().len(), 1);
    assert_eq!(
        f.talk(&failing),
        Err("the summary model failed: Backend".into())
    );
}

#[test]
fn nothing_is_loaded_without_a_model_that_suits_or_talk_to_read() {
    let f = sung();
    assert_eq!(f.talk(&Nobody), Ok(()));
    assert!(f.talks().is_empty());

    // Talk that says too little is done without a model, for good.
    f.transcribe(&[(65.0, 69.0, "ラララ"), (302.0, 306.0, "ありがとう")]);
    f.sync(&no_korean);
    let fake = Fake::new(about_song);
    assert_eq!(f.talk(&fake), Ok(()));
    assert_eq!(fake.work(), (0, 0));
    let states = lock(&f.library.workspace)
        .memory_song_talk_state(f.channel)
        .unwrap();
    assert_eq!(states[0].song_talk_model.as_deref(), Some("model"));
}

#[test]
fn only_a_run_that_was_asked_for_reads_talk_and_a_busy_pc_makes_it_wait() {
    let f = sung();
    let models = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::new(about_song));
    let tools = Tools {
        talker: fake.clone(),
        ..tools(&f.library, Embedder::new(models.path()))
    };
    let indexer = Arc::new(MemoryIndexer::default());
    indexer.refresh(&tools, f.channel).unwrap();
    indexer.start(&tools, f.channel, Effort::Refresh);
    settled(&indexer, f.channel);
    assert_eq!(fake.work(), (0, 0));

    fake.busy.store(true, Ordering::Relaxed);
    indexer.start(&tools, f.channel, Effort::Full);
    let start = Instant::now();
    while fake.loads.load(Ordering::Relaxed) == 0 {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::park_timeout(Duration::from_millis(5));
    }
    indexer.cancel(f.channel);
    assert_eq!(settled(&indexer, f.channel).error, None);
    assert_eq!(fake.work(), (1, 0));
    assert!(f.talks().is_empty());

    fake.busy.store(false, Ordering::Relaxed);

    // A full GPU leaves the talk for the next run.
    fake.no_room.store(true, Ordering::Relaxed);
    indexer.start(&tools, f.channel, Effort::Full);
    assert_eq!(settled(&indexer, f.channel).error, None);
    assert_eq!(fake.work(), (1, 0));
    assert!(f.talks().is_empty());
    fake.no_room.store(false, Ordering::Relaxed);
    indexer.start(&tools, f.channel, Effort::Full);
    assert_eq!(settled(&indexer, f.channel).error, None);
    assert_eq!((fake.work(), f.talks().len()), ((1, 2), 1));
    let work = Work::of(&indexer, &tools, f.channel);
    let overview = view::overview(&f.library, f.channel, utc(), work).unwrap();
    assert_eq!(overview.memory.song_talk_count, 1);
}
