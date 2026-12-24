use std::fs;
use std::sync::{Mutex, MutexGuard};

use jiff::Timestamp;
use tempfile::TempDir;

use super::*;
use crate::archive::{Attachment, AttachmentKind, Channel, ChannelId, Saved, SourceId};
use crate::channels::{kind_of, read_infos};

#[test]
fn title_words_and_the_gaming_category_suggest_a_broadcasts_tags() {
    let of = |title| suggested(Tab::Live, &lower(title), false);
    assert_eq!(of("【歌枠】雑談"), [SINGING, CHAT]);
    assert_eq!(of("【雑談】おはよう"), [CHAT]);
    assert_eq!(of("ザツダン"), [CHAT]);
    assert_eq!(of("Free Talk Friday"), [CHAT]);
    assert_eq!(of("【Minecraft】建築"), [GAME]);
    assert_eq!(of("ﾏｲｸﾗ"), [GAME]);
    assert_eq!(of("ホラーゲーム実況 + 잡담"), [CHAT, GAME]);
    assert_eq!(of("【ＡＳＭＲ】耳かき"), [ASMR]);
    assert!(of("初配信 MV cover").is_empty());
    assert_eq!(suggested(Tab::Live, "初見プレイ", true), [GAME]);
    // Only the words of `singing` tell katakana from hiragana.
    assert_eq!(of("ｶﾗｵｹ"), [SINGING]);
    assert!(of("からおけ").is_empty());
}

#[test]
fn a_word_is_searchable_when_a_built_in_tag_or_one_of_the_persons_holds_it() {
    let item = Item::new("Night", None).id();
    let work = serde_json::json!({
        "format": 1, "item": item, "edited": Timestamp::now(), "tags": ["ユキの歌"],
    });
    let work = BTreeMap::from([(item, serde_json::from_value(work).unwrap())]);
    let words = [
        "sing", "노래", "커", "mv", "ゆき", "歌", "ユキ", "night", "雑談",
    ];
    assert_eq!(
        searchable(&words, &work),
        HashSet::from(["sing", "노래", "커", "mv", "ゆき", "歌"])
    );
    assert!(searchable(&[], &work).is_empty());
}

#[test]
fn an_upload_is_a_cover_or_an_mv_and_a_short_is_neither() {
    let of = |title| suggested(Tab::Videos, &lower(title), false);
    for title in [
        "【ＭＶ】新曲",
        "Official Music Video",
        "オリジナル曲",
        "ミュージックビデオ",
    ] {
        assert_eq!(of(title), [MV], "{title}");
    }
    for title in ["【MV】歌ってみた", "Cover / MV", "커버"] {
        assert_eq!(of(title), [COVER], "{title}");
    }
    assert!(of("discover AMV").is_empty());
    assert!(suggested(Tab::Videos, "【歌枠】雑談 asmr", true).is_empty());
    assert!(suggested(Tab::Shorts, "【歌枠】mv cover 雑談", true).is_empty());
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

struct Fixture {
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    _dir: TempDir,
}

impl Fixture {
    /// A channel whose Live tab lists the video `stream`.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let source = SourceId::youtube("UCcreator");
        let mut channel = Channel::new("Creator", vec![source.clone()]);
        channel.set_order(source, Tab::Live, vec!["stream".into()]);
        let _: Saved = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            channel: channel.id(),
            _dir: dir,
        }
    }

    fn item(&self, title: &str, video: &str, info: Option<&str>) -> ItemId {
        let mut archive = lock(&self.archive);
        let infos: Vec<_> = (info.iter())
            .map(|info| {
                let staged = archive.stage_attachment(attachment("info.json")).unwrap();
                fs::write(staged.path(), info).unwrap();
                staged
            })
            .collect();
        let item = Item::new(title, Some(SourceId::youtube(video)));
        let _: Saved = archive
            .create_item(
                self.channel,
                &item,
                None,
                &infos,
                &mut lock(&self.workspace),
            )
            .unwrap();
        item.id()
    }

    fn edit(&self, item: ItemId, tag: &str, on: bool) {
        let _: Saved = lock(&self.archive)
            .edit_user_work(item, Timestamp::now(), &mut lock(&self.workspace), |work| {
                work.set_tag(tag, on)
            })
            .unwrap();
    }

    fn tags(&self, item: ItemId) -> Vec<String> {
        let archive = lock(&self.archive);
        let catalog = archive.catalog();
        let workspace = lock(&self.workspace);
        let entry = &catalog.items[&item];
        let kind = kind_of(&archive, &workspace, entry).unwrap();
        Tags::of_archive(&archive, &workspace)
            .unwrap()
            .of(&entry.record, kind)
    }

    fn read_infos(&self) {
        read_infos(&self.archive, &self.workspace, || false).unwrap();
    }
}

fn attachment(file: &str) -> Attachment {
    Attachment {
        file: file.into(),
        kind: AttachmentKind::Info,
        chat: None,
    }
}

#[test]
fn the_persons_choice_outlives_what_the_title_suggests() {
    let fixture = Fixture::new();
    let item = fixture.item("【歌枠】雑談", "stream", None);
    assert_eq!(fixture.tags(item), ["singing", "chat"]);
    fixture.edit(item, "雪", true);
    fixture.edit(item, "chat", false);
    fixture.edit(item, "ＧＡＭＥ", true);
    assert_eq!(fixture.tags(item), ["singing", "game", "雪"]);
    let _: Saved = lock(&fixture.archive)
        .update_item(item, None, &[], &mut lock(&fixture.workspace), |item| {
            item.title = "雑談 ASMR".into();
        })
        .unwrap();
    assert_eq!(fixture.tags(item), ["game", "asmr", "雪"]);
    fixture.edit(item, "chat", true);
    assert_eq!(fixture.tags(item), ["chat", "game", "asmr", "雪"]);
}

#[test]
fn a_saved_tag_silences_the_suggestion_it_excludes() {
    let fixture = Fixture::new();
    let item = fixture.item("【MV】Night", "upload", None);
    // Another build may have saved it without `removed_tags`.
    let work = serde_json::json!({
        "format": 1, "item": item, "edited": Timestamp::now(), "tags": ["커버", "雪"],
    });
    let work: UserWork = serde_json::from_value(work).unwrap();
    let archive = lock(&fixture.archive);
    let record = &archive.catalog().items[&item].record;
    let (work, setlists) = (BTreeMap::from([(item, work)]), BTreeMap::new());
    let tags = Tags::new(&work, &setlists, &lock(&fixture.workspace)).unwrap();
    assert_eq!(tags.of(record, Tab::Videos), ["cover", "雪"]);
}

#[test]
fn the_setlists_choice_holds_on_any_item() {
    let fixture = Fixture::new();
    let item = fixture.item("Night", "upload", None);
    let mut setlist = Setlist::new(item);
    setlist.singing = Some(true);
    let _: Saved = lock(&fixture.archive)
        .save_setlist(setlist, Timestamp::now(), &mut lock(&fixture.workspace))
        .unwrap();
    assert_eq!(fixture.tags(item), ["singing"]);
}

#[test]
fn reads_the_category_of_each_broadcasts_newest_info_once() {
    let fixture = Fixture::new();
    let gaming = r#"{"formats": [], "categories": ["Gaming"]}"#;
    let stream = fixture.item("初見プレイ", "stream", Some(gaming));
    let upload = fixture.item("初見プレイ", "upload", Some(gaming));
    assert!(fixture.tags(stream).is_empty());
    fixture.read_infos();
    assert_eq!(fixture.tags(stream), ["game"]);
    assert!(fixture.tags(upload).is_empty());

    // A file already read is not read again.
    let path = {
        let archive = lock(&fixture.archive);
        (archive.root())
            .join(&archive.catalog().items[&stream].folder)
            .join("info.json")
    };
    fs::write(path, "{}").unwrap();
    fixture.read_infos();
    assert_eq!(fixture.tags(stream), ["game"]);

    let newer = {
        let mut archive = lock(&fixture.archive);
        let staged = archive.stage_attachment(attachment("info-2.json")).unwrap();
        fs::write(staged.path(), r#"{"categories": ["Music"]}"#).unwrap();
        archive
            .update_item(
                stream,
                None,
                &[staged],
                &mut lock(&fixture.workspace),
                |_| {},
            )
            .unwrap()
    };
    let _: Saved = newer;
    fixture.read_infos();
    assert!(fixture.tags(stream).is_empty());
}
