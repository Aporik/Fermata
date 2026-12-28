use std::fs;
use std::path::PathBuf;

use jiff::Timestamp;
use jiff::civil::date;
use tempfile::TempDir;

use super::*;
use crate::MediaKind;
use crate::archive::{Archive, Channel, Item, Origin, Tab, UserWork};
use crate::discovery::{Listing, Sighting};
use crate::youtube::catalog::Broadcast;

mod hidden;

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
            filter,
            ..LibraryQuery::new(text)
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
            ("Piano Practice", "달빛 작업실", true),
            ("piano take 2", "Local Files", false),
        ]
    );
}

#[test]
fn title_and_channel_matches_mix_newest_first() {
    let fixture = library();
    assert_eq!(
        fixture.titles("달빛", LibraryFilter::All),
        [
            "Piano Practice",
            "Rehearsal",
            "달빛 아래 산책",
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
        ["Rehearsal", "piano take 2", "겨울밤 라이브"]
    );
    assert_eq!(
        fixture.titles("", LibraryFilter::MetadataOnly),
        ["Piano Practice", "달빛 아래 산책"]
    );

    let results = fixture.search("", LibraryFilter::Saved);
    let media: Vec<_> = results.items.iter().map(|item| item.media).collect();
    assert_eq!(
        media,
        [
            MediaState::FileMissing,
            MediaState::Saved,
            MediaState::Saved
        ]
    );
    let expected = LibraryCounts {
        all: 5,
        saved: 3,
        metadata_only: 2,
        hidden: 0,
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
        hidden: 0,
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
        filter: LibraryFilter::Saved,
        ..LibraryQuery::new("piano")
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
fn singing_matches_the_setlist_tag_and_never_a_tag_of_the_person() {
    let mut fixture = library();
    let source = SourceId::youtube("UC-night");
    let mut channel = Channel::new("Night", vec![source.clone()]);
    channel.set_order(source, Tab::Live, vec!["night".into()]);
    let _saved = (fixture.archive)
        .create_channel(&channel, &mut fixture.workspace)
        .unwrap();
    fixture.item(channel.id(), "【歌枠】Night", Some("night"), 4, false);
    // An upload's title suggests no `singing`.
    fixture.item(channel.id(), "【歌枠】Digest", Some("digest"), 4, false);
    let id = |fixture: &Fixture, title: &str| {
        (fixture.archive.catalog().items.values())
            .find(|entry| entry.record.title == title)
            .unwrap()
            .record
            .id()
    };
    let night = id(&fixture, "【歌枠】Night");
    let walk = id(&fixture, "달빛 아래 산책");
    assert_eq!(
        fixture.titles("singing", LibraryFilter::All),
        ["【歌枠】Night"]
    );
    // An old tag of the person's yields to the setlist's, which Tags turned on elsewhere and off
    // against the title.
    let at = jiff::Timestamp::now();
    let _saved = fixture
        .archive
        .edit_user_work(night, at, &mut fixture.workspace, |work| {
            work.set_tag("singing", true);
        })
        .unwrap();
    for (item, on) in [(night, false), (walk, true)] {
        let mut draft = crate::archive::music::Setlist::new(item);
        draft.singing = Some(on);
        let _saved = fixture
            .archive
            .save_setlist(draft, at, &mut fixture.workspace)
            .unwrap();
    }
    assert_eq!(
        fixture.titles("SING", LibraryFilter::All),
        ["달빛 아래 산책"]
    );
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
                work.set_tag(tag, true);
                work.notes = "secret rehearsal".into();
            })
            .unwrap();
    }
    assert_eq!(
        fixture.titles("からおけ", LibraryFilter::All),
        ["Piano Practice"]
    );
    // A tag match goes by its date among the title matches.
    assert_eq!(
        fixture.titles("piano", LibraryFilter::All),
        ["Piano Practice", "Rehearsal", "piano take 2"]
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
fn looks_items_up_without_reading_any_other() {
    let mut fixture = library();
    let source = SourceId::youtube("UC0123456789abcdefghij_-");
    let moon = (fixture.archive.catalog())
        .channel_by_source(&source)
        .unwrap();
    let _saved = fixture
        .archive
        .update_channel(moon, &mut fixture.workspace, |channel| {
            channel.set_order(source.clone(), Tab::Live, vec!["bbbbbbbbbbb".into()]);
        })
        .unwrap();
    let [piano, rehearsal, local] =
        ["Piano Practice", "Rehearsal", "piano take 2"].map(|title| id_of(&fixture, title));
    let _saved = fixture
        .archive
        .update_item(piano, None, &[], &mut fixture.workspace, |item| {
            item.duration = Some(1200);
        })
        .unwrap();
    let at: Timestamp = "2026-12-19T08:00:00Z".parse().unwrap();
    fixture.workspace.note_schedule(piano, at).unwrap();
    fixture.workspace.set_position(piano, 300.0).unwrap();

    // Every other row is unreadable, and the channel of one asked item is gone.
    let file = fixture.root.with_file_name("workspace.sqlite");
    let db = rusqlite::Connection::open(file).unwrap();
    db.pragma_update(None, "foreign_keys", false).unwrap();
    let changed = db.execute(
        "UPDATE items SET record = '' WHERE id NOT IN (?1, ?2, ?3)",
        [piano, rehearsal, local].map(|id| id.to_string()),
    );
    assert_eq!(changed.unwrap(), 2);
    let of = |id: ItemId| fixture.archive.catalog().items[&id].owner.to_string();
    db.execute("DELETE FROM channels WHERE id = ?1", [of(local)])
        .unwrap();
    db.execute("INSERT INTO channels VALUES ('other', '', '')", [])
        .unwrap();

    assert!(fixture.workspace.items().is_err());
    let found = items(&fixture.workspace, &[rehearsal, piano, local, rehearsal]).unwrap();
    let ids: Vec<_> = found.iter().map(|item| item.id).collect();
    assert_eq!(ids, [rehearsal, piano, rehearsal]);
    assert!(found[1].broadcast && !found[0].broadcast);
    assert_eq!(found[1].published, Some(Published::Exact { at }));
    assert_eq!((found[1].watched, found[0].watched), (Some(25), None));
    assert_eq!(found[0], found[2]);
}

#[test]
fn a_tag_narrows_items_and_their_counts() {
    let mut fixture = library();
    edit(&mut fixture, "Rehearsal", |work| {
        work.set_tag("カバー", true)
    });
    edit(&mut fixture, "piano take 2", |work| {
        work.set_tag("Cover", true);
    });
    let search = |text: &str, tag: &str| {
        let query = LibraryQuery {
            tag: Some(tag.into()),
            ..LibraryQuery::new(text)
        };
        let found = search(&fixture.workspace, &query).unwrap();
        let titles: Vec<_> = found.items.into_iter().map(|item| item.title).collect();
        assert_eq!(found.counts.all as usize, titles.len());
        titles
    };
    assert_eq!(search("", "cover"), ["piano take 2"]);
    assert_eq!(search("커버", "cover"), ["piano take 2"]);
    assert_eq!(search("piano", "かばー"), Vec::<String>::new());
    assert_eq!(search("", "かばー"), ["Rehearsal"]);
}

#[test]
fn lists_every_own_tag_once_ignoring_case_width_and_kana_script() {
    let mut fixture = library();
    edit(&mut fixture, "Rehearsal", |work| {
        for tag in ["Piano", "カラオケ", "Game", "잡담"] {
            work.set_tag(tag, true);
        }
    });
    edit(&mut fixture, "piano take 2", |work| {
        for tag in ["ｐｉａｎｏ", "から", "Live"] {
            work.set_tag(tag, true);
        }
    });
    let found = own_tags(&fixture.workspace).unwrap();
    let folded: Vec<_> = found.iter().map(|tag| fold(tag)).collect();
    assert_eq!(folded, ["live", "piano", "から", "からおけ"]);
}

#[test]
fn searches_posts_from_workspace_index_even_with_archive_gone() {
    use crate::archive::{
        Post,
        post::{Audience, Choice, Image, Original, PollKind, PostAttachment, Run},
    };

    let mut fixture = library();
    let moon = fixture
        .archive
        .catalog()
        .channels
        .values()
        .find(|c| c.record.name == "달빛 작업실")
        .unwrap()
        .record
        .id();
    let local = fixture
        .archive
        .catalog()
        .channels
        .values()
        .find(|c| c.record.name == "Local Files")
        .unwrap()
        .record
        .id();
    let t1: jiff::Timestamp = "2026-12-10T10:00:00Z".parse().unwrap();
    let t2: jiff::Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();

    let mut older = Post::new(SourceId::youtube("UgpostOlder"), Audience::Public, t1);
    older.published = Some(Published::Day {
        on: date(2026, 12, 10),
    });
    older.body = vec![Run {
        text: "오늘 밤 카라오케 방송 공지".into(),
        bold: false,
        italic: false,
        link: None,
    }];
    older.attachments = vec![
        PostAttachment::Image(Image {
            url: "https://example.invalid/img1=s0".into(),
            file: None,
        }),
        PostAttachment::Poll {
            kind: PollKind::Text,
            choices: vec![
                Choice {
                    text: "ショパン".into(),
                    image: None,
                    percentage: Some("60%".into()),
                },
                Choice {
                    text: "ドビュッシー".into(),
                    image: None,
                    percentage: Some("40%".into()),
                },
            ],
            total: Some("120 votes".into()),
        },
    ];
    let _saved = fixture
        .archive
        .save_post(moon, &older, &[], &mut fixture.workspace)
        .unwrap();
    // Edit the post so it gets a history revision.
    older.body[0].text = "오늘 밤 カラオケ 방송 공지 (시간 변경)".into();
    older.observed = t2;
    let _saved = fixture
        .archive
        .save_post(moon, &older, &[], &mut fixture.workspace)
        .unwrap();

    let mut members = Post::new(SourceId::youtube("UgpostMembers"), Audience::Members, t2);
    members.published = Some(Published::Exact { at: t2 });
    members.body = vec![Run {
        text: "회원 전용 연습 노트".into(),
        bold: false,
        italic: false,
        link: None,
    }];
    members.attachments = vec![
        PostAttachment::Video {
            video: Some("aaaaaaaaaaa".into()),
            title: None,
        },
        PostAttachment::Repost(Original {
            post: "Ugorig1".into(),
            author: Some("UC0123456789abcdefghij_-".into()),
            name: Some("Guest Studio".into()),
            body: vec![Run {
                text: "합동 공연 안내".into(),
                bold: false,
                italic: false,
                link: None,
            }],
            attachments: vec![PostAttachment::Image(Image {
                url: "https://example.invalid/repost=s0".into(),
                file: None,
            })],
            published: None,
        }),
    ];
    let _saved = fixture
        .archive
        .save_post(local, &members, &[], &mut fixture.workspace)
        .unwrap();

    // Remove the Archive root completely to prove search only uses Workspace SQLite.
    let Fixture {
        _dir,
        root,
        archive,
        workspace,
    } = fixture;
    drop(archive);
    fs::remove_dir_all(&root).unwrap();

    let all = search(&workspace, &LibraryQuery::new("")).unwrap();
    assert_eq!(all.post_count, 2);
    // Newest first.
    assert_eq!(all.posts[0].source.id, "UgpostMembers");
    assert_eq!(all.posts[0].audience, PostAudience::Members);
    assert!(!all.posts[0].edited);
    assert_eq!(all.posts[0].video.as_ref().map(|v| v.playable), Some(true));
    assert_eq!(all.posts[0].repost.as_ref().map(|r| r.image_count), Some(1));
    assert_eq!(all.posts[1].source.id, "UgpostOlder");
    assert!(all.posts[1].edited);
    assert_eq!(all.posts[1].image_count, 1);
    assert_eq!(all.posts[1].poll.as_ref().map(|p| p.choices.len()), Some(2));

    let mut oldest = LibraryQuery::new("");
    oldest.scope.sort = SearchSort::Oldest;
    let oldest = search(&workspace, &oldest).unwrap();
    assert_eq!(oldest.posts[0].source.id, "UgpostOlder");

    // Kana-folded body and poll search.
    let by_kana = search(&workspace, &LibraryQuery::new("からおけ しょぱん")).unwrap();
    assert_eq!(by_kana.post_count, 1);
    assert_eq!(by_kana.posts[0].source.id, "UgpostOlder");

    // Repost body and author match.
    let by_repost = search(&workspace, &LibraryQuery::new("합동 guest")).unwrap();
    assert_eq!(by_repost.post_count, 1);
    assert_eq!(by_repost.posts[0].source.id, "UgpostMembers");

    let by_video = search(&workspace, &LibraryQuery::new("겨울밤")).unwrap();
    assert_eq!(by_video.posts[0].source.id, "UgpostMembers");

    // Exact YouTube post ID match.
    let by_id = search(&workspace, &LibraryQuery::new("UgpostOlder")).unwrap();
    assert_eq!(by_id.post_count, 1);
    assert_eq!(by_id.posts[0].source.id, "UgpostOlder");
}

#[test]
fn reads_and_searches_followed_playlists_from_workspace_index_offline() {
    use crate::archive::{
        Playlist,
        playlist::{Availability, Entry},
    };

    let mut fixture = library();
    let t1: jiff::Timestamp = "2026-12-10T00:00:00Z".parse().unwrap();
    let t2: jiff::Timestamp = "2026-12-12T00:00:00Z".parse().unwrap();
    let t3: jiff::Timestamp = "2026-12-14T00:00:00Z".parse().unwrap();

    let mut winter = Playlist::new(SourceId::youtube("PLwinter0001"), "겨울 선곡 모음");
    winter.publisher = Some("UC0123456789abcdefghij_-".into());
    winter
        .complete_read(
            vec![
                (
                    0,
                    Entry {
                        video: "aaaaaaaaaaa".into(),
                        title: Some("겨울밤 라이브".into()),
                        uploader: Some("UC0123456789abcdefghij_-".into()),
                        availability: Availability::Available,
                    },
                ),
                (
                    1,
                    Entry {
                        video: "gonevideo01".into(),
                        title: Some("비공개 전환된 연습곡".into()),
                        uploader: Some("UCotherchannel0000000001".into()),
                        availability: Availability::Available,
                    },
                ),
                (
                    2,
                    Entry {
                        video: "removed0001".into(),
                        title: Some("초기 목록에서 빠진 곡".into()),
                        uploader: None,
                        availability: Availability::Available,
                    },
                ),
                (
                    3,
                    Entry {
                        video: "bbbbbbbbbbb".into(),
                        title: Some("Piano Practice".into()),
                        uploader: Some("UC0123456789abcdefghij_-".into()),
                        availability: Availability::Available,
                    },
                ),
            ],
            t1,
        )
        .unwrap();
    // Second read: removed0001 leaves, gonevideo01 becomes unavailable (keeps title), aaaaaaaaaaa appears twice.
    winter
        .complete_read(
            vec![
                (
                    0,
                    Entry {
                        video: "bbbbbbbbbbb".into(),
                        title: Some("Piano Practice".into()),
                        uploader: Some("UC0123456789abcdefghij_-".into()),
                        availability: Availability::Available,
                    },
                ),
                (
                    1,
                    Entry {
                        video: "gonevideo01".into(),
                        title: None,
                        uploader: None,
                        availability: Availability::Unavailable,
                    },
                ),
                (
                    2,
                    Entry {
                        video: "aaaaaaaaaaa".into(),
                        title: Some("겨울밤 라이브".into()),
                        uploader: Some("UC0123456789abcdefghij_-".into()),
                        availability: Availability::Available,
                    },
                ),
                (
                    3,
                    Entry {
                        video: "aaaaaaaaaaa".into(),
                        title: Some("겨울밤 라이브".into()),
                        uploader: Some("UC0123456789abcdefghij_-".into()),
                        availability: Availability::Available,
                    },
                ),
            ],
            t2,
        )
        .unwrap();
    // Third read: second occurrence of aaaaaaaaaaa leaves (more recent removal than removed0001).
    winter
        .complete_read(
            vec![
                (
                    0,
                    Entry {
                        video: "bbbbbbbbbbb".into(),
                        title: Some("Piano Practice".into()),
                        uploader: Some("UC0123456789abcdefghij_-".into()),
                        availability: Availability::Available,
                    },
                ),
                (
                    1,
                    Entry {
                        video: "gonevideo01".into(),
                        title: None,
                        uploader: None,
                        availability: Availability::Unavailable,
                    },
                ),
                (
                    2,
                    Entry {
                        video: "aaaaaaaaaaa".into(),
                        title: Some("겨울밤 라이브".into()),
                        uploader: Some("UC0123456789abcdefghij_-".into()),
                        availability: Availability::Available,
                    },
                ),
            ],
            t3,
        )
        .unwrap();
    let winter_id = winter.id();
    let _saved = fixture
        .archive
        .save_playlist(&winter, &mut fixture.workspace)
        .unwrap();

    let mut acoustic = Playlist::new(SourceId::youtube("PLacoustic01"), "Acoustic Sessions");
    acoustic
        .complete_read(
            vec![(
                0,
                Entry {
                    video: "untracked01".into(),
                    title: Some("カラオケ 練習 모음".into()),
                    uploader: None,
                    availability: Availability::Available,
                },
            )],
            t3,
        )
        .unwrap();
    let _saved = fixture
        .archive
        .save_playlist(&acoustic, &mut fixture.workspace)
        .unwrap();

    // Delete Archive directory to verify Workspace-index-only reads.
    let Fixture {
        _dir,
        root,
        archive,
        workspace,
    } = fixture;
    drop(archive);
    fs::remove_dir_all(&root).unwrap();

    // List playlists sorted by name.
    let listed = playlists(&workspace, None).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].name, "Acoustic Sessions");
    assert_eq!(listed[1].name, "겨울 선곡 모음");
    assert_eq!(listed[1].publisher_name.as_deref(), Some("달빛 작업실"));
    assert_eq!(listed[1].entry_count, 3);
    assert_eq!(listed[1].unavailable_count, 1);
    assert_eq!(listed[1].removed_count, 2);
    // Cover picks first entry with saved media or thumbnail (bbbbbbbbbbb is metadataOnly without thumbnail, so aaaaaaaaaaa wins).
    assert_eq!(
        listed[1].cover_item.as_ref().map(|i| i.title.as_str()),
        Some("겨울밤 라이브")
    );
    let publisher = listed[1].publisher_channel;
    assert!(publisher.is_some());
    assert_eq!(playlists(&workspace, publisher).unwrap(), listed[1..]);
    let silent = Channel::new("Silent", vec![]).id();
    assert_eq!(playlists(&workspace, Some(silent)).unwrap(), []);

    // Detail preserves saved order, last seen unavailable title, and removed entries newest-seen first.
    let detail = playlist(&workspace, winter_id).unwrap().unwrap();
    assert_eq!(
        detail
            .entries
            .iter()
            .map(|e| (
                e.video.as_str(),
                e.availability,
                e.title.as_deref(),
                e.item.is_some()
            ))
            .collect::<Vec<_>>(),
        [
            (
                "bbbbbbbbbbb",
                PlaylistAvailability::Available,
                Some("Piano Practice"),
                true
            ),
            (
                "gonevideo01",
                PlaylistAvailability::Unavailable,
                Some("비공개 전환된 연습곡"),
                false
            ),
            (
                "aaaaaaaaaaa",
                PlaylistAvailability::Available,
                Some("겨울밤 라이브"),
                true
            ),
        ]
    );
    assert_eq!(
        detail
            .removed
            .iter()
            .map(|r| (r.video.as_str(), r.occurrence, r.seen, r.item.is_some()))
            .collect::<Vec<_>>(),
        [("aaaaaaaaaaa", 2, t2, true), ("removed0001", 1, t1, false),]
    );
    assert!(
        playlist(
            &workspace,
            Playlist::new(SourceId::youtube("PLmissing"), "x").id()
        )
        .unwrap()
        .is_none()
    );

    // Search playlists by name, entry title (with kana folding), removed entry, and playlist ID.
    let by_name = search(&workspace, &LibraryQuery::new("겨울")).unwrap();
    assert_eq!(by_name.playlist_count, 1);
    assert_eq!(by_name.playlists[0].id, winter_id);
    assert_eq!(by_name.playlists[0].matched_entry, None);

    let by_entry = search(&workspace, &LibraryQuery::new("からおけ")).unwrap();
    assert_eq!(by_entry.playlist_count, 1);
    assert_eq!(by_entry.playlists[0].name, "Acoustic Sessions");
    assert_eq!(
        by_entry.playlists[0].matched_entry.as_deref(),
        Some("カラオケ 練習 모음")
    );

    // One matches by an entry and the other by name, and they list by name either way.
    let both = search(&workspace, &LibraryQuery::new("모음")).unwrap();
    let names: Vec<_> = both.playlists.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Acoustic Sessions", "겨울 선곡 모음"]);

    let by_removed = search(&workspace, &LibraryQuery::new("초기")).unwrap();
    assert_eq!(by_removed.playlist_count, 1);
    assert_eq!(by_removed.playlists[0].id, winter_id);
    assert_eq!(
        by_removed.playlists[0].matched_entry.as_deref(),
        Some("초기 목록에서 빠진 곡")
    );

    let by_id = search(&workspace, &LibraryQuery::new("PLwinter0001")).unwrap();
    assert_eq!(by_id.playlist_count, 1);
    assert_eq!(by_id.playlists[0].id, winter_id);
}

#[test]
fn a_playlist_shows_the_saved_one_of_two_items_and_looks_past_what_it_lacks() {
    use crate::archive::{
        Playlist,
        playlist::{Availability, Entry},
    };

    let mut fixture = library();
    let archive = fixture.archive.id();
    let held = |video| {
        let catalog = fixture.archive.catalog();
        let id = catalog.item_by_source(&SourceId::youtube(video)).unwrap();
        (id, &catalog.items[&id])
    };
    let ((saved, _), (listed, listed_entry)) = (held("aaaaaaaaaaa"), held("bbbbbbbbbbb"));
    // Neither rival has saved media, so one loses to it and the other competes by ID.
    let rivals = ["aaaaaaaaaaa", "bbbbbbbbbbb"].map(|video| {
        let record = Item::new("Rival", Some(SourceId::youtube(video)));
        let id = record.id();
        let rival = ItemEntry {
            record,
            ..listed_entry.clone()
        };
        fixture.workspace.save_item(archive, &rival).unwrap();
        id
    });
    let lowest = listed.min(rivals[1]);

    let unknown = |count: usize| (0..count).map(|n| format!("unknown{n:04}"));
    let mut shown = |source: &str, videos: Vec<String>| {
        let mut playlist = Playlist::new(SourceId::youtube(source), source);
        let entries = (0..).zip(videos).map(|(place, video)| {
            let entry = Entry {
                video,
                title: None,
                uploader: None,
                availability: Availability::Available,
            };
            (place, entry)
        });
        let at = Timestamp::UNIX_EPOCH;
        playlist.complete_read(entries.collect(), at).unwrap();
        let _saved = (fixture.archive)
            .save_playlist(&playlist, &mut fixture.workspace)
            .unwrap();
        let detail = super::playlist(&fixture.workspace, playlist.id())
            .unwrap()
            .unwrap();
        let listed = playlists(&fixture.workspace, None).unwrap();
        assert!(listed.contains(&detail.playlist));
        let items = detail.entries.into_iter().filter_map(|entry| entry.item);
        let items: Vec<_> = items.map(|item| item.id).collect();
        (detail.playlist.cover_item.map(|item| item.id), items)
    };
    let mut videos: Vec<_> = unknown(6).collect();
    assert_eq!(shown("PLnone", videos.clone()), (None, vec![]));
    videos.push("bbbbbbbbbbb".into());
    videos.extend(unknown(20).skip(6));
    let without_picture = shown("PLlisted", videos.clone());
    assert_eq!(without_picture, (Some(lowest), vec![lowest]));
    videos.push("aaaaaaaaaaa".into());
    assert_eq!(shown("PLsaved", videos), (Some(saved), vec![lowest, saved]));
}

#[test]
fn an_item_a_live_tab_lists_is_a_broadcast() {
    let mut fixture = library();
    let source = SourceId::youtube("UC0123456789abcdefghij_-");
    let owner = fixture
        .archive
        .catalog()
        .channel_by_source(&source)
        .unwrap();
    let _saved = fixture
        .archive
        .update_channel(owner, &mut fixture.workspace, |channel| {
            channel.set_order(source.clone(), Tab::Live, vec!["aaaaaaaaaaa".into()]);
            channel.set_order(source.clone(), Tab::Videos, vec!["bbbbbbbbbbb".into()]);
        })
        .unwrap();
    let results = fixture.search("", LibraryFilter::All);
    let broadcasts = results.items.iter().filter(|item| item.broadcast);
    let titles: Vec<_> = broadcasts.map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["겨울밤 라이브"]);

    let of = |kind| {
        let query = LibraryQuery {
            kind: Some(kind),
            ..LibraryQuery::new("")
        };
        search(&fixture.workspace, &query).unwrap()
    };
    assert_eq!(of(Tab::Live).items[0].title, "겨울밤 라이브");
    assert_eq!(
        (of(Tab::Live).counts.all, of(Tab::Shorts).counts.all),
        (1, 0)
    );
    assert_eq!(of(Tab::Videos).counts.all, 4);
}

#[test]
fn sorting_by_date_keeps_the_order_that_listings_settle() {
    let mut fixture = Fixture::new();
    let source = SourceId::youtube("UC0123456789abcdefghij_-");
    let owner = fixture.channel("Creator", vec![source.clone()]);
    let other = fixture.channel("Other", vec![]);
    let ids = ["short000001", "short000002", "short000003", "short000004"];
    for id in ids {
        let item = Item::new(id, Some(SourceId::youtube(id)));
        let _ = (fixture.archive)
            .create_item(owner, &item, None, &[], &mut fixture.workspace)
            .unwrap();
    }
    fixture.item(owner, "dated", Some("short000005"), 5, false);
    fixture.item(other, "newer", None, 9, false);
    fixture.item(other, "older", None, 2, false);
    let _ = fixture
        .archive
        .update_channel(owner, &mut fixture.workspace, |channel| {
            let videos = [ids[0], ids[1], "short000005", ids[2], ids[3]];
            channel.set_order(source.clone(), Tab::Shorts, videos.map(Into::into).into());
        })
        .unwrap();
    let titles = |sort| {
        let mut query = LibraryQuery::new("");
        query.scope.sort = sort;
        let found = search(&fixture.workspace, &query).unwrap();
        found.items.into_iter().map(|i| i.title).collect::<Vec<_>>()
    };
    // The two below the last dated one have no known time, so they come last either way.
    assert_eq!(
        titles(SearchSort::Newest),
        ["newer", ids[0], ids[1], "dated", "older", ids[2], ids[3]]
    );
    assert_eq!(
        titles(SearchSort::Oldest),
        ["older", "dated", ids[1], ids[0], "newer", ids[3], ids[2]]
    );
}

#[test]
fn only_what_is_listed_as_live_is_on_air() {
    let mut fixture = library();
    let owner = fixture
        .archive
        .catalog()
        .channel_by_source(&SourceId::youtube("UC0123456789abcdefghij_-"))
        .unwrap();
    let at = Timestamp::UNIX_EPOCH;
    fixture.workspace.subscribe(owner, at).unwrap();
    for (video, broadcast) in [
        ("aaaaaaaaaaa", Some(Broadcast::Live)),
        ("bbbbbbbbbbb", Some(Broadcast::Upcoming { scheduled: None })),
    ] {
        let item = (fixture.archive.catalog())
            .item_by_source(&SourceId::youtube(video))
            .unwrap();
        let listing = Listing {
            channel: owner,
            subscribed: at,
            scanned: true,
        };
        let sighting = Sighting {
            published: None,
            broadcast: Some(broadcast),
            aired: false,
            seen: at,
        };
        fixture
            .workspace
            .record_discovery(&listing, item, &sighting)
            .unwrap();
    }
    let titles = |workspace: &Workspace| -> Vec<_> {
        (on_air(workspace).unwrap().into_iter())
            .map(|item| item.title)
            .collect()
    };
    assert_eq!(titles(&fixture.workspace), ["겨울밤 라이브"]);
    edit(&mut fixture, "겨울밤 라이브", |work| {
        work.hidden = true
    });
    assert!(titles(&fixture.workspace).is_empty());
}
