//! Read chat, topics of comments, and what is fetched for items without a transcript.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};

use fermata_core::archive::{Live, Span};
use fermata_core::import::Cancel;
use fermata_core::memory::{RemoteCacheStatus, RemoteCaptionCache, RemoteComment};
use fermata_core::transcripts::captions::Cue;

use super::super::backfill::{MemoryFetchProgress, uncached};
use super::super::fetcher::{Fetched, RemoteFetcher, Remotes};
use super::*;

struct Never;

impl RemoteFetcher for Never {
    fn fetch(&self, _: &Library, _: ItemId, _: &str, _: bool, _: &Cancel) -> Option<Fetched> {
        panic!("nothing was to be fetched");
    }
}

pub(super) fn nothing() -> Arc<Remotes> {
    Arc::new(Remotes {
        fetcher: Box::new(Never),
        writing: Box::new(|| false),
        signed_in: Box::new(|| false),
        spacing: Duration::ZERO,
    })
}

#[test]
fn chat_that_was_read_aloud_and_its_answer_are_told() {
    let chat = [
        say("水族館に行きました？", 2_000),
        say("新しいグッズの告知です", 300_000),
        say("ぜんぜん関係のない話", 301_000),
    ];
    let f = fixture_with(&chat, "1:00 Sora / Kumo\n6:30 Ame / Kumo");
    let playing = crate::chat::opened(&f.library, f.item).unwrap();
    f.sync(&no_korean);
    let detail = f.detail();
    let read: Vec<_> = (detail.read_aloud.iter())
        .map(|one| (one.line_idx, one.spoken_t_s, &*one.chat_text))
        .collect();
    assert_eq!(
        read,
        [
            (0, 10.0, "水族館に行きました？"),
            (2, 302.0, "新しいグッズの告知です")
        ]
    );
    let asked: Vec<_> = (detail.moments.iter())
        .filter(|one| one.moment.kind == MomentKind::Qa)
        .map(|one| (one.moment.t_s, &*one.moment.label))
        .collect();
    assert_eq!(asked, [(10.0, "水族館に行きました？")]);
    let near = f.context(10.0, 5.0);
    assert_eq!(near.read_aloud, detail.read_aloud[..1]);
    let read = near.read_aloud[0].line_idx;
    assert!(near.lines.iter().any(|one| one.idx == read));

    // The chat that a player has open stays open.
    assert_eq!(crate::chat::opened(&f.library, f.item), Some(playing));
}

#[test]
fn topics_of_a_saved_comment_are_placed_on_the_items_clock() {
    let comment = "0:10 💬 水族館の思い出\n5:02 💬 新しいグッズの話";
    let f = fixture_with(&[], comment);
    let topics = || -> Vec<_> {
        let moments = f.detail().moments.into_iter().map(|one| one.moment);
        moments
            .filter(|one| one.kind == MomentKind::FanStamp)
            .map(|one| (one.t_s, one.label, one.quote))
            .collect()
    };
    let expected = |shift: f64| {
        [
            (10.0, "💬 水族館の思い出", "皆さん水族館に行きました"),
            (302.0, "💬 新しいグッズの話", "新しいグッズの告知です"),
        ]
        .map(|(at, label, quote)| (at + shift, label.to_owned(), quote.to_owned()))
    };
    f.sync(&no_korean);
    assert_eq!(topics(), expected(0.0));

    // The video's start is now a later time of the broadcast.
    let map = Span {
        at: 0.0,
        broadcast: 40.0,
        length: 1_200.0,
        estimated: false,
    };
    let _ = lock(&f.library.archive)
        .update_item(f.item, None, &[], &mut lock(&f.library.workspace), |item| {
            item.live = Some(Live::Settled);
            assert!(item.set_map(f.version, vec![map]));
        })
        .unwrap();
    f.sync(&no_korean);
    assert_eq!(topics(), expected(40.0));
}

/// A YouTube channel whose items have no media. The one of day `n` is the video `v<n>`.
struct Online {
    library: Arc<Library>,
    channel: ChannelId,
    /// The newest last.
    items: Vec<ItemId>,
    dir: tempfile::TempDir,
}

fn online(days: i8, source: Option<SourceId>) -> Online {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = fermata_core::index::Workspace::open(dir.path().join("index.db")).unwrap();
    let channel = Channel::new("Creator", source.into_iter().collect());
    let _: archive::Saved = archive.create_channel(&channel, &mut workspace).unwrap();
    let items = (1..=days)
        .map(|day| {
            let source = SourceId::youtube(format!("v{day}"));
            let mut item = Item::new(format!("Day {day}"), Some(source));
            item.duration = Some(600);
            item.published = Some(Published::Day {
                on: date(2026, 3, day),
            });
            let _: archive::Saved = archive
                .create_item(channel.id(), &item, None, &[], &mut workspace)
                .unwrap();
            item.id()
        })
        .collect();
    drop(workspace);
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    Online {
        library: Arc::new(library),
        channel: channel.id(),
        items,
        dir,
    }
}

fn youtube(days: i8) -> Online {
    online(days, Some(SourceId::youtube("UCcreator")))
}

fn missing(item: ItemId, video: &str, status: RemoteCacheStatus) -> RemoteCaptionCache {
    RemoteCaptionCache {
        item,
        status,
        source_kind: None,
        cues: Vec::new(),
        comments: Vec::new(),
        stamp: video.into(),
    }
}

/// Captions and two comments of a video: its songs, and its topics.
fn captions(item: ItemId, video: &str) -> RemoteCaptionCache {
    let cue = |start: f64, text: &str| Cue {
        start,
        end: start + 4.0,
        text: text.into(),
    };
    let comment = |text: &str| RemoteComment {
        text: text.into(),
        pinned: false,
        uploader: false,
        is_chapters: false,
    };
    RemoteCaptionCache {
        source_kind: Some(MemorySourceKind::AutoCaption),
        cues: vec![
            cue(10.0, "水族館に行きました"),
            cue(65.0, "ラララ"),
            cue(302.0, "この曲は学生の頃に毎日聴いていました"),
        ],
        comments: vec![
            comment("1:00 Sora / Kumo\n6:30 Ame / Kumo"),
            comment("0:10 💬 水族館の話\n5:02 💬 学生の頃の話"),
        ],
        ..missing(item, video, RemoteCacheStatus::Ok)
    }
}

type Answer = dyn Fn(ItemId, &str) -> Fetched + Send + Sync;

#[derive(Default)]
struct Gate {
    writing: AtomicBool,
    signed_in: AtomicBool,
    /// The videos asked for, in order.
    asked: Mutex<Vec<String>>,
    /// Whether each of them took its turn at once.
    at_once: Mutex<Vec<bool>>,
    /// Fetches wait while it is held.
    held: Mutex<bool>,
    changed: Condvar,
}

struct Fake(Arc<Gate>, Box<Answer>);

impl RemoteFetcher for Fake {
    fn fetch(
        &self,
        _: &Library,
        item: ItemId,
        video: &str,
        asked: bool,
        cancel: &Cancel,
    ) -> Option<Fetched> {
        lock(&self.0.asked).push(video.into());
        lock(&self.0.at_once).push(asked);
        let mut held = lock(&self.0.held);
        while *held && !cancel.is_cancelled() {
            let step = Duration::from_millis(10);
            held = self.0.changed.wait_timeout(held, step).unwrap().0;
        }
        (!cancel.is_cancelled()).then(|| (self.1)(item, video))
    }
}

struct Run {
    gate: Arc<Gate>,
    indexer: Arc<MemoryIndexer>,
    tools: Tools,
    channel: ChannelId,
    _models: tempfile::TempDir,
}

impl Online {
    fn run(&self, answer: impl Fn(ItemId, &str) -> Fetched + Send + Sync + 'static) -> Run {
        let models = tempfile::tempdir().unwrap();
        let gate = Arc::new(Gate::default());
        let (writes, account) = (gate.clone(), gate.clone());
        let remotes = Remotes {
            fetcher: Box::new(Fake(gate.clone(), Box::new(answer))),
            writing: Box::new(move || writes.writing.load(Ordering::Relaxed)),
            signed_in: Box::new(move || account.signed_in.load(Ordering::Relaxed)),
            spacing: Duration::ZERO,
        };
        Run {
            tools: Tools {
                remotes: Arc::new(remotes),
                ..tools(&self.library, Embedder::new(models.path()))
            },
            indexer: Arc::default(),
            channel: self.channel,
            gate,
            _models: models,
        }
    }

    fn cached(&self) -> HashMap<String, RemoteCacheStatus> {
        let workspace = lock(&self.library.workspace);
        let caches = (self.items.iter())
            .filter_map(|item| workspace.remote_caption_cache(*item).unwrap())
            .map(|cache| (cache.stamp, cache.status));
        caches.collect()
    }

    fn remembered(&self) -> Vec<ItemId> {
        let stamps = lock(&self.library.workspace).memory_stamps(self.channel);
        let stamps = stamps.unwrap();
        (self.items.iter().copied())
            .filter(|item| stamps.contains_key(item))
            .collect()
    }

    fn transcribe(&self, item: ItemId, text: &str) {
        let mut edits = TranscriptEdits::new(item);
        let span = TranscriptSpan::new(1.0, 2.0, None);
        edits.segments.push(EditSegment::new(span, text));
        let mut archive = lock(&self.library.archive);
        let mut workspace = lock(&self.library.workspace);
        let _: archive::Saved = archive
            .save_transcript_edits(&mut edits, Timestamp::now(), &mut workspace)
            .unwrap();
    }

    fn sync(&self) {
        let done = sync(
            &self.library,
            self.channel,
            &no_korean,
            Depth::Changed,
            || true,
        );
        assert_eq!(done, Ok(true));
    }

    fn detail(&self, item: ItemId) -> ItemMemoryDetail {
        view::detail(&self.library, item, utc()).unwrap().unwrap()
    }
}

impl Run {
    fn until(&self, reached: impl Fn(&MemoryFetchProgress) -> bool) -> MemoryFetchProgress {
        let start = Instant::now();
        loop {
            let progress = self.indexer.fetching(self.channel);
            if reached(&progress) {
                return progress;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{progress:?}");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }

    fn finish(&self) -> MemoryFetchProgress {
        self.indexer.fetch(&self.tools, self.channel);
        self.until(|progress| !progress.running)
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.gate.asked))
    }

    fn hold(&self, held: bool) {
        *lock(&self.gate.held) = held;
        self.gate.changed.notify_all();
    }

    fn overview(&self) -> ChannelMemoryOverview {
        let work = Work::of(&self.indexer, &self.tools, self.channel);
        view::overview(&self.tools.library, self.channel, utc(), work).unwrap()
    }
}

#[test]
fn captions_are_fetched_newest_first_once_for_items_without_any() {
    let f = youtube(5);
    f.transcribe(f.items[4], "手元の字幕");
    let _ = crate::user::hidden::hide(&f.library, f.items[0], true).unwrap();
    let run = f.run(|item, video| {
        Fetched::Answer(match video {
            "v4" => captions(item, video),
            "v3" => missing(item, video, RemoteCacheStatus::NoCaptions),
            _ => missing(item, video, RemoteCacheStatus::Unavailable),
        })
    });
    assert_eq!(run.overview().uncached_remote, 3);
    let progress = run.finish();
    assert_eq!(
        progress,
        MemoryFetchProgress {
            total: 3,
            done: 3,
            fetched: 1,
            ..Default::default()
        }
    );
    assert_eq!(run.asked(), ["v4", "v3", "v2"]);
    // Only the first one goes without waiting for a spare slot.
    assert_eq!(*lock(&run.gate.at_once), [true, false, false]);
    let statuses = [
        ("v4", RemoteCacheStatus::Ok),
        ("v3", RemoteCacheStatus::NoCaptions),
        ("v2", RemoteCacheStatus::Unavailable),
    ];
    let statuses = statuses.map(|(video, status)| (video.to_owned(), status));
    assert_eq!(f.cached(), HashMap::from(statuses));
    // It is built at once, without waiting for a sync.
    assert_eq!(f.remembered(), [f.items[3]]);
    let overview = run.overview();
    assert_eq!((overview.uncached_remote, overview.fetching), (0, progress));

    let again = run.finish();
    assert_eq!((again.total, run.asked().len()), (0, 0));
}

#[test]
fn a_local_channel_has_nothing_to_fetch() {
    let f = online(2, None);
    let run = f.run(|_, _| unreachable!());
    assert_eq!(run.overview().uncached_remote, 0);
    let archive = lock(&f.library.archive);
    let left = uncached(&archive, &lock(&f.library.workspace), f.channel, true);
    assert_eq!(left, Ok(Vec::new()));
    drop(archive);
    assert_eq!(run.finish(), MemoryFetchProgress::default());
}

#[test]
fn fetched_captions_give_songs_topics_and_lines_until_the_archive_has_its_own() {
    let f = youtube(1);
    let item = f.items[0];
    let run = f.run(|item, video| Fetched::Answer(captions(item, video)));
    run.finish();
    let detail = f.detail(item);
    assert_eq!(detail.source_kind, Some(MemorySourceKind::RemoteCaption));
    let songs: Vec<_> = (detail.songs.iter())
        .map(|song| (&*song.title, song.artist.as_deref(), song.start_s))
        .collect();
    assert_eq!(
        songs,
        [("Sora", Some("Kumo"), 60.0), ("Ame", Some("Kumo"), 390.0)]
    );
    let topics: Vec<_> = (detail.moments.iter())
        .filter(|one| one.moment.kind == MomentKind::FanStamp)
        .map(|one| {
            (
                one.moment.t_s,
                &*one.moment.label,
                one.song_title.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        topics,
        [
            (10.0, "💬 水族館の話", None),
            (302.0, "💬 学生の頃の話", Some("Sora"))
        ]
    );
    let available = run.overview().available_songs;
    let counts: Vec<_> = (available.iter())
        .map(|song| (&*song.title, song.count))
        .collect();
    assert_eq!(counts.len(), 2);
    assert!(counts.contains(&("Sora", 1)) && counts.contains(&("Ame", 1)));
    let near = view::context(&f.library, item, 65.0, 10.0).unwrap();
    assert_eq!(near.songs.len(), 1);
    assert_eq!(near.songs[0].title, "Sora");
    assert!(near.lines[0].line.is_lyric);
    let stamp = || lock(&f.library.workspace).memory_stamps(f.channel).unwrap()[&item].clone();
    let fetched = stamp();
    f.sync();
    assert_eq!(stamp(), fetched);

    f.transcribe(item, "手元の字幕");
    f.sync();
    let detail = f.detail(item);
    assert_eq!(detail.source_kind, Some(MemorySourceKind::Transcript));
    assert!(detail.songs.is_empty());
}

#[test]
fn a_run_gives_way_to_saves_and_ends_when_cancelled() {
    let f = youtube(3);
    let run = f.run(|item, video| Fetched::Answer(captions(item, video)));
    run.gate.writing.store(true, Ordering::Relaxed);
    run.indexer.fetch(&run.tools, f.channel);
    let progress = run.until(|progress| progress.paused);
    assert_eq!((progress.total, progress.done), (3, 0));
    assert!(run.asked().is_empty());
    run.hold(true);
    run.gate.writing.store(false, Ordering::Relaxed);
    run.until(|progress| !progress.paused);
    run.indexer.cancel_fetch(f.channel);
    run.hold(false);
    let progress = run.until(|progress| !progress.running);
    assert_eq!((progress.done, progress.error), (0, None));
    assert!(f.cached().is_empty());

    // Quitting ends a run that waits for a save.
    run.gate.writing.store(true, Ordering::Relaxed);
    run.indexer.fetch(&run.tools, f.channel);
    run.until(|progress| progress.paused);
    f.library.jobs.stop();
    f.library.jobs.join();
    run.until(|progress| !progress.running);
}

#[test]
fn a_limit_ends_the_run_and_the_next_one_goes_on_from_there() {
    let f = youtube(3);
    let limited = Arc::new(AtomicBool::new(true));
    let limits = limited.clone();
    let run = f.run(move |item, video| {
        if video == "v2" && limits.load(Ordering::Relaxed) {
            Fetched::RateLimited
        } else {
            Fetched::Answer(captions(item, video))
        }
    });
    let progress = run.finish();
    assert_eq!(
        progress.error.as_deref(),
        Some("YouTube is limiting requests")
    );
    assert_eq!((progress.done, progress.fetched), (1, 1));
    assert_eq!(run.asked(), ["v3", "v2"]);
    assert_eq!(f.remembered(), [f.items[2]]);

    limited.store(false, Ordering::Relaxed);
    let progress = run.finish();
    assert_eq!((progress.total, progress.fetched), (2, 2));
    assert_eq!(
        (progress.error, run.asked()),
        (None, vec!["v2".into(), "v1".into()])
    );
}

#[test]
fn what_a_later_run_can_get_is_not_kept_and_lasting_failures_end_the_run() {
    let f = youtube(6);
    let run = f.run(|_, video| match video {
        "v6" => Fetched::SignInRequired,
        "v5" => Fetched::Failed("one".into()),
        "v4" => Fetched::NotReady,
        _ => Fetched::Failed("lasting".into()),
    });
    let progress = run.finish();
    assert_eq!((progress.done, progress.fetched), (5, 0));
    assert_eq!(progress.error.as_deref(), Some("lasting"));
    assert_eq!(run.asked(), ["v6", "v5", "v4", "v3", "v2", "v1"]);
    assert!(f.cached().is_empty());
}

#[test]
fn an_item_that_gets_a_transcript_during_the_run_is_left_out() {
    let f = youtube(2);
    let run = f.run(|item, video| Fetched::Answer(captions(item, video)));
    run.hold(true);
    run.indexer.fetch(&run.tools, f.channel);
    let start = Instant::now();
    while lock(&run.gate.asked).is_empty() {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::park_timeout(Duration::from_millis(5));
    }
    f.transcribe(f.items[0], "手元の字幕");
    run.hold(false);
    let progress = run.until(|progress| !progress.running);
    assert_eq!((progress.done, progress.fetched), (2, 1));
    assert_eq!(run.asked(), ["v2"]);
}

#[test]
fn an_item_that_cannot_be_built_leaves_the_run_going() {
    let f = youtube(3);
    let broken = f.items[2];
    let sql = format!(
        "CREATE TRIGGER broken BEFORE INSERT ON memory_items WHEN NEW.item = '{broken}'
         BEGIN SELECT RAISE(ABORT, 'broken'); END;"
    );
    change(&f.library, &f.dir, &sql);
    let run = f.run(|item, video| Fetched::Answer(captions(item, video)));
    let progress = run.finish();
    assert_eq!((progress.done, progress.fetched), (3, 3));
    assert_eq!(progress.error, None);
    assert_eq!(f.remembered(), f.items[..2]);
    // Its captions are there for the next sync.
    change(&f.library, &f.dir, "DROP TRIGGER broken");
    f.sync();
    assert_eq!(f.remembered(), f.items);
}

#[test]
fn videos_that_keep_failing_are_asked_for_after_the_others() {
    let f = youtube(6);
    let run = f.run(|item, video| match video {
        "v6" | "v5" | "v4" | "v2" => Fetched::Failed("lasting".into()),
        _ => Fetched::Answer(captions(item, video)),
    });
    let progress = run.finish();
    assert_eq!(progress.error.as_deref(), Some("lasting"));
    assert_eq!((progress.done, progress.fetched), (2, 0));
    assert_eq!(run.asked(), ["v6", "v5", "v4"]);
    assert_eq!(run.finish().fetched, 2);
    assert_eq!(run.asked(), ["v3", "v2", "v1", "v6", "v5", "v4"]);
    // The one that failed longest ago comes first, so none is left out for good.
    run.finish();
    assert_eq!(run.asked(), ["v2", "v6", "v5"]);
}

#[test]
fn captions_that_youtube_refuses_end_the_run() {
    let f = youtube(2);
    let run = f.run(|_, _| Fetched::Refused);
    let progress = run.finish();
    let limited = "YouTube is limiting requests";
    assert_eq!(progress.error.as_deref(), Some(limited));
    assert_eq!((progress.done, run.asked().len()), (0, 1));
    assert!(f.cached().is_empty());
}

#[test]
fn videos_for_members_wait_for_an_account_and_others_that_need_one_are_told() {
    let f = youtube(3);
    let members = f.items[2];
    let sql = format!("INSERT INTO marks (item, members) VALUES ('{members}', 1)");
    change(&f.library, &f.dir, &sql);
    let run = f.run(|item, video| match video {
        "v1" => Fetched::Answer(captions(item, video)),
        _ => Fetched::SignInRequired,
    });
    assert_eq!(run.overview().uncached_remote, 2);
    let progress = run.finish();
    assert_eq!((progress.total, progress.done), (2, 2));
    assert_eq!((progress.fetched, progress.skipped_sign_in), (1, 1));
    assert_eq!(run.asked(), ["v2", "v1"]);

    run.gate.signed_in.store(true, Ordering::Relaxed);
    assert_eq!(run.overview().uncached_remote, 2);
    assert_eq!(run.finish().skipped_sign_in, 2);
    assert_eq!(run.asked(), ["v3", "v2"]);
}

#[test]
fn fetched_songs_are_kept_as_placed_and_follow_the_length_of_the_video() {
    let f = youtube(1);
    let item = f.items[0];
    let run = f.run(|item, video| Fetched::Answer(captions(item, video)));
    run.finish();
    let songs = || -> Vec<(String, f64, f64)> {
        let songs = lock(&f.library.workspace).remote_songs(&[item]).unwrap();
        (songs.into_values().flatten())
            .map(|song| (song.title, song.start_s, song.end_s))
            .collect()
    };
    let of = |title: &str, start_s, end_s| (title.to_owned(), start_s, end_s);
    assert_eq!(songs(), [of("Sora", 60.0, 300.0), of("Ame", 390.0, 600.0)]);
    // No reader looks at the comments again.
    let sql = "UPDATE memory_remote_cache SET comments_json = '[]'";
    change(&f.library, &f.dir, sql);
    assert_eq!(f.detail(item).songs.len(), 2);
    assert_eq!(run.overview().available_songs.len(), 2);

    let _ = lock(&f.library.archive)
        .update_item(item, None, &[], &mut lock(&f.library.workspace), |item| {
            item.duration = Some(500);
        })
        .unwrap();
    f.sync();
    assert!(songs().is_empty());
}
