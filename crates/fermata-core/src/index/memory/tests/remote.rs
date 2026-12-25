use super::*;
use crate::archive::SourceId;
use crate::memory::{RemoteCacheStatus, RemoteCaptionCache, RemoteComment};
use crate::transcripts::captions::Cue;

fn fetched(item: ItemId, stamp: &str) -> RemoteCaptionCache {
    RemoteCaptionCache {
        item,
        video_id: "video".into(),
        fetched_at: "2026-03-20T00:00:00Z".into(),
        status: RemoteCacheStatus::Ok,
        source_kind: Some(MemorySourceKind::AutoCaption),
        language: Some("ja".into()),
        cues: vec![Cue {
            start: 0.1,
            end: 2.25,
            text: "ペンギン\nの話".into(),
        }],
        comments: vec![RemoteComment {
            id: "comment".into(),
            text: "1:00 猫の話".into(),
            author: Some("@viewer".into()),
            pinned: true,
            uploader: false,
            is_chapters: false,
        }],
        stamp: stamp.into(),
    }
}

fn missing(item: ItemId, status: RemoteCacheStatus) -> RemoteCaptionCache {
    RemoteCaptionCache {
        status,
        source_kind: None,
        language: None,
        cues: Vec::new(),
        comments: Vec::new(),
        ..fetched(item, "none")
    }
}

impl Fixture {
    /// An item that the Archive has no transcript of.
    fn online(&mut self) -> ItemId {
        let item = Item::new("Video", None);
        let _ = (self.archive)
            .create_item(self.channel, &item, None, &[], &mut self.w)
            .unwrap();
        item.id()
    }

    fn put_remote(&mut self, item: ItemId, stamp: &str) {
        let stamp = MemoryStamp::new(MemoryStamp::remote(stamp), "songs".into(), None);
        let (talk, digest) = built(&[("ペンギン", None)], &[]);
        let new = MemoryItem {
            item,
            stamp: &stamp,
            source_kind: MemorySourceKind::RemoteCaption,
            songs: &[],
            talk: &talk,
            digest: &digest,
            read_aloud: &[],
        };
        assert!(self.w.put_memory_item(&new).unwrap());
    }

    fn built_items(&self) -> BTreeSet<ItemId> {
        let stamps = self.w.memory_stamps(self.channel).unwrap();
        stamps.into_keys().collect()
    }
}

#[test]
fn fetched_captions_are_kept_replaced_and_deleted() {
    let mut f = Fixture::new();
    let [item, gone] = [f.online(), f.online()];
    assert_eq!(f.w.remote_caption_cache(item).unwrap(), None);
    let first = fetched(item, "first");
    f.w.put_remote_caption_cache(&first).unwrap();
    assert_eq!(f.w.remote_caption_cache(item).unwrap(), Some(first));
    let none = missing(item, RemoteCacheStatus::NoCaptions);
    f.w.put_remote_caption_cache(&none).unwrap();
    assert_eq!(f.w.remote_caption_cache(item).unwrap(), Some(none));
    let private = missing(gone, RemoteCacheStatus::Unavailable);
    f.w.put_remote_caption_cache(&private).unwrap();
    let stamps = |f: &Fixture, channel| f.w.channel_remote_cache_stamps(channel).unwrap();
    assert_eq!(
        stamps(&f, f.channel),
        BTreeMap::from([
            (item, (RemoteCacheStatus::NoCaptions, "none".to_owned())),
            (gone, (RemoteCacheStatus::Unavailable, "none".to_owned())),
        ])
    );
    assert!(stamps(&f, Channel::new("Other", vec![]).id()).is_empty());
    for _ in 0..2 {
        f.w.delete_remote_caption_cache(item).unwrap();
        assert_eq!(f.w.remote_caption_cache(item).unwrap(), None);
    }
    assert!(stamps(&f, f.channel).keys().eq([&gone]));
}

#[test]
fn a_rebuild_keeps_memory_of_fetched_captions_until_the_archive_has_a_transcript() {
    let mut f = Fixture::new();
    let [kept, transcribed, refetched, uncached, failed, removed] =
        std::array::from_fn(|_| f.online());
    let all = [kept, transcribed, refetched, uncached, failed, removed];
    for item in all {
        f.w.put_remote_caption_cache(&fetched(item, "first"))
            .unwrap();
        f.put_remote(item, "first");
    }
    f.archive.reindex(&mut f.w).unwrap();
    assert_eq!(f.built_items(), BTreeSet::from(all));

    f.transcribe(transcribed, "話");
    f.w.put_remote_caption_cache(&fetched(refetched, "second"))
        .unwrap();
    f.w.delete_remote_caption_cache(uncached).unwrap();
    f.w.put_remote_caption_cache(&RemoteCaptionCache {
        stamp: "first".into(),
        ..missing(failed, RemoteCacheStatus::Unavailable)
    })
    .unwrap();
    let folder = &f.archive.catalog().items[&removed].folder;
    std::fs::remove_dir_all(f.archive.root().join(folder)).unwrap();
    f.archive.rescan().unwrap();
    f.archive.reindex(&mut f.w).unwrap();
    assert_eq!(f.built_items(), BTreeSet::from([kept]));
    assert_eq!(f.w.remote_caption_cache(removed).unwrap(), None);
    assert!(f.w.remote_caption_cache(kept).unwrap().is_some());

    // What the Archive has now is what counts, though the fetched captions are still there.
    f.put_remote(transcribed, "first");
    f.archive.reindex(&mut f.w).unwrap();
    assert_eq!(f.built_items(), BTreeSet::from([kept]));
    f.put(transcribed, &[("ラッコ", None)], &[]);
    f.archive.reindex(&mut f.w).unwrap();
    assert_eq!(f.built_items(), BTreeSet::from([kept, transcribed]));
    let sources = f.w.channel_memory_overview(f.channel).unwrap().sources;
    assert_eq!(
        (sources.transcript, sources.caption, sources.remote_caption),
        (1, 0, 1)
    );
    let comments = f.w.remote_comments(&all).unwrap();
    assert_eq!(
        comments,
        BTreeMap::from([(kept, fetched(kept, "").comments)])
    );
}

#[test]
fn videos_to_fetch_are_shown_ones_with_neither_captions_nor_an_answer() {
    let mut f = Fixture::new();
    let mut video = |id: &str, day: i8, source: Option<SourceId>| {
        let mut item = Item::new(id, source);
        item.published = Some(Published::Day {
            on: date(2026, 3, day),
        });
        let _ = (f.archive)
            .create_item(f.channel, &item, None, &[], &mut f.w)
            .unwrap();
        item.id()
    };
    let mut on_youtube = |id: &str, day| video(id, day, Some(SourceId::youtube(id)));
    let old = on_youtube("old", 1);
    let new = on_youtube("new", 5);
    let transcribed = on_youtube("transcribed", 4);
    let answered = on_youtube("answered", 3);
    let hidden = on_youtube("hidden", 2);
    video("local", 6, None);
    f.w.put_remote_caption_cache(&missing(answered, RemoteCacheStatus::NoCaptions))
        .unwrap();
    let _ = (f.archive)
        .edit_user_work(hidden, START, &mut f.w, |work| work.hidden = true)
        .unwrap();
    let left =
        f.w.unfetched_videos(f.channel, |item| item == transcribed)
            .unwrap();
    assert_eq!(left, [(new, "new".to_owned()), (old, "old".to_owned())]);
}
