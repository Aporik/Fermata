use super::*;
use crate::archive::SourceId;
use crate::index::Seen;
use crate::memory::stamps::RemoteSong;
use crate::memory::{RemoteCacheStatus, RemoteCaptionCache, RemoteComment};
use crate::transcripts::captions::Cue;

fn fetched(item: ItemId, stamp: &str) -> RemoteCaptionCache {
    RemoteCaptionCache {
        item,
        status: RemoteCacheStatus::Ok,
        source_kind: Some(MemorySourceKind::AutoCaption),
        cues: vec![Cue {
            start: 0.1,
            end: 2.25,
            text: "ペンギン\nの話".into(),
        }],
        comments: vec![RemoteComment {
            text: "1:00 猫の話".into(),
            pinned: true,
            uploader: false,
            is_chapters: false,
        }],
        stamp: stamp.into(),
    }
}

fn sora() -> RemoteSong {
    RemoteSong {
        key: "sora".into(),
        title: "Sora".into(),
        artist: Some("Kumo".into()),
        start_s: 60.0,
        end_s: 300.0,
    }
}

fn missing(item: ItemId, status: RemoteCacheStatus) -> RemoteCaptionCache {
    RemoteCaptionCache {
        status,
        source_kind: None,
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
            remote_songs: &[sora()],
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
fn fetched_captions_are_kept_and_replaced() {
    let mut f = Fixture::new();
    let [item, gone] = [f.online(), f.online()];
    assert_eq!(f.w.remote_caption_cache(item).unwrap(), None);
    let first = fetched(item, "first");
    f.w.put_remote_caption_cache(&first).unwrap();
    assert_eq!(f.w.remote_caption_cache(item).unwrap(), Some(first));
    let transcript = f.w.remote_transcript(item).unwrap();
    assert_eq!(transcript, Some(MemoryStamp::remote("first")));
    let none = missing(item, RemoteCacheStatus::NoCaptions);
    f.w.put_remote_caption_cache(&none).unwrap();
    assert_eq!(f.w.remote_caption_cache(item).unwrap(), Some(none));
    assert_eq!(f.w.remote_transcript(item).unwrap(), None);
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
    let forget = "DELETE FROM memory_remote_cache WHERE item = ?1";
    f.w.db.execute(forget, [uncached.to_string()]).unwrap();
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
    let songs = f.w.remote_songs(&all).unwrap();
    assert_eq!(songs, BTreeMap::from([(kept, vec![sora()])]));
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
    let members = Seen {
        members: Some(true),
        ..Seen::default()
    };
    f.w.note_marks(new, members).unwrap();
    let left = |members| {
        f.w.unfetched_videos(f.channel, members, |item| item == transcribed)
            .unwrap()
    };
    let old = (old, "old".to_owned());
    assert_eq!(left(true), [(new, "new".to_owned()), old.clone()]);
    assert_eq!(left(false), [old]);
}
