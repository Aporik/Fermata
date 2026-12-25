mod queue;
mod rag;
mod remote;
mod song_talk;

use std::fs;
use std::time::{Duration, Instant};

use fermata_core::MediaKind;
use fermata_core::archive::music::{Observation, Snapshot, SourceKind};
use fermata_core::archive::{
    self, Archive, Attachment, AttachmentKind, Channel, EditSegment, GeneratedTranscript, Item,
    Origin, Published, Segment, SourceId, SpeechModel, TranscriptEdits, TranscriptSpan, VersionId,
};
use fermata_core::memory::{MemorySourceKind, MemoryStamp, MomentKind, SongAnchor, SongRelation};
use fermata_core::music::On;
use jiff::civil::date;

use super::indexer::MemoryIndexStage;
use super::sync::{Depth, Korean, ReadKorean, sync};
use super::*;
use crate::chat::tests::say;
use crate::language::embedder;
use crate::language::jobs::tests::Fixture as Summarized;
use crate::media::{Library, lock};

struct Fixture {
    library: Arc<Library>,
    channel: ChannelId,
    item: ItemId,
    version: VersionId,
    dir: tempfile::TempDir,
}

const CAPTIONS: &str = "WEBVTT

00:00:10.000 --> 00:00:14.000
皆さん水族館に行きました

00:01:05.000 --> 00:01:09.000
ラララ

00:05:02.000 --> 00:05:06.000
新しいグッズの告知です

00:11:00.000 --> 00:19:00.000
のんびり雑談
";

/// A download of March 2, 2026 with an automatic caption file, chat and a setlist comment.
fn fixture() -> Fixture {
    let chat: Vec<String> = (0..8)
        .map(|n| say(&format!("m{n}"), 12_000 + n * 100))
        .collect();
    fixture_with(&chat, "1:00 Sora / Kumo\n6:30 Ame / Kumo")
}

fn fixture_with(chat: &[String], comment: &str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = fermata_core::index::Workspace::open(dir.path().join("index.db")).unwrap();
    let channel = Channel::new("Creator", vec![]);
    let _: archive::Saved = archive.create_channel(&channel, &mut workspace).unwrap();
    let mut item = Item::new("Night", Some(SourceId::youtube("video")));
    item.duration = Some(1_200);
    item.published = Some(Published::Day {
        on: date(2026, 3, 2),
    });
    let media = archive
        .stage_media(MediaKind::Video, Origin::Download)
        .unwrap();
    fs::write(media.path(), b"payload").unwrap();
    let staged = [
        (
            AttachmentKind::AutomaticCaptions("ja".into()),
            "v.ja.vtt",
            CAPTIONS.to_owned(),
        ),
        (
            AttachmentKind::LiveChat,
            "live_chat.json",
            chat.join("\n") + "\n",
        ),
    ]
    .map(|(kind, file, text)| {
        let staged = archive
            .stage_attachment(Attachment {
                file: file.into(),
                kind,
                chat: None,
            })
            .unwrap();
        fs::write(staged.path(), text).unwrap();
        staged
    });
    let _: archive::Saved = archive
        .create_item(channel.id(), &item, Some(&media), &staged, &mut workspace)
        .unwrap();
    let seen = Observation::Seen {
        snapshot: Snapshot {
            kind: SourceKind::Comment,
            id: "c1".into(),
            text: comment.into(),
            stamps: Vec::new(),
            author_handle: None,
            author_channel_id: None,
            observed: Timestamp::UNIX_EPOCH,
        },
        pinned: true,
        uploader: false,
    };
    let _: archive::Saved = archive
        .save_setlist_sources(item.id(), [seen], &mut workspace)
        .unwrap();
    let version = media.version().id;
    drop((staged, media, workspace));
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    Fixture {
        library: Arc::new(library),
        channel: channel.id(),
        item: item.id(),
        version,
        dir,
    }
}

fn no_korean(_: ItemId, _: On) -> Korean {
    None
}

impl Fixture {
    fn sync(&self, korean: &ReadKorean) {
        assert_eq!(
            sync(&self.library, self.channel, korean, Depth::Korean, || true),
            Ok(true)
        );
    }

    fn transcribe(&self, rows: &[(f64, f64, &str)]) {
        let now = Timestamp::now();
        let model = SpeechModel {
            name: "test".into(),
            version: 1,
        };
        let mut transcript = GeneratedTranscript::new(self.item, model, self.version, now, now);
        transcript.segments = (rows.iter())
            .map(|&(start, end, text)| Segment::new(TranscriptSpan::new(start, end, None), text))
            .collect();
        let mut archive = lock(&self.library.archive);
        let _: archive::Saved = archive
            .save_generated_transcript(&transcript, &mut lock(&self.library.workspace))
            .unwrap();
    }

    fn stamp(&self) -> MemoryStamp {
        let stamps = lock(&self.library.workspace).memory_stamps(self.channel);
        stamps.unwrap()[&self.item].clone()
    }

    fn detail(&self) -> ItemMemoryDetail {
        view::detail(&self.library, self.item, utc())
            .unwrap()
            .unwrap()
    }

    fn search(
        &self,
        embedder: &Embedder,
        query: &str,
        filter: &SearchFilter,
    ) -> MemorySearchResults {
        let turn = embedder.next_search();
        view::search(
            &self.library,
            embedder,
            self.channel,
            query,
            filter,
            utc(),
            &turn,
        )
        .unwrap()
    }

    fn context(&self, center_s: f64, window_s: f64) -> MemoryContext {
        view::context(&self.library, self.item, center_s, window_s).unwrap()
    }

    fn korean(&self) -> Vec<Option<String>> {
        let lines = self.context(0.0, 1_000.0).lines;
        lines.into_iter().map(|one| one.line.text_ko).collect()
    }

    /// Another item of a day in February 2026 that says `text`.
    fn another(&self, day: i8, text: &str) -> ItemId {
        let mut item = Item::new("Day", None);
        item.published = Some(Published::Day {
            on: date(2026, 2, day),
        });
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

    /// Runs SQL on the Workspace behind the app's back.
    fn sql(&self, sql: &str) {
        change(&self.library, &self.dir, sql);
    }

    fn embedded(&self, item: ItemId) -> Option<String> {
        let memory = lock(&self.library.workspace).item_memory_detail(item);
        memory.unwrap().unwrap().embedded_model
    }
}

fn change(library: &Library, dir: &tempfile::TempDir, sql: &str) {
    let id = lock(&library.archive).id();
    let path = dir.path().join("workspaces").join(format!("{id}.sqlite"));
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(sql).unwrap();
}

/// Tools whose models and fetches are not to be used.
fn tools(library: &Arc<Library>, embedder: Embedder) -> Tools {
    Tools {
        library: library.clone(),
        embedder: Arc::new(embedder),
        korean: Arc::new(no_korean),
        talker: Arc::new(song_talk::Nobody),
        rag: Arc::new(rag::Nobody),
        remotes: remote::nothing(),
    }
}

fn utc() -> Today {
    today(0).unwrap()
}

#[test]
fn a_channel_is_read_and_searched_without_a_model() {
    let f = fixture();
    f.sync(&no_korean);
    let (library, channel) = (&f.library, f.channel);
    let models = tempfile::tempdir().unwrap();
    let tools = tools(library, Embedder::new(models.path()));
    let embedder = &*tools.embedder;

    let work = Work::of(&MemoryIndexer::default(), &tools, channel);
    let overview = view::overview(library, channel, utc(), work).unwrap();
    assert_eq!(overview.uncached_remote, 0);
    assert_eq!(overview.fetching, Default::default());
    assert_eq!((overview.total_items, overview.memory.indexed), (1, 1));
    let sora = overview
        .available_songs
        .iter()
        .find(|song| song.title == "Sora");
    let sora = sora.unwrap();
    assert_eq!((sora.artist.as_deref(), sora.count), (Some("Kumo"), 1));
    assert_eq!(overview.available_songs.len(), 2);
    let month = &overview.available_months[0];
    assert_eq!((month.year, month.month, month.count), (2026, 3, 1));
    assert!(matches!(
        overview.embedding_model,
        EmbeddingModelState::NotInstalled { .. }
    ));

    let march = PeriodFilter::Month {
        year: 2026,
        month: 3,
    };
    let streams = view::streams(library, channel, march, utc()).unwrap();
    let info = &streams[0].info;
    assert_eq!(
        (info.title.as_str(), info.date.as_deref()),
        ("Night", Some("2026-03-02"))
    );
    assert_eq!(
        (info.has_media, info.representative_version),
        (true, Some(f.version))
    );
    assert_eq!(info.duration_seconds, Some(1_200.0));
    let keys = overview.available_songs.iter().map(|song| &song.key);
    assert!(
        streams[0]
            .songs
            .iter()
            .eq(keys.collect::<std::collections::BTreeSet<_>>())
    );
    let week = PeriodFilter::LastDays(7);
    let later = Today {
        date: date(2026, 4, 1),
        ..utc()
    };
    assert!(
        view::streams(library, channel, week, later)
            .unwrap()
            .is_empty()
    );

    // The chat burst and the announcement, with the song that came before it.
    let detail = f.detail();
    let moments: Vec<_> = (detail.moments.iter())
        .map(|one| (one.moment.kind, one.moment.t_s, one.song_title.as_deref()))
        .collect();
    assert_eq!(
        moments,
        [
            (MomentKind::ReactionPeak, 10.0, None),
            (MomentKind::Announcement, 302.0, Some("Sora")),
        ]
    );
    assert_eq!(detail.moments[0].moment.label, "8");
    let songs: Vec<_> = detail
        .songs
        .iter()
        .map(|song| (song.title.as_str(), song.start_s))
        .collect();
    assert_eq!(songs, [("Sora", 60.0), ("Ame", 390.0)]);
    assert_eq!(detail.source_kind, Some(MemorySourceKind::AutoCaption));
    assert!(detail.overview.is_empty() && detail.segments.is_empty());

    let lyrics: Vec<_> = f
        .context(0.0, 1_000.0)
        .lines
        .iter()
        .map(|one| one.line.is_lyric)
        .collect();
    assert_eq!(lyrics, [false, true, false, false]);

    let sung = |center, window| -> Vec<_> {
        let songs = f.context(center, window).songs;
        songs.into_iter().map(|song| song.title).collect()
    };
    // Without heard singing a song counts for 240 seconds from its start.
    assert_eq!(sung(299.0, 10.0), ["Sora"]);
    assert_eq!(sung(345.0, 45.0), ["Sora", "Ame"]);
    assert_eq!(sung(340.0, 20.0), [""; 0]);
    assert_eq!(sung(50.0, 9.0), [""; 0]);

    let found = f.search(embedder, "告知", &SearchFilter::default());
    assert!(!found.semantic);
    assert_eq!(found.hits[0].hit.line.start_s, 302.0);
    assert_eq!(found.hits[0].song_title.as_deref(), Some("Sora"));
    assert_eq!(found.hits[0].info.title, "Night");
    assert_eq!(found.streams[0].stream.cells.len(), 3);
    assert!(
        f.search(embedder, "ラララ", &SearchFilter::default())
            .hits
            .is_empty()
    );
    let after = SearchFilter {
        period: PeriodFilter::All,
        anchor: Some(SongAnchor {
            song_key: sora.key.clone(),
            relation: SongRelation::AfterSong,
        }),
        moment: None,
    };
    assert_eq!(f.search(embedder, "告知", &after).hits.len(), 1);
    assert!(f.search(embedder, "水族館", &after).hits.is_empty());
    let only = |kind| SearchFilter {
        moment: Some(kind),
        ..SearchFilter::default()
    };
    let at = |kind| f.search(embedder, "水族館", &only(kind));
    assert_eq!(at(MomentKind::ReactionPeak).hits.len(), 1);
    assert!(at(MomentKind::Announcement).hits.is_empty());

    let all = SearchFilter::default();
    let announced = only(MomentKind::Announcement);
    let moments = view::moments(library, channel, &announced, utc()).unwrap();
    assert_eq!(moments.len(), 1);
    assert_eq!(moments[0].moment.moment.label, "告知");
    let said = view::appearances(library, channel, "グッズ", &all, utc()).unwrap();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].song_title.as_deref(), Some("Sora"));
    assert!(!library.memory_dir.exists());
    assert_eq!(fs::read_dir(models.path()).unwrap().count(), 0);
}

#[test]
fn only_changed_items_are_built_again_from_the_better_source() {
    let f = fixture();
    f.sync(&no_korean);
    let captions = f.stamp();
    f.sync(&no_korean);
    assert_eq!(f.stamp(), captions);

    f.transcribe(&[(10.0, 14.0, "水族館です"), (20.0, 22.0, "魚がいた")]);
    f.sync(&no_korean);
    assert_eq!(f.detail().source_kind, Some(MemorySourceKind::Transcript));
    let transcript = f.stamp();
    assert_ne!(transcript, captions);

    // Korean is read of what was watched, and stays while no model can tell.
    let korean = |_, on| {
        assert_eq!(on, On::Item);
        Some(vec![(19.0, 22.0, "물고기가 있었다".to_owned())])
    };
    f.sync(&korean);
    assert_eq!(f.stamp(), transcript);
    lock(&f.library.workspace)
        .set_position(f.item, 5.0)
        .unwrap();
    f.sync(&korean);
    let translated = f.stamp();
    assert_eq!(f.korean(), [None, Some("물고기가 있었다".to_owned())]);
    f.sync(&no_korean);
    assert_eq!(f.stamp(), translated);

    // Hidden items keep their memory out of sight.
    let _ = crate::user::hidden::hide(&f.library, f.item, true).unwrap();
    f.sync(&no_korean);
    assert_eq!(f.stamp(), translated);
    let all = PeriodFilter::All;
    assert!(
        view::streams(&f.library, f.channel, all, utc())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_saved_summary_is_shown_and_its_topics_become_moments() {
    let f = Summarized::with_sound(5);
    f.segments(&[(2.0, 4.0, "こんにちは")]);
    let channel = lock(&f.library.archive).catalog().items[&f.item].owner;
    let sync = || {
        assert_eq!(
            sync(&f.library, channel, &no_korean, Depth::Korean, || true),
            Ok(true)
        )
    };
    let detail = || view::detail(&f.library, f.item, utc()).unwrap().unwrap();
    sync();
    assert!(detail().moments.is_empty() && detail().overview.is_empty());
    f.publish();
    sync();
    let detail = detail();
    assert_eq!(detail.overview, ["인사한다.", "소개한다."]);
    assert_eq!(
        (
            detail.topics[0].label.as_str(),
            &detail.topics[0].segments[..]
        ),
        ("인사", &[1][..])
    );
    let segment = &detail.segments[0];
    assert_eq!((segment.heading.as_str(), segment.start_s), ("인사", 2.0));
    assert_eq!(
        (
            segment.sentences[0].text.as_str(),
            segment.sentences[0].start_s
        ),
        ("인사한다.", 2.0)
    );
    let moment = &detail.moments[0].moment;
    assert_eq!((moment.kind, moment.t_s), (MomentKind::SummaryTopic, 2.0));
}

#[test]
fn an_archive_that_is_away_keeps_its_memory() {
    let f = fixture();
    f.sync(&no_korean);
    let stamp = f.stamp();
    let root = lock(&f.library.archive).root().to_owned();
    let away = root.with_file_name("away");
    // Windows keeps a folder with an open lock from moving, so the marker leaves instead.
    let marker = root.join("archive.json");
    fs::rename(&marker, &away).unwrap();
    assert!(!f.library.refresh_connection());
    f.sync(&no_korean);
    assert_eq!(f.stamp(), stamp);

    // What has no memory yet is built from the Workspace, and again once the Archive is back.
    lock(&f.library.workspace)
        .delete_memory_item(f.item)
        .unwrap();
    f.sync(&no_korean);
    assert_ne!(f.stamp(), stamp);
    assert_eq!(f.detail().moments.len(), 1);
    fs::rename(&away, &marker).unwrap();
    assert!(f.library.refresh_connection());
    f.sync(&no_korean);
    assert_eq!(f.stamp(), stamp);
    assert_eq!(f.detail().moments.len(), 2);
}

fn settled(indexer: &MemoryIndexer, channel: ChannelId) -> indexer::MemoryIndexProgress {
    let start = Instant::now();
    loop {
        let progress = indexer.progress(channel);
        if !progress.running {
            return progress;
        }
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::park_timeout(Duration::from_millis(10));
    }
}

#[test]
fn indexing_gives_vectors_that_a_search_by_meaning_uses() {
    let f = fixture();
    let (_kept, embedder) = embedder::tests::working();
    let tools = tools(&f.library, embedder);
    let indexer = Arc::new(MemoryIndexer::default());
    // An overview alone never starts the model.
    indexer.refresh(&tools, f.channel).unwrap();
    assert!(!indexer.progress(f.channel).running);
    let all = SearchFilter::default();
    assert!(!f.search(&tools.embedder, "ocean", &all).semantic);

    indexer.start(&tools, f.channel, Effort::Full);
    let progress = settled(&indexer, f.channel);
    assert_eq!(progress.stage, MemoryIndexStage::SongTalk);
    assert_eq!(
        (progress.total, progress.done, progress.error),
        (1, 1, None)
    );
    assert_eq!(f.embedded(f.item).as_deref(), Some(tools.embedder.model()));
    let found = f.search(&tools.embedder, "ocean", &all);
    assert!(found.semantic && !found.hits.is_empty());

    // Words answer while the model is at documents.
    let (_busy_kept, busy) = embedder::tests::busy();
    let start = Instant::now();
    let found = f.search(&busy, "告知", &all);
    assert!(!found.semantic && !found.hits.is_empty());
    assert!(start.elapsed() < Duration::from_secs(5));

    indexer.start(&tools, f.channel, Effort::Full);
    assert_eq!(settled(&indexer, f.channel).total, 0);

    // Deleted files are noticed, and made again.
    fs::remove_dir_all(&f.library.memory_dir).unwrap();
    assert!(!f.search(&tools.embedder, "告知", &all).semantic);
    indexer.start(&tools, f.channel, Effort::Full);
    assert_eq!(settled(&indexer, f.channel).done, 1);
    assert!(f.search(&tools.embedder, "ocean", &all).semantic);

    indexer.start(&tools, f.channel, Effort::Full);
    indexer.cancel(f.channel);
    settled(&indexer, f.channel);
    f.library.jobs.stop();
    f.library.jobs.join();
    indexer.start(&tools, f.channel, Effort::Full);
    assert!(!indexer.progress(f.channel).running);
}

#[test]
fn asking_for_an_index_reads_saved_korean_without_the_embedding_model() {
    let f = fixture();
    f.sync(&no_korean);
    lock(&f.library.workspace)
        .set_position(f.item, 5.0)
        .unwrap();
    let models = tempfile::tempdir().unwrap();
    let tools = Tools {
        korean: Arc::new(|_, _| Some(vec![(10.0, 14.0, "수족관에 갔어요".to_owned())])),
        ..tools(&f.library, Embedder::new(models.path()))
    };
    let indexer = Arc::new(MemoryIndexer::default());
    indexer.start(&tools, f.channel, Effort::Full);
    let progress = settled(&indexer, f.channel);
    assert_eq!((progress.total, progress.error), (0, None));
    assert_eq!(f.korean()[0].as_deref(), Some("수족관에 갔어요"));
    let found = f.search(&tools.embedder, "수족관", &SearchFilter::default());
    assert!(!found.semantic && found.hits.len() == 1);
    assert_eq!(fs::read_dir(models.path()).unwrap().count(), 0);
}

#[test]
fn vectors_that_finished_before_an_error_are_kept() {
    let f = fixture();
    let rows: Vec<_> = (0..30)
        .map(|n| (f64::from(n) * 10.0, f64::from(n) * 10.0 + 9.0, "話"))
        .collect();
    f.transcribe(&rows);
    // The newest is embedded first, and its save leaves the next small one unsaved for a while.
    let small = f.another(2, "水族館");
    let broken = f.another(1, "遊園地");
    f.sync(&no_korean);
    f.sql(&format!(
        "UPDATE memory_chunks SET idx = -1 WHERE item = '{broken}'"
    ));
    let (_kept, embedder) = embedder::tests::working();
    let tools = tools(&f.library, embedder);
    let indexer = Arc::new(MemoryIndexer::default());
    indexer.start(&tools, f.channel, Effort::Full);
    let progress = settled(&indexer, f.channel);
    assert_eq!((progress.total, progress.done), (3, 2));
    assert!(progress.error.is_some());
    assert!(f.embedded(small).is_some());
    assert_eq!(f.embedded(broken), None);
}
