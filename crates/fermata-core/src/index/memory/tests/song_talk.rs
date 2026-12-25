use super::*;
use crate::memory::{MomentKind, ReadAloudMatch};

const ROWS: Rows = &[
    ("歌詞", None),
    ("この曲は思い出の曲", None),
    ("告知です", None),
];

fn sung() -> [SongSpan; 1] {
    [song("a", 0.0, 9.5)]
}

fn talked(t_s: f64, quote: &str, label: &str) -> MemoryMoment {
    MemoryMoment {
        kind: MomentKind::SongTalk,
        t_s,
        label: label.into(),
        quote: quote.into(),
        quote_ko: None,
        song_key: Some("a".into()),
    }
}

fn read(line_idx: u32, end_line_idx: u32, chat_text: &str) -> ReadAloudMatch {
    ReadAloudMatch {
        line_idx,
        end_line_idx,
        chat_t_s: 1.5,
        spoken_t_s: f64::from(line_idx) * 10.0,
        chat_text: chat_text.into(),
        chat_text_ko: Some("ko".into()),
        paid: line_idx == 0,
        is_question: line_idx > 0,
    }
}

impl Fixture {
    fn put_with(
        &mut self,
        item: ItemId,
        stamp: &MemoryStamp,
        source_kind: MemorySourceKind,
        rows: Rows,
        read_aloud: &[ReadAloudMatch],
        known: &[MemoryMoment],
    ) {
        let songs = sung();
        let (talk, mut digest) = built(rows, &songs);
        digest.moments.extend_from_slice(known);
        let new = MemoryItem {
            item,
            stamp,
            source_kind,
            songs: &songs,
            talk: &talk,
            digest: &digest,
            read_aloud,
        };
        assert!(self.w.put_memory_item(&new).unwrap());
    }

    fn moments_of(&self, item: ItemId, kind: MomentKind) -> Vec<MemoryMoment> {
        let detail = self.w.item_memory_detail(item).unwrap().unwrap();
        (detail.moments.into_iter())
            .filter(|one| one.kind == kind)
            .collect()
    }

    fn song_talk_model(&self) -> Option<String> {
        let state = self.w.memory_song_talk_state(self.channel).unwrap();
        state[0].song_talk_model.clone()
    }
}

#[test]
fn a_schema_35_workspace_keeps_its_memory_and_gains_the_new_tables() {
    let mut f = Fixture::new();
    f.w.db
        .execute_batch(
            "DROP TABLE memory_lines_fts; DROP TABLE memory_lines; DROP TABLE memory_chunks;
             DROP TABLE memory_moments; DROP TABLE memory_terms; DROP TABLE memory_read_aloud;
             DROP TABLE memory_items; DROP TABLE memory_remote_cache;",
        )
        .unwrap();
    f.w.db
        .execute_batch(include_str!("../../fixtures/memory-35.sql"))
        .unwrap();
    let path = f.dir.path().join("workspace.db");
    let item: ItemId = "3d8f0a21-5e4b-4c7f-8a32-8b9d6e1f4c53".parse().unwrap();
    for _ in 0..2 {
        f.w = Workspace::open(&path).unwrap();
        let detail = f.w.item_memory_detail(item).unwrap().unwrap();
        assert_eq!(detail.embedded_model.as_deref(), Some(MODEL));
        assert_eq!(detail.moments[0].kind, MomentKind::Announcement);
        assert!(detail.read_aloud.is_empty());
    }
    assert_eq!(f.w.remote_caption_cache(item).unwrap(), None);
    let (stamp, lines, _) = f.w.memory_song_talk_inputs(item).unwrap().unwrap();
    assert_eq!(lines[0].text, "話");
    // Older rules built it, so it is built again.
    assert!(!stamp.matches_transcript("transcript"));
    let found = [talked(5.0, "話", "사연")];
    assert!(
        f.w.save_memory_song_talks(item, &stamp, "gemma", &found)
            .unwrap()
    );
    assert_eq!(f.moments_of(item, MomentKind::SongTalk), found);
    let columns = |w: &Workspace| -> Vec<String> {
        w.db.prepare("SELECT name FROM pragma_table_info('memory_items')")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let new = Workspace::open(f.dir.path().join("new.db")).unwrap();
    assert_eq!(columns(&f.w), columns(&new));
}

#[test]
fn read_chat_is_kept_with_its_item_and_found_by_the_lines_that_read_it() {
    let mut f = Fixture::new();
    let item = f.item(1);
    let stamp = f.stamp(item);
    let all = [read(0, 1, "最初"), read(2, 2, "次は何")];
    let kind = MemorySourceKind::Transcript;
    f.put_with(item, &stamp, kind, ROWS, &all, &[]);
    assert_eq!(
        f.w.item_memory_detail(item).unwrap().unwrap().read_aloud,
        all
    );
    let near = |center_s| {
        f.w.item_memory_context_read_aloud(item, center_s, 2.0)
            .unwrap()
    };
    // The second line of the first one reaches from 10 to 19 seconds.
    assert_eq!(near(15.0), all[..1]);
    assert_eq!(near(25.0), all[1..]);
    assert_eq!(near(19.5), all);
    assert!(near(60.0).is_empty());
    f.put_with(item, &stamp, kind, ROWS, &all[1..], &[]);
    let detail = f.w.item_memory_detail(item).unwrap().unwrap();
    assert_eq!(detail.read_aloud, all[1..]);
    f.w.delete_memory_item(item).unwrap();
    assert_eq!(f.rows("memory_read_aloud"), 0);
}

#[test]
fn song_talk_is_saved_only_for_the_stamp_it_was_read_with() {
    let mut f = Fixture::new();
    let [item, plain] = [1, 2].map(|day| f.item(day));
    f.put(plain, &[("普通の話", None)], &[]);
    let stamp = f.stamp(item);
    let read_aloud = [read(2, 2, "次は何")];
    let kind = MemorySourceKind::Transcript;
    f.put_with(item, &stamp, kind, ROWS, &read_aloud, &[]);
    let state = |f: &Fixture| f.w.memory_song_talk_state(f.channel).unwrap();
    let unread = MemorySongTalkState {
        item,
        stamp: stamp.clone(),
        song_talk_model: None,
    };
    // Nothing was said after a song in the other one.
    assert_eq!(state(&f), std::slice::from_ref(&unread));
    let (read_with, lines, read) = f.w.memory_song_talk_inputs(item).unwrap().unwrap();
    assert_eq!((read_with, read), (stamp.clone(), read_aloud.to_vec()));
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[1].after_song.as_deref(), Some("a"));
    let absent = Item::new("Video", None).id();
    assert!(f.w.memory_song_talk_inputs(absent).unwrap().is_none());

    let first = [
        talked(10.0, "この曲は思い出の曲", "추억"),
        talked(20.0, "告知です", "다른 말"),
    ];
    let mut save = |stamp: &MemoryStamp, moments: &[MemoryMoment]| {
        (f.w.save_memory_song_talks(item, stamp, "gemma", moments)).unwrap()
    };
    let other = MemoryStamp {
        inputs: "other".into(),
        ..stamp.clone()
    };
    assert!(!save(&other, &first));
    assert!(save(&stamp, &first));
    assert!(!save(&other, &[]));
    assert_eq!(f.moments_of(item, MomentKind::SongTalk), first);
    // The rest of the moments stay.
    assert_eq!(f.moments_of(item, MomentKind::Announcement).len(), 1);
    assert_eq!(f.song_talk_model().as_deref(), Some("gemma"));
    let saved = |f: &mut Fixture, moments: &[MemoryMoment]| {
        (f.w.save_memory_song_talks(item, &stamp, "gemma", moments)).unwrap()
    };
    assert!(saved(&mut f, &first[..1]));
    assert_eq!(f.moments_of(item, MomentKind::SongTalk), first[..1]);
    // Read, and nothing found.
    assert!(saved(&mut f, &[]));
    assert!(f.moments_of(item, MomentKind::SongTalk).is_empty());
    assert_eq!(f.song_talk_model().as_deref(), Some("gemma"));
}

#[test]
fn new_korean_keeps_song_talk_and_other_sources_drop_it() {
    let mut f = Fixture::new();
    let item = f.item(1);
    let stamp = f.stamp(item);
    let kind = MemorySourceKind::Transcript;
    f.put_with(item, &stamp, kind, ROWS, &[], &[]);
    let found = talked(10.0, "この曲は思い出の曲", "추억");
    let save = |f: &mut Fixture| {
        let found = std::slice::from_ref(&found);
        assert!((f.w.save_memory_song_talks(item, &stamp, "gemma", found)).unwrap());
        assert!(f.w.mark_memory_embedded(item, &stamp, MODEL).unwrap());
    };
    save(&mut f);
    let korean = MemoryStamp {
        korean: Some("ko".into()),
        ..stamp.clone()
    };
    let rows: Rows = &[
        ("歌詞", None),
        ("この曲は思い出の曲", Some("추억의 곡이에요")),
        ("告知です", None),
    ];
    f.put_with(item, &korean, kind, rows, &[], &[]);
    let translated = MemoryMoment {
        quote_ko: Some("추억의 곡이에요".into()),
        ..found.clone()
    };
    assert_eq!(f.moments_of(item, MomentKind::SongTalk), [translated]);
    assert_eq!(f.moments_of(item, MomentKind::Announcement).len(), 1);
    assert_eq!(f.song_talk_model().as_deref(), Some("gemma"));
    // Vectors hold the Korean too, so they are made again.
    let detail = f.w.item_memory_detail(item).unwrap().unwrap();
    assert_eq!(detail.embedded_model, None);

    let other = MemoryStamp {
        inputs: "other songs".into(),
        ..stamp.clone()
    };
    f.put_with(item, &other, kind, rows, &[], &[]);
    assert!(f.moments_of(item, MomentKind::SongTalk).is_empty());
    assert_eq!(f.song_talk_model(), None);
}

#[test]
fn the_overview_counts_sources_questions_and_song_talk_of_shown_items() {
    let mut f = Fixture::new();
    let kinds = [
        MemorySourceKind::Transcript,
        MemorySourceKind::PublisherCaption,
        MemorySourceKind::AutoCaption,
        MemorySourceKind::RemoteCaption,
        MemorySourceKind::Transcript,
    ];
    let mut last = None;
    for (day, kind) in (1..).zip(kinds) {
        let item = f.item(day);
        let stamp = f.stamp(item);
        let asked = MemoryMoment {
            kind: MomentKind::Qa,
            ..talked(10.0, "答え", "質問")
        };
        let known = [asked.clone(), asked, talked(10.0, "話", "사연")];
        f.put_with(item, &stamp, kind, ROWS, &[], &known);
        last = Some(item);
    }
    let _ = (f.archive)
        .edit_user_work(last.unwrap(), START, &mut f.w, |work| work.hidden = true)
        .unwrap();
    let overview = f.w.channel_memory_overview(f.channel).unwrap();
    let sources = overview.sources;
    assert_eq!(
        (sources.transcript, sources.caption, sources.remote_caption),
        (1, 2, 1)
    );
    assert_eq!((overview.qa_count, overview.song_talk_count), (8, 4));
}
