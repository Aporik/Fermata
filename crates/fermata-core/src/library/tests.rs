use std::fs;
use std::path::PathBuf;

use jiff::civil::date;
use tempfile::TempDir;

use super::*;
use crate::MediaKind;
use crate::archive::{Archive, Channel, Item, Origin, UserWork};

/// Fields drop in order, so the folder goes last, after the files that hold it open.
struct Fixture {
    root: PathBuf,
    archive: Archive,
    workspace: Workspace,
    _dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("archive");
        let archive = Archive::create(&root).unwrap();
        let workspace = Workspace::open(dir.path().join("workspace.sqlite")).unwrap();
        Self {
            root,
            archive,
            workspace,
            _dir: dir,
        }
    }

    fn channel(&mut self, name: &str, sources: Vec<SourceId>) -> ChannelId {
        let channel = Channel::new(name, sources);
        let _saved = self
            .archive
            .create_channel(&channel, &mut self.workspace)
            .unwrap();
        channel.id()
    }

    /// Saves media when `saved`, otherwise only the metadata.
    fn item(&mut self, owner: ChannelId, title: &str, youtube: Option<&str>, day: i8, saved: bool) {
        let mut item = Item::new(title, youtube.map(SourceId::youtube));
        item.published = Some(Published::Day {
            on: date(2026, 12, day),
        });
        let media = saved.then(|| {
            let staged = self
                .archive
                .stage_media(MediaKind::Video, Origin::Download)
                .unwrap();
            fs::write(staged.path(), title).unwrap();
            staged
        });
        let _saved = self
            .archive
            .create_item(owner, &item, media.as_ref(), &[], &mut self.workspace)
            .unwrap();
    }

    fn search(&self, text: &str, filter: LibraryFilter) -> LibraryResults {
        let query = LibraryQuery {
            text: text.into(),
            filter,
        };
        search(&self.workspace, &query).unwrap()
    }

    fn titles(&self, text: &str, filter: LibraryFilter) -> Vec<String> {
        let results = self.search(text, filter);
        results.items.into_iter().map(|item| item.title).collect()
    }
}

/// A YouTube channel with saved, missing, and metadata-only items, and a local channel.
fn library() -> Fixture {
    let mut fixture = Fixture::new();
    let moon = fixture.channel(
        "달빛 작업실",
        vec![SourceId::youtube("UC0123456789abcdefghij_-")],
    );
    let local = fixture.channel("Local Files", vec![]);
    fixture.item(moon, "겨울밤 라이브", Some("aaaaaaaaaaa"), 1, true);
    fixture.item(moon, "Piano Practice", Some("bbbbbbbbbbb"), 10, false);
    fixture.item(moon, "Rehearsal", Some("ccccccccccc"), 5, true);
    fixture.item(local, "piano take 2", None, 3, true);
    fixture.item(local, "달빛 아래 산책", None, 2, false);

    let rehearsal = fixture
        .archive
        .catalog()
        .items
        .values()
        .find(|entry| entry.record.title == "Rehearsal")
        .unwrap();
    let file = rehearsal.record.representative().unwrap().file_name();
    fs::remove_file(fixture.root.join(&rehearsal.folder).join(file)).unwrap();
    fixture.archive.rescan().unwrap();
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    fixture
}

#[test]
fn finds_titles_across_local_and_youtube_items_ignoring_case() {
    let fixture = library();
    let results = fixture.search("PIANO", LibraryFilter::All);
    let found: Vec<_> = results
        .items
        .iter()
        .map(|item| {
            (
                item.title.as_str(),
                item.channel_name.as_str(),
                item.source.is_some(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("piano take 2", "Local Files", false),
            ("Piano Practice", "달빛 작업실", true),
        ]
    );
}

#[test]
fn channel_names_match_after_titles_and_list_items_newest_first() {
    let fixture = library();
    assert_eq!(
        fixture.titles("달빛", LibraryFilter::All),
        [
            "달빛 아래 산책",
            "Piano Practice",
            "Rehearsal",
            "겨울밤 라이브"
        ]
    );
}

#[test]
fn every_word_must_appear_in_the_title_or_the_channel_name() {
    let fixture = library();
    assert_eq!(
        fixture.titles("달빛  piano", LibraryFilter::All),
        ["Piano Practice"]
    );
    assert!(
        fixture
            .titles("piano 겨울밤", LibraryFilter::All)
            .is_empty()
    );
}

#[test]
fn filters_by_representative_version_and_counts_every_filter() {
    let fixture = library();
    assert_eq!(
        fixture.titles("", LibraryFilter::Saved),
        ["piano take 2", "Rehearsal", "겨울밤 라이브"]
    );
    assert_eq!(
        fixture.titles("", LibraryFilter::MetadataOnly),
        ["달빛 아래 산책", "Piano Practice"]
    );

    let results = fixture.search("", LibraryFilter::Saved);
    let media: Vec<_> = results.items.iter().map(|item| item.media).collect();
    assert_eq!(
        media,
        [
            MediaState::Saved,
            MediaState::FileMissing,
            MediaState::Saved
        ]
    );
    let expected = LibraryCounts {
        all: 5,
        saved: 3,
        metadata_only: 2,
    };
    for filter in [
        LibraryFilter::All,
        LibraryFilter::Saved,
        LibraryFilter::MetadataOnly,
    ] {
        assert_eq!(fixture.search("", filter).counts, expected);
    }
    let piano = LibraryCounts {
        all: 2,
        saved: 1,
        metadata_only: 1,
    };
    assert_eq!(fixture.search("piano", LibraryFilter::Saved).counts, piano);
}

#[test]
fn searches_with_the_archive_gone() {
    let Fixture {
        _dir,
        root,
        archive,
        workspace,
    } = library();
    drop(archive);
    fs::remove_dir_all(&root).unwrap();

    let query = LibraryQuery {
        text: "piano".into(),
        filter: LibraryFilter::Saved,
    };
    let results = search(&workspace, &query).unwrap();
    assert_eq!(results.items.len(), 1);
    assert_eq!(results.items[0].title, "piano take 2");
    assert_eq!(results.items[0].media, MediaState::Saved);
}

#[test]
fn ignores_width_case_and_kana_script() {
    let mut fixture = Fixture::new();
    let channel = fixture.channel("ＹＯＡＳＯＢＩ Ch", vec![]);
    fixture.item(channel, "ｶﾗｵｹ 練習", None, 1, false);
    fixture.item(channel, "カラオケ", None, 2, false);
    fixture.item(channel, "【歌枠】 노래 방송", None, 3, false);
    fixture.item(channel, "Live vol.2 #42", None, 4, false);

    assert_eq!(
        fixture.titles("からおけ", LibraryFilter::All),
        ["カラオケ", "ｶﾗｵｹ 練習"]
    );
    for one_or_two in ["歌", "歌枠", "노", "노래"] {
        assert_eq!(
            fixture.titles(one_or_two, LibraryFilter::All),
            ["【歌枠】 노래 방송"]
        );
    }
    assert_eq!(
        fixture.titles("vol.2", LibraryFilter::All),
        ["Live vol.2 #42"]
    );
    assert_eq!(fixture.titles("yoasobi", LibraryFilter::All).len(), 4);
}

#[test]
fn finds_an_item_by_its_video_id_and_applies_eight_distinct_words() {
    let fixture = library();
    assert_eq!(
        fixture.titles(" bbbbbbbbbbb ", LibraryFilter::All),
        ["Piano Practice"]
    );
    let titles = |text| fixture.titles(text, LibraryFilter::All);
    assert!(titles("p i a n o t k missing").is_empty());
    assert_eq!(titles("p i a n o t k e missing"), ["piano take 2"]);
    assert!(titles("p p p p p p p p missing").is_empty());
}

#[test]
fn tags_match_like_channel_names_and_notes_never_match() {
    let mut fixture = library();
    let id = |fixture: &Fixture, title: &str| {
        (fixture.archive.catalog().items.values())
            .find(|entry| entry.record.title == title)
            .unwrap()
            .record
            .id()
    };
    let practice = id(&fixture, "Piano Practice");
    let walk = id(&fixture, "달빛 아래 산책");
    let rehearsal = id(&fixture, "Rehearsal");
    let at = jiff::Timestamp::now();
    for (item, tag) in [
        (practice, "カラオケ"),
        (walk, "Morning Walk"),
        (rehearsal, "Piano duet"),
    ] {
        let _saved = fixture
            .archive
            .edit_user_work(item, at, &mut fixture.workspace, |work| {
                work.set_tags([tag.to_owned()]);
                work.notes = "secret rehearsal".into();
            })
            .unwrap();
    }
    assert_eq!(
        fixture.titles("からおけ", LibraryFilter::All),
        ["Piano Practice"]
    );
    // Title matches come first.
    assert_eq!(
        fixture.titles("piano", LibraryFilter::All),
        ["piano take 2", "Piano Practice", "Rehearsal"]
    );
    assert_eq!(
        fixture.titles("morning 달빛", LibraryFilter::All),
        ["달빛 아래 산책"]
    );
    assert_eq!(
        fixture.titles("secret", LibraryFilter::All),
        Vec::<String>::new()
    );
    assert_eq!(fixture.search("duet", LibraryFilter::All).counts.all, 1);
}

fn id_of(fixture: &Fixture, title: &str) -> ItemId {
    (fixture.archive.catalog().items.values())
        .find(|entry| entry.record.title == title)
        .unwrap()
        .record
        .id()
}

fn edit(fixture: &mut Fixture, title: &str, edit: impl FnOnce(&mut UserWork)) {
    let item = id_of(fixture, title);
    let _saved = fixture
        .archive
        .edit_user_work(item, jiff::Timestamp::now(), &mut fixture.workspace, edit)
        .unwrap();
}

#[test]
fn looks_items_up_in_the_order_asked_and_leaves_out_unknown_ids() {
    let fixture = library();
    let ids = [
        id_of(&fixture, "piano take 2"),
        Item::new("gone", None).id(),
        id_of(&fixture, "Rehearsal"),
    ];
    let found = items(&fixture.workspace, &ids).unwrap();
    let titles: Vec<_> = found.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["piano take 2", "Rehearsal"]);
    assert_eq!(found[0].channel_name, "Local Files");
    assert_eq!(found[1].media, MediaState::FileMissing);
}

#[test]
fn lists_favorites_by_channel_name_and_newest_first() {
    let mut fixture = library();
    for title in [
        "Rehearsal",
        "piano take 2",
        "Piano Practice",
        "달빛 아래 산책",
    ] {
        edit(&mut fixture, title, |work| work.favorite = true);
    }
    edit(&mut fixture, "달빛 아래 산책", |work| {
        work.favorite = false
    });
    // A record without the mark is not a favorite.
    edit(&mut fixture, "겨울밤 라이브", |work| {
        work.notes = "first".into()
    });
    let titles: Vec<_> = (favorites(&fixture.workspace).unwrap().into_iter())
        .map(|item| item.title)
        .collect();
    assert_eq!(titles, ["piano take 2", "Piano Practice", "Rehearsal"]);
}

#[test]
fn lists_every_tag_once_ignoring_case_width_and_kana_script() {
    let mut fixture = library();
    edit(&mut fixture, "Rehearsal", |work| {
        work.set_tags(["Piano".to_owned(), "カラオケ".to_owned()]);
    });
    edit(&mut fixture, "piano take 2", |work| {
        work.set_tags([
            "ｐｉａｎｏ".to_owned(),
            "から".to_owned(),
            "Live".to_owned(),
        ]);
    });
    let found = tags(&fixture.workspace).unwrap();
    let folded: Vec<_> = found.iter().map(|tag| fold(tag)).collect();
    assert_eq!(folded, ["live", "piano", "から", "からおけ"]);
}
