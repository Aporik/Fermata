mod remote;

use std::collections::BTreeSet;

use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::Offset;

use super::*;
use crate::archive::{Archive, Attachment, AttachmentKind, Channel, Item, Published};
use crate::memory::l0::digest;
use crate::memory::search::{Meaning, tests::embedding};
use crate::memory::vectors::{ItemVectors, RowVector, VectorStore};
use crate::memory::{
    MomentKind, PeriodFilter, RawLine, RemoteCacheStatus, SearchFilter, SongAnchor, SongRelation,
    StreamDigestInput, Today,
};

const START: Timestamp = Timestamp::UNIX_EPOCH;
const MODEL: &str = "model";

struct Fixture {
    archive: Archive,
    w: Workspace,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: tempfile::TempDir,
}

/// An item's rows, 10 seconds apart from 0, each with its translation if any.
type Rows<'a> = &'a [(&'a str, Option<&'a str>)];

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let _ = archive.create_channel(&channel, &mut w).unwrap();
        Self {
            archive,
            w,
            channel: channel.id(),
            dir,
        }
    }

    /// An item of a day in March 2026, with captions in the Archive.
    fn item(&mut self, day: i8) -> ItemId {
        let mut item = Item::new("Video", None);
        item.published = Some(Published::Day {
            on: date(2026, 3, day),
        });
        let id = item.id();
        let _ = (self.archive)
            .create_item(self.channel, &item, None, &[], &mut self.w)
            .unwrap();
        self.caption(id, "話");
        id
    }

    /// Adds a caption file to the item.
    fn caption(&mut self, item: ItemId, text: &str) {
        let held = self.archive.catalog().items[&item].record.attachments();
        let attachment = Attachment {
            file: format!("subtitles.{}.srt", held.len()),
            kind: AttachmentKind::Subtitles(Some("ja".into())),
            chat: None,
        };
        let staged = self.archive.stage_attachment(attachment).unwrap();
        let cue = format!("1\n00:00:01,000 --> 00:00:02,000\n{text}\n");
        std::fs::write(staged.path(), cue).unwrap();
        let _ = (self.archive)
            .update_item(item, None, &[staged], &mut self.w, |_| {})
            .unwrap();
    }

    fn stamp(&self, item: ItemId) -> MemoryStamp {
        let captions = self.archive.catalog().captions[&item].clone();
        MemoryStamp::new(captions, "songs".into(), None)
    }

    fn put(&mut self, item: ItemId, rows: Rows, songs: &[SongSpan]) -> Talk {
        let stamp = self.stamp(item);
        let (talk, digest) = built(rows, songs);
        let new = MemoryItem {
            item,
            stamp: &stamp,
            source_kind: MemorySourceKind::PublisherCaption,
            songs,
            remote_songs: &[],
            talk: &talk,
            digest: &digest,
            read_aloud: &[],
        };
        assert!(self.w.put_memory_item(&new).unwrap());
        talk
    }

    fn found(&self, query: &str, filter: &SearchFilter) -> Vec<(ItemId, String)> {
        let found = (self.w)
            .search_memory_lexical(self.channel, query, filter, today(), 50)
            .unwrap();
        let mut hits: Vec<_> = (found.hits.into_iter())
            .map(|hit| (hit.item, hit.line.text))
            .collect();
        hits.sort();
        hits
    }

    fn rows(&self, table: &str) -> i64 {
        self.w
            .db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }
}

fn built(rows: Rows, songs: &[SongSpan]) -> (Talk, StreamDigest) {
    let rows = (0_i32..).zip(rows).map(|(at, (text, korean))| RawLine {
        start_s: f64::from(at) * 10.0,
        end_s: f64::from(at) * 10.0 + 9.0,
        text: (*text).into(),
        text_ko: korean.map(str::to_owned),
    });
    let talk = Talk::new(rows.collect(), songs);
    let digest = digest(&StreamDigestInput {
        lines: &talk.lines,
        songs,
        chat: &[],
        known: &[],
    });
    (talk, digest)
}

fn today() -> Today {
    Today {
        date: date(2026, 3, 20),
        offset: Offset::UTC,
    }
}

fn song(song_key: &str, start_s: f64, end_s: f64) -> SongSpan {
    SongSpan {
        song_key: song_key.into(),
        start_s,
        end_s,
    }
}

fn near(song_key: &str, relation: SongRelation) -> SearchFilter {
    SearchFilter {
        period: PeriodFilter::All,
        anchor: Some(SongAnchor {
            song_key: song_key.into(),
            relation,
        }),
        moment: None,
    }
}

fn within(period: PeriodFilter) -> SearchFilter {
    SearchFilter { period, ..ALL }
}

const ALL: SearchFilter = SearchFilter {
    period: PeriodFilter::All,
    anchor: None,
    moment: None,
};

#[test]
fn older_channel_memory_is_dropped_and_the_rest_of_the_workspace_stays() {
    let mut f = Fixture::new();
    let item = f.item(1);
    f.put(item, &[("水族館", None)], &[]);
    f.w.set_setting("theme", "dark").unwrap();
    // The tables of schema 35 lacked these. One of schema 34 had no channel memory.
    for older in [
        "DROP TABLE memory_read_aloud; DROP TABLE memory_remote_cache;
         ALTER TABLE memory_items DROP COLUMN remote_songs; PRAGMA user_version = 35;",
        "DROP TABLE memory_lines_fts; DROP TABLE memory_lines; DROP TABLE memory_chunks;
         DROP TABLE memory_moments; DROP TABLE memory_terms; DROP TABLE memory_read_aloud;
         DROP TABLE memory_items; DROP TABLE memory_remote_cache; PRAGMA user_version = 34;",
    ] {
        f.w.db.execute_batch(older).unwrap();
        for _ in 0..2 {
            f.w = Workspace::open(f.dir.path().join("workspace.db")).unwrap();
        }
        let version: i64 =
            f.w.db
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
        assert_eq!(version, crate::index::SCHEMA_VERSION);
        for table in ["memory_items", "memory_lines", "memory_lines_fts"] {
            assert_eq!(f.rows(table), 0, "{table}");
        }
        assert_eq!(f.w.setting("theme").unwrap().as_deref(), Some("dark"));
        assert!(f.w.items().unwrap().contains_key(&item));
        f.put(item, &[("水族館", None)], &[]);
        assert_eq!(f.found("水族館", &ALL).len(), 1);
        assert_eq!(f.w.remote_caption_cache(item).unwrap(), None);
    }
}

/// Drops what today's schema has and schema 38 had otherwise, and gives it the tables and settings
/// of schema 38.
const SCHEMA_38: &str = "
    DROP TABLE captions;
    ALTER TABLE memory_items RENAME COLUMN captions TO transcript;
    ALTER TABLE memory_items ADD COLUMN song_talk_model TEXT;
    ALTER TABLE scanned_folders RENAME COLUMN captions TO transcript;
    CREATE TABLE transcript_jobs (item TEXT PRIMARY KEY, manual INTEGER NOT NULL,
        state TEXT NOT NULL, queued INTEGER NOT NULL) STRICT;
    CREATE TABLE summary_jobs (item TEXT PRIMARY KEY, manual INTEGER NOT NULL,
        regenerate INTEGER NOT NULL, state TEXT NOT NULL, queued INTEGER NOT NULL) STRICT;
    CREATE TABLE transcripts (item TEXT PRIMARY KEY, stamp TEXT NOT NULL,
        generated INTEGER NOT NULL, source TEXT, fermata INTEGER NOT NULL,
        deferred INTEGER NOT NULL, captions TEXT NOT NULL) STRICT;
    CREATE TABLE transcript_segments (
        item TEXT NOT NULL REFERENCES transcripts (item) ON DELETE CASCADE,
        position INTEGER NOT NULL, text TEXT NOT NULL, PRIMARY KEY (item, position)) STRICT;
    CREATE VIRTUAL TABLE transcript_grams USING fts5(grams, content = '', contentless_delete = 1);
    INSERT INTO transcripts VALUES ('item', 'stamp', 1, NULL, 1, 0, '[]');
    INSERT INTO transcript_segments VALUES ('item', 0, 'text');
    INSERT INTO transcript_grams (rowid, grams) VALUES (1, 'te ex xt t');
    INSERT INTO transcript_jobs VALUES ('item', 0, 'held', 0);
    INSERT INTO summary_jobs VALUES ('item', 0, 0, 'queued', 0);
    INSERT INTO settings VALUES ('automatic_transcription', 'off'), ('automatic_summary', 'off'),
        ('theme', 'dark');
    PRAGMA user_version = 38;
";

#[test]
fn what_was_fetched_outlives_the_caches_of_schema_38() {
    let mut f = Fixture::new();
    let captioned = f.item(1);
    let [fetched, missing] = [f.online(), f.online()];
    f.put(captioned, &[("水族館", None)], &[]);
    let caches = [
        remote::fetched(fetched, "first"),
        remote::missing(missing, RemoteCacheStatus::NoCaptions),
    ];
    for cache in &caches {
        f.w.put_remote_caption_cache(cache).unwrap();
    }
    f.put_remote(fetched, "first");
    f.w.db.execute_batch(SCHEMA_38).unwrap();

    for _ in 0..2 {
        f.w = Workspace::open(f.dir.path().join("workspace.db")).unwrap();
        for cache in &caches {
            let kept = f.w.remote_caption_cache(cache.item).unwrap();
            assert_eq!(kept.as_ref(), Some(cache));
        }
        for table in ["memory_items", "memory_lines_fts", "scanned_folders"] {
            assert_eq!(f.rows(table), 0, "{table}");
        }
        assert_eq!(f.w.caption_stamps().unwrap(), BTreeMap::new());
        let left: i64 =
            f.w.db
                .query_row(
                    "SELECT (SELECT count(*) FROM sqlite_schema
                             WHERE name LIKE 'transcript%' OR name LIKE 'summary%')
                         + (SELECT count(*) FROM settings WHERE key LIKE 'automatic_%')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
        assert_eq!(left, 0);
        assert_eq!(f.w.setting("theme").unwrap().as_deref(), Some("dark"));
    }

    // The next opening fills the caches, and memory is built again from both sources.
    f.archive.rescan().unwrap();
    f.archive.reindex(&mut f.w).unwrap();
    assert_eq!(f.w.captions(captioned).unwrap()[0].cues[0].text, "話");
    f.put(captioned, &[("水族館", None)], &[]);
    f.put_remote(fetched, "first");
    f.archive.reindex(&mut f.w).unwrap();
    assert_eq!(f.built_items(), BTreeSet::from([captioned, fetched]));
}

#[test]
fn putting_an_item_again_replaces_it_and_keeps_its_vectors_only_for_the_same_stamp() {
    let mut f = Fixture::new();
    let item = f.item(1);
    let rows: Rows = &[("水族館の告知です", None), ("水族館は最高", None)];
    let songs = [song("a", 100.0, 200.0)];
    f.put(item, rows, &songs);
    let stamp = f.stamp(item);
    assert_eq!(
        f.w.memory_stamps(f.channel).unwrap(),
        BTreeMap::from([(item, stamp.clone())])
    );
    assert!(f.w.mark_memory_embedded(item, &stamp, MODEL).unwrap());
    // Vectors of what was read with other Korean do not fit.
    let korean = MemoryStamp {
        korean: Some("ko".into()),
        ..stamp.clone()
    };
    assert!(!f.w.mark_memory_embedded(item, &korean, MODEL).unwrap());
    let before = f.w.item_memory_detail(item).unwrap().unwrap();
    assert_eq!(before.embedded_model.as_deref(), Some(MODEL));
    assert_eq!(before.moments[0].label, "告知");
    assert_eq!(before.terms[0].term, "水族館");
    f.put(item, rows, &songs);
    assert_eq!(f.w.item_memory_detail(item).unwrap(), Some(before));
    assert_eq!(f.rows("memory_lines_fts"), 2);

    f.caption(item, "別の話");
    f.put(item, &[("遊園地", None)], &songs);
    let detail = f.w.item_memory_detail(item).unwrap().unwrap();
    assert_eq!((detail.embedded_model, detail.moments), (None, vec![]));
    assert!(f.found("水族館", &ALL).is_empty());
    assert_eq!(f.found("遊園地", &ALL).len(), 1);
    // Vectors of the rows before it do not fit.
    assert!(!f.w.mark_memory_embedded(item, &stamp, MODEL).unwrap());

    for _ in 0..2 {
        f.w.delete_memory_item(item).unwrap();
        assert_eq!(f.w.item_memory_detail(item).unwrap(), None);
        assert_eq!(f.rows("memory_lines_fts"), 0);
    }
    let (talk, digest) = built(rows, &songs);
    let unknown = MemoryItem {
        item: Item::new("Video", None).id(),
        stamp: &stamp,
        source_kind: MemorySourceKind::AutoCaption,
        songs: &songs,
        remote_songs: &[],
        talk: &talk,
        digest: &digest,
        read_aloud: &[],
    };
    assert!(!f.w.put_memory_item(&unknown).unwrap());
    assert_eq!(f.rows("memory_items"), 0);
}

#[test]
fn words_are_found_in_japanese_and_korean_whatever_their_script() {
    let mut f = Fixture::new();
    let item = f.item(1);
    f.put(
        item,
        &[
            ("昨日ラーメンを食べた", Some("어제 라면을 먹었어")),
            ("それから水族", None),
            ("館に行きました", None),
            ("ＡＢＣ！？", None),
        ],
        &[],
    );
    let found = |query: &str| {
        (f.found(query, &ALL).into_iter())
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
    };
    for query in ["ラーメン", "らーめん", "ﾗｰﾒﾝ", "라면", "食"] {
        assert_eq!(found(query), ["昨日ラーメンを食べた"], "{query}");
    }
    // Split over two rows.
    assert_eq!(found("水族館"), ["それから水族"]);
    assert_eq!(found("abc"), ["ＡＢＣ！？"]);
    assert_eq!(found("!?"), ["ＡＢＣ！？"]);
    // Both words, though in different rows of one chunk.
    assert_eq!(found("ラーメン 行きました"), ["昨日ラーメンを食べた"]);
    for query in ["ラーメン 遊園地", "라면을 食べました", "", "  "] {
        assert!(found(query).is_empty(), "{query}");
    }
}

#[test]
fn letters_with_marks_and_enclosed_letters_are_found() {
    let mut f = Fixture::new();
    let item = f.item(1);
    let [thai, hindi, enclosed] = ["สวัสดีครับ", "नमस्ते दोस्तो", "血液型は🅰です"];
    f.put(item, &[(thai, None), (hindi, None), (enclosed, None)], &[]);
    for (query, line) in [
        ("สวัสดี", thai),
        ("ี", thai),
        ("नमस्ते", hindi),
        ("血液型 🅰", enclosed),
    ] {
        assert_eq!(f.found(query, &ALL), [(item, line.to_owned())], "{query}");
    }
}

#[test]
fn periods_and_songs_narrow_a_search() {
    let mut f = Fixture::new();
    let [old, new, plain] = [1, 19, 20].map(|day| f.item(day));
    let rows: Rows = &[
        ("前置きの話", None),
        ("準備の話", None),
        ("歌詞の話", None),
        ("歌詞の話", None),
        ("感想の話", None),
    ];
    // The song is sung from 20 to 39 seconds.
    f.put(old, rows, &[song("a", 20.0, 39.0)]);
    f.put(new, rows, &[song("b", 20.0, 39.0)]);
    f.put(plain, &[("普通の話", None)], &[]);
    let items = |filter: &SearchFilter| {
        (f.found("話", filter).into_iter())
            .map(|(item, _)| item)
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(items(&ALL), BTreeSet::from([old, new, plain]));
    let week = within(PeriodFilter::LastDays(7));
    assert_eq!(items(&week), BTreeSet::from([new, plain]));
    let march = |year| within(PeriodFilter::Month { year, month: 3 });
    assert_eq!(items(&march(2026)).len(), 3);
    assert!(items(&march(2025)).is_empty());

    let lines = |filter| f.found("話", &filter);
    let line = |text: &str| (old, text.to_owned());
    assert_eq!(
        lines(near("a", SongRelation::AfterSong)),
        [line("感想の話")]
    );
    assert_eq!(
        lines(near("a", SongRelation::BeforeSong)),
        [line("前置きの話")]
    );
    assert_eq!(
        lines(near("a", SongRelation::SameStream)),
        [line("前置きの話"), line("感想の話")]
    );
    assert!(lines(near("c", SongRelation::SameStream)).is_empty());
    let anchored = SearchFilter {
        period: PeriodFilter::LastDays(7),
        ..near("a", SongRelation::AfterSong)
    };
    assert!(lines(anchored).is_empty());
}

#[test]
fn lists_go_by_broadcast_and_leave_hidden_items_out() {
    let mut f = Fixture::new();
    let [first, second, hidden] = [1, 2, 3].map(|day| f.item(day));
    let songs = [song("a", 50.0, 60.0)];
    let rows: Rows = &[
        ("ペンギンとラッコ", None),
        ("ラッコとラッコ", None),
        ("お知らせです", None),
        ("それでは", None),
        ("歌います", None),
        ("歌詞のペンギン", None),
        ("ペンギンの告知", None),
    ];
    f.put(first, rows, &songs);
    f.put(
        second,
        &[("ペンギンの話", None), ("ペンギンとイルカとイルカ", None)],
        &[],
    );
    f.put(hidden, rows, &songs);
    let _ = (f.archive)
        .edit_user_work(hidden, START, &mut f.w, |work| work.hidden = true)
        .unwrap();
    let stamp = f.stamp(second);
    assert!(f.w.mark_memory_embedded(second, &stamp, MODEL).unwrap());

    let overview = f.w.channel_memory_overview(f.channel).unwrap();
    assert_eq!((overview.indexed, overview.embedded), (2, 1));
    let penguin = ChannelTerm {
        term: "ペンギン".into(),
        streams: 2,
        count: 4,
    };
    assert_eq!(overview.terms, [penguin]);

    let streams = |period| (f.w.channel_memory_streams(f.channel, period, today())).unwrap();
    let all = streams(PeriodFilter::All);
    let order: Vec<_> = all.iter().map(|stream| stream.item).collect();
    assert_eq!(order, [second, first]);
    // The word of this broadcast alone comes before the one that both share.
    assert_eq!(all[0].terms[0].term, "イルカ");
    assert_eq!(all[1].terms[0].term, "ラッコ");
    assert!(streams(PeriodFilter::LastDays(7)).is_empty());

    let state = |item, stamp, model: Option<&str>, chunk_count, line_count| MemoryEmbeddingState {
        item,
        stamp,
        embedded_model: model.map(str::to_owned),
        chunk_count,
        line_count,
    };
    assert_eq!(
        f.w.memory_embedding_state(f.channel).unwrap(),
        [
            state(second, stamp, Some(MODEL), 1, 2),
            state(first, f.stamp(first), None, 3, 7),
        ]
    );

    let moments = |filter: &SearchFilter| {
        let filter = SearchFilter {
            moment: Some(MomentKind::Announcement),
            ..filter.clone()
        };
        (f.w.channel_memory_moments(f.channel, &filter, today()))
            .unwrap()
            .into_iter()
            .map(|one| (one.item, one.moment.quote))
            .collect::<Vec<_>>()
    };
    let announced = [(first, "お知らせです".to_owned())];
    assert_eq!(moments(&ALL), announced);
    assert_eq!(moments(&near("a", SongRelation::BeforeSong)), announced);
    assert!(moments(&near("a", SongRelation::AfterSong)).is_empty());
    let peaks = SearchFilter {
        moment: Some(MomentKind::ReactionPeak),
        ..ALL
    };
    let none = f.w.channel_memory_moments(f.channel, &peaks, today());
    assert!(none.unwrap().is_empty());

    let appearances = |filter: &SearchFilter| {
        (f.w.channel_memory_term_appearances(f.channel, "ペンギン", filter, today()))
            .unwrap()
            .into_iter()
            .map(|one| (one.item, one.line_idx))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        appearances(&ALL),
        [(first, 0), (first, 6), (second, 0), (second, 1)]
    );
    assert_eq!(
        appearances(&near("a", SongRelation::AfterSong)),
        [(first, 6)]
    );

    let context = f.w.item_memory_context(first, 50.0, 5.0).unwrap();
    let texts: Vec<_> = (context.iter())
        .map(|(idx, line)| (*idx, line.text.as_str()))
        .collect();
    assert_eq!(texts, [(4, "歌います"), (5, "歌詞のペンギン")]);
    assert!(context[1].1.is_lyric);
}

#[test]
fn a_kind_of_moment_narrows_a_search_before_it_is_ranked() {
    let mut f = Fixture::new();
    let [told, louder] = [1, 2].map(|day| f.item(day));
    // The announcement is at 200 seconds. Rows 10 seconds apart leave it near the last ones only.
    let mut rows = vec![("ペンギン", None); 20];
    rows.push(("ペンギンの告知", None));
    f.put(told, &rows, &[]);
    f.put(louder, &[("ペンギン", None); 200], &[]);
    let announced = SearchFilter {
        moment: Some(MomentKind::Announcement),
        ..ALL
    };
    let search = |filter: &SearchFilter, limit| {
        (f.w)
            .search_memory_lexical(f.channel, "ペンギン", filter, today(), limit)
            .unwrap()
    };
    let streams = |filter| {
        let mut found: Vec<_> = (search(filter, 1).streams.into_iter())
            .map(|stream| stream.item)
            .collect();
        found.sort();
        found
    };
    assert_eq!(streams(&ALL), {
        let mut both = [told, louder];
        both.sort();
        both
    });
    // The limit counts only what the filter keeps.
    let found = search(&announced, 1);
    assert_eq!(found.hits[0].item, told);
    assert_eq!(streams(&announced), [told]);
    let hits = search(&announced, 50).hits;
    assert!(
        hits.iter()
            .all(|hit| hit.item == told && hit.end_s >= 170.0)
    );
    assert!(
        search(&ALL, 500)
            .hits
            .iter()
            .any(|hit| hit.item == told && hit.end_s < 170.0)
    );
    let peaks = SearchFilter {
        moment: Some(MomentKind::ReactionPeak),
        ..ALL
    };
    assert_eq!(search(&peaks, 50), MemorySearch::default());

    let lines: Vec<_> = (f.w)
        .channel_memory_term_appearances(f.channel, "ペンギン", &announced, today())
        .unwrap()
        .into_iter()
        .map(|one| (one.item, one.line_idx))
        .collect();
    assert_eq!(lines, [17, 18, 19, 20].map(|line| (told, line)));
}

#[test]
fn meaning_and_words_search_together() {
    let mut f = Fixture::new();
    let [near, worded, stale] = [1, 2, 3].map(|day| f.item(day));
    let store = VectorStore::new(f.dir.path().join("memory"));
    let mut vectors = Vec::new();
    for (item, seed, text) in [
        (near, 1, "海の生き物"),
        (worded, 2, "水族館"),
        (stale, 3, "古い話"),
    ] {
        let talk = f.put(item, &[("ええと", None), (text, None)], &[]);
        assert_eq!(talk.chunks.len(), 1);
        vectors.push(ItemVectors {
            item,
            chunks: vec![RowVector::new(0, &embedding(seed))],
            lines: vec![
                RowVector::new(0, &embedding(seed + 10)),
                RowVector::new(1, &embedding(seed + 20)),
            ],
        });
    }
    (store.save(f.channel, MODEL, &vectors, &BTreeSet::new())).unwrap();
    for item in [near, worded] {
        let stamp = f.stamp(item);
        assert!(f.w.mark_memory_embedded(item, &stamp, MODEL).unwrap());
    }
    let mut opened = store.open(f.channel).unwrap().unwrap();
    let query = embedding(21);
    let meaning = Meaning {
        vectors: &mut opened,
        query: &query,
    };
    let found =
        f.w.search_memory(f.channel, "水族館", meaning, &ALL, today(), 10)
            .unwrap();
    let hits: Vec<_> = (found.hits.iter())
        .map(|hit| (hit.item, hit.line.text.as_str(), hit.text.as_str()))
        .collect();
    // The store's vectors of the third item are not marked as fitting it.
    assert_eq!(
        hits,
        [
            (near, "海の生き物", "ええと 海の生き物"),
            (worded, "水族館", "ええと 水族館"),
        ]
    );
}

#[test]
fn a_rebuild_drops_gone_and_changed_items_and_keeps_the_rest() {
    let mut f = Fixture::new();
    let [kept, changed, gone] = [1, 2, 3].map(|day| f.item(day));
    for item in [kept, changed, gone] {
        f.put(item, &[("ペンギン", None)], &[]);
    }
    let stamp = f.stamp(kept);
    assert!(f.w.mark_memory_embedded(kept, &stamp, MODEL).unwrap());
    f.caption(changed, "別の話");
    let folder = &f.archive.catalog().items[&gone].folder;
    std::fs::remove_dir_all(f.archive.root().join(folder)).unwrap();
    f.archive.rescan().unwrap();
    f.archive.reindex(&mut f.w).unwrap();

    let stamps = f.w.memory_stamps(f.channel).unwrap();
    assert!(stamps.keys().eq([&kept]));
    let detail = f.w.item_memory_detail(kept).unwrap().unwrap();
    assert_eq!(detail.embedded_model.as_deref(), Some(MODEL));
    assert_eq!(f.found("ペンギン", &ALL), [(kept, "ペンギン".to_owned())]);
    for table in [
        "memory_lines",
        "memory_lines_fts",
        "memory_chunks",
        "memory_terms",
    ] {
        assert_eq!(f.rows(table), 1, "{table}");
    }
}

#[test]
fn vectors_are_made_of_talk_and_forgotten_where_the_store_has_none() {
    let mut f = Fixture::new();
    let item = f.item(1);
    let rows: Rows = &[("ペンギン", None), ("歌詞", None), ("水族館", None)];
    f.put(item, rows, &[song("a", 10.0, 19.0)]);
    let texts = f.w.memory_texts(item).unwrap().unwrap();
    let own = |rows: &[(u32, &str)]| -> Vec<(u32, String)> {
        rows.iter()
            .map(|(at, text)| (*at, (*text).into()))
            .collect()
    };
    assert_eq!(texts.lines, own(&[(0, "ペンギン"), (2, "水族館")]));
    assert_eq!(texts.chunks, own(&[(0, "ペンギン"), (1, "水族館")]));
    let model = |w: &Workspace| w.item_memory_detail(item).unwrap().unwrap().embedded_model;
    assert!((f.w.mark_memory_embedded(item, &texts.stamp, MODEL)).unwrap());
    assert_eq!(model(&f.w).as_deref(), Some(MODEL));
    f.w.forget_memory_vectors(f.channel).unwrap();
    assert_eq!(model(&f.w), None);

    // Another channel's files hold no vectors of an item that moves there.
    assert!((f.w.mark_memory_embedded(item, &texts.stamp, MODEL)).unwrap());
    let other = Channel::new("Other", vec![]);
    let _ = f.archive.create_channel(&other, &mut f.w).unwrap();
    let catalog = f.archive.catalog();
    let (root, from) = (f.archive.root(), &catalog.items[&item].folder);
    let own = &catalog.channels[&f.channel].folder;
    let to = from.replacen(own, &catalog.channels[&other.id()].folder, 1);
    std::fs::create_dir_all(root.join(&to).parent().unwrap()).unwrap();
    std::fs::rename(root.join(from), root.join(&to)).unwrap();
    f.archive.rescan().unwrap();
    f.archive.reindex(&mut f.w).unwrap();
    assert_eq!(f.w.memory_stamps(other.id()).unwrap().len(), 1);
    assert_eq!(model(&f.w), None);
}
