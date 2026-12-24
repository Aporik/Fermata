use jiff::Timestamp;
use tempfile::TempDir;

use super::*;
use crate::archive::music::{Correction, Observation, Setlist, Snapshot, SourceKind, UserSong};
use crate::archive::{Archive, Channel, ChannelId, Item, Published, SourceId};
use crate::library::{LibraryQuery, SearchScope, SearchSort, search, search_songs};
use crate::music::UserSongs;
use crate::music::stats::Play;

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    _dir: TempDir,
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive,
            workspace,
            channel: channel.id(),
            _dir: dir,
        }
    }

    /// A broadcast that started at `second`, with one comment.
    fn broadcast(&mut self, video: &str, second: i64, text: &str) -> (ItemId, String) {
        let mut item = Item::new(video, Some(SourceId::youtube(video)));
        item.published = Some(Published::Exact { at: at(second) });
        let _ = (self.archive)
            .create_item(self.channel, &item, None, &[], &mut self.workspace)
            .unwrap();
        let snapshot = Snapshot {
            kind: SourceKind::Comment,
            id: format!("c-{video}"),
            text: text.into(),
            stamps: Vec::new(),
            author_handle: None,
            author_channel_id: None,
            observed: at(second + 3600),
        };
        let hash = snapshot.hash();
        let seen = Observation::Seen {
            snapshot,
            pinned: true,
            uploader: false,
        };
        let _ = (self.archive)
            .save_setlist_sources(item.id(), [seen], &mut self.workspace)
            .unwrap();
        (item.id(), hash)
    }

    fn refresh(&mut self, stamp: &str) {
        let songs = self.workspace.music().unwrap().songs;
        let users = UserSongs::new(songs.values());
        self.workspace.refresh_song_lines(&users, stamp).unwrap();
    }

    fn titles(&self, query: &str) -> Vec<String> {
        let found = search_songs(&self.workspace, &SearchScope::new(query)).unwrap();
        (found.lines.into_iter())
            .map(|hit| format!("{}:{}", hit.item.title, hit.line.songs[0].title))
            .collect()
    }
}

fn firsts(f: &Fixture, item: ItemId) -> Vec<u32> {
    let mut lines: Vec<u32> = (f.workspace.first_performances(item).unwrap().into_iter())
        .map(|key| match key {
            RowKey::Line { line, .. } => line,
            RowKey::Authored { .. } => 0,
        })
        .collect();
    lines.sort_unstable();
    lines
}

#[test]
fn song_lines_follow_corrections_and_catalog_changes_and_mark_first_performances() {
    let mut f = Fixture::new();
    let (older, _) = f.broadcast(
        "older",
        1000,
        "0:10 Sora / Kumo\n3:00 Ame / Kumo\n6:00 Sora / Kumo",
    );
    let (newer, hash) = f.broadcast(
        "newer",
        5000,
        "0:10 Sora / Kumo\n3:00 雑談\n6:00 Kaze / Fuu\n9:00 Hidden / Kumo",
    );
    f.refresh("none");
    assert_eq!(f.titles("sora"), ["newer:Sora", "older:Sora", "older:Sora"]);
    // Comment times place only on the online video's seconds, where the hits play.
    let found = search_songs(&f.workspace, &SearchScope::new("sora")).unwrap();
    let times: Vec<_> = (found.lines.iter())
        .map(|hit| (hit.line.start, hit.line.remote, hit.line.play))
        .collect();
    let online = |at| (None, Some(at), Some(Play::Online));
    assert_eq!(times, [online(10.0), online(10.0), online(360.0)]);
    assert!(f.titles("雑談").is_empty());
    assert!(f.titles("").is_empty());
    assert_eq!(firsts(&f, older), [1, 2]);
    assert_eq!(firsts(&f, newer), [3, 4]);

    let mut edit = Setlist::new(newer);
    edit.corrections.push(Correction {
        snapshot: hash.clone(),
        line: 4,
        start: None,
        non_song: None,
        removed: true,
        links: None,
    });
    let _ = (f.archive)
        .save_setlist(edit, at(9000), &mut f.workspace)
        .unwrap();
    // A new user song links the older broadcast's `Ame` once the catalog stamp changes.
    let song = UserSong::new("Ame".into(), "Kumo".into(), at(9001));
    let _ = f.archive.create_user_song(&song, &mut f.workspace).unwrap();
    f.refresh("none");
    assert!(f.titles("hidden").is_empty());
    assert_eq!(f.titles("ame kumo"), ["older:Ame"]);
    let lines = f.workspace.song_lines().unwrap();
    assert!(lines[&older][1].songs[0].key.starts_with("text:"));
    f.refresh("user songs");
    let lines = f.workspace.song_lines().unwrap();
    assert!(lines[&older][1].songs[0].key.starts_with("user:"));
    assert_eq!(lines[&newer].len(), 2);
}

#[test]
fn an_item_found_only_by_a_song_carries_its_first_matching_line() {
    let mut f = Fixture::new();
    let (sung, _) = f.broadcast(
        "sung",
        1000,
        "0:10 Ame / Kumo\n3:00 Sora / Kumo\n6:00 Sora / Kumo",
    );
    let (named, _) = f.broadcast("sora", 500, "0:10 Sora / Kumo");
    let other = Channel::new("Another", vec![SourceId::youtube("UC-another")]);
    let _ = f.archive.create_channel(&other, &mut f.workspace).unwrap();
    let creator = std::mem::replace(&mut f.channel, other.id());
    let (last, _) = f.broadcast("last", 2000, "0:20 Sora / Kumo");
    f.refresh("none");

    let ask = |edit: fn(&mut LibraryQuery)| {
        let mut query = LibraryQuery::new("sora kumo");
        edit(&mut query);
        search(&f.workspace, &query).unwrap()
    };
    let ids = |edit| -> Vec<ItemId> { ask(edit).items.iter().map(|item| item.id).collect() };
    assert_eq!(ids(|_| {}), [last, sung, named]);
    assert_eq!(
        ids(|q| q.scope.sort = SearchSort::Oldest),
        [named, sung, last]
    );

    let found = ask(|_| {});
    assert_eq!(found.lines[&sung].remote, Some(180.0));
    assert_eq!(found.item_channels, [creator, other.id()].into());

    // A title match shows no line, and goes by date among the ones that do.
    let query = LibraryQuery::new("sora");
    let titled = search(&f.workspace, &query).unwrap();
    assert_eq!(titled.items[2].id, named);
    assert!(titled.lines.contains_key(&sung) && !titled.lines.contains_key(&named));

    let mut query = LibraryQuery::new("sora");
    query.scope.channel = Some(creator);
    query.scope.limit = 1;
    let narrow = search(&f.workspace, &query).unwrap();
    assert_eq!((narrow.items.len(), narrow.counts.all), (1, 2));
    assert_eq!(narrow.item_channels.len(), 2);
    let lines = search_songs(&f.workspace, &query.scope).unwrap();
    assert_eq!(
        (lines.lines.len(), lines.count, lines.channels.len()),
        (1, 3, 2)
    );
    query.scope.sort = SearchSort::Oldest;
    let lines = search_songs(&f.workspace, &query.scope).unwrap();
    assert_eq!(lines.lines[0].item.id, named);
}

#[test]
fn a_song_search_reads_each_line_folded_and_apart() {
    let mut f = Fixture::new();
    f.broadcast(
        "v",
        1000,
        "0:10 ｱｲﾄﾞﾙ / ＹＯＡＳＯＢＩ\n3:00 カブトムシ / aiko\n6:00 ㌔ \"100%\" / Café",
    );
    // A song title may hold a line break. Its line still takes one place.
    let broken = UserSong::new("Two\nLines".into(), "Kumo".into(), at(1));
    let _ = (f.archive)
        .create_user_song(&broken, &mut f.workspace)
        .unwrap();
    let (item, hash) = f.broadcast("w", 500, "0:10 Broken / Kumo\n3:00 夜に駆ける / Yoasobi");
    let link = SongLink {
        kind: crate::archive::music::SongKind::User,
        id: broken.id().to_string(),
        title: broken.title.clone(),
        artist: broken.artist.clone(),
        recording: None,
    };
    let mut edit = Setlist::new(item);
    edit.corrections = vec![Correction {
        links: Some(vec![link]),
        ..correction(&hash, 1)
    }];
    let _ = (f.archive)
        .save_setlist(edit, at(9000), &mut f.workspace)
        .unwrap();
    f.refresh("none");
    let raw = |query: &str| -> Vec<String> {
        let found = search_songs(&f.workspace, &SearchScope::new(query)).unwrap();
        assert_eq!(found.count as usize, found.lines.len(), "{query}");
        (found.lines.iter())
            .map(|hit| hit.line.songs[0].title.clone())
            .collect()
    };
    assert_eq!(raw("アイドル"), ["ｱｲﾄﾞﾙ"]);
    assert_eq!(raw("yoasobi あいどる"), ["ｱｲﾄﾞﾙ"]);
    assert_eq!(raw("yoasobi"), ["ｱｲﾄﾞﾙ", "夜に駆ける"]);
    assert_eq!(raw("かぶとむし ＡＩＫＯ"), ["カブトムシ"]);
    assert_eq!(raw("キロ \"100% CAFE\u{301}"), ["㌔ \"100%\""]);
    assert_eq!(raw("lines two"), ["Two\nLines"]);
    // Both words are on the item, but on no one line.
    assert!(raw("アイドル aiko").is_empty());
    assert!(raw("カフトムシ").is_empty());
}

#[test]
fn schema_31_fills_the_columns_that_searches_filter_by() {
    let mut f = Fixture::new();
    let (kept, _) = f.broadcast("kept", 1000, "0:10 ソラ / Kumo\n3:00 Ame / Kumo");
    let (older, _) = f.broadcast("older", 2000, "0:10 Kaze / Fuu");
    f.refresh("none");
    let lines = f.workspace.song_lines().unwrap();
    f.workspace
        .db
        .execute_batch(
            "ALTER TABLE setlist_lines DROP COLUMN keys;
             ALTER TABLE setlist_lines DROP COLUMN folded;
             DROP INDEX items_by_owner; PRAGMA user_version = 31;",
        )
        .unwrap();
    // Lines of a shape that this version cannot read.
    f.workspace
        .db
        .execute(
            "UPDATE setlist_lines SET stamp = 'old', lines = '[{\"raw\":\"\"}]' WHERE item = ?1",
            [older.to_string()],
        )
        .unwrap();
    f.workspace = Workspace::open(f._dir.path().join("workspace.db")).unwrap();

    assert_eq!(stale(&mut f, "none"), [older.to_string()]);
    assert_eq!(f.workspace.song_lines().unwrap()[&kept], lines[&kept]);
    assert_eq!(f.titles("そら"), ["kept:ソラ"]);
    let key = &lines[&kept][1].songs[0].key;
    assert!((f.workspace.song_lines_with(key).unwrap().keys()).eq([&kept]));
    f.refresh("none");
    assert_eq!(f.workspace.song_lines().unwrap(), lines);
    assert_eq!(firsts(&f, older), [1]);

    let plan: Vec<String> = (f.workspace.db)
        .prepare(
            "EXPLAIN QUERY PLAN SELECT lines FROM setlist_lines
             WHERE item IN (SELECT id FROM items WHERE owner = '')",
        )
        .unwrap()
        .query_map([], |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let index = "SEARCH items USING COVERING INDEX items_by_owner (owner=?)";
    assert!(plan.iter().any(|step| step == index), "{plan:?}");
    assert!(
        plan.iter().all(|step| !step.starts_with("SCAN")),
        "{plan:?}"
    );
}

fn misses(f: &Fixture) -> Vec<(String, String)> {
    (f.workspace.song_misses().unwrap().into_iter())
        .map(|query| (query.title, query.artist))
        .collect()
}

fn correction(hash: &str, line: usize) -> Correction {
    Correction {
        snapshot: hash.to_owned(),
        line,
        start: None,
        non_song: None,
        removed: false,
        links: None,
    }
}

#[test]
fn only_lines_that_missed_every_layer_go_to_the_online_lookup() {
    let mut f = Fixture::new();
    // Two user songs share a title and artist, so `Twin / Kumo` is ambiguous.
    for second in [1, 2] {
        let twin = UserSong::new("Twin".into(), "Kumo".into(), at(second));
        let _ = f.archive.create_user_song(&twin, &mut f.workspace).unwrap();
    }
    let mine = UserSong::new("Mine".into(), "Kumo".into(), at(3));
    let _ = f.archive.create_user_song(&mine, &mut f.workspace).unwrap();
    let (item, hash) = f.broadcast(
        "v",
        1000,
        "0:10 Miss / Band\n1:00 Twin / Kumo\n2:00 Unlinked / Band\n3:00 Relinked / Band\n\
         4:00 Removed / Band\n5:00 Solo\n6:00 Miss / Band\n7:00 Retimed / Band",
    );
    let mut edit = Setlist::new(item);
    let link = SongLink {
        kind: crate::archive::music::SongKind::User,
        id: mine.id().to_string(),
        title: mine.title.clone(),
        artist: mine.artist.clone(),
        recording: None,
    };
    edit.corrections = vec![
        Correction {
            links: Some(Vec::new()),
            ..correction(&hash, 3)
        },
        Correction {
            links: Some(vec![link]),
            ..correction(&hash, 4)
        },
        Correction {
            removed: true,
            ..correction(&hash, 5)
        },
        Correction {
            start: Some(crate::archive::music::SetlistTime {
                clock: crate::archive::music::Timebase::RemoteVod,
                seconds: 430.0,
            }),
            ..correction(&hash, 8)
        },
    ];
    let _ = (f.archive)
        .save_setlist(edit, at(9000), &mut f.workspace)
        .unwrap();
    f.refresh("users");
    let lines = f.workspace.song_lines().unwrap();
    let twin = (lines[&item].iter()).find(|line| line.raw.contains("Twin"));
    assert!(twin.is_some_and(|line| line.links.is_empty() && !line.missed));
    assert_eq!(
        misses(&f),
        [
            ("Miss".to_owned(), "Band".to_owned()),
            ("Retimed".to_owned(), "Band".to_owned())
        ]
    );

    // A song the catalog learns later is no longer a miss.
    let found = UserSong::new("Miss".into(), "Band".into(), at(9001));
    let _ = f
        .archive
        .create_user_song(&found, &mut f.workspace)
        .unwrap();
    f.refresh("more users");
    assert_eq!(misses(&f), [("Retimed".to_owned(), "Band".to_owned())]);
}

#[test]
fn authored_lines_never_go_to_the_online_lookup() {
    let mut f = Fixture::new();
    let (item, _) = f.broadcast("v", 1000, "0:10 Miss / Band");
    let mut setlist = Setlist::new(item);
    let mut row = crate::archive::music::AuthoredRow::new("Typed".into());
    row.artist = Some("Band".into());
    let list = crate::archive::music::AuthoredList::new(vec![row]);
    setlist.choice = Some(crate::archive::music::Choice::Authored(list.id()));
    setlist.authored.push(list);
    let _ = (f.archive)
        .save_setlist(setlist, at(9000), &mut f.workspace)
        .unwrap();
    f.refresh("none");
    assert_eq!(f.workspace.song_lines().unwrap()[&item].len(), 1);
    assert!(misses(&f).is_empty());
}

/// The items whose lines a refresh with `stamp` would derive again.
fn stale(f: &mut Fixture, stamp: &str) -> Vec<String> {
    let found = f.workspace.stale_song_lines(stamp).unwrap();
    (found.changed.into_iter().map(|item| item.item))
        .chain(found.gone)
        .collect()
}

#[test]
fn a_refresh_sees_every_write_since_the_last_one() {
    let mut f = Fixture::new();
    let (first, hash) = f.broadcast("first", 1000, "0:10 Sora / Kumo\n3:00 Ame / Kumo");
    let (second, _) = f.broadcast("second", 2000, "0:10 Kaze / Fuu");
    f.refresh("none");
    assert!(stale(&mut f, "none").is_empty());
    assert_eq!(stale(&mut f, "other catalog").len(), 2);

    // The item's record, then its setlist.
    let _ = (f.archive)
        .update_item(first, None, &[], &mut f.workspace, |item| {
            item.title = "Renamed".into();
        })
        .unwrap();
    assert_eq!(stale(&mut f, "none"), [first.to_string()]);
    f.refresh("none");
    let mut edit = Setlist::new(first);
    edit.corrections.push(Correction {
        removed: true,
        ..correction(&hash, 1)
    });
    let _ = (f.archive)
        .save_setlist(edit, at(9000), &mut f.workspace)
        .unwrap();
    assert_eq!(stale(&mut f, "none"), [first.to_string()]);
    f.refresh("none");
    assert!(f.titles("sora").is_empty());

    // New sources of a new item.
    let (third, _) = f.broadcast("third", 3000, "0:10 Sora / Kumo");
    assert_eq!(stale(&mut f, "none"), [third.to_string()]);
    f.refresh("none");
    assert_eq!(f.titles("sora"), ["third:Sora"]);

    // An item that left the Archive leaves through a rebuild.
    let folder = f.archive.item_folder(second).unwrap();
    std::fs::rename(&folder, f._dir.path().join("moved")).unwrap();
    f.archive.rescan().unwrap();
    f.archive.reindex(&mut f.workspace).unwrap();
    assert_eq!(stale(&mut f, "none"), [second.to_string()]);
    f.refresh("none");
    assert!(!f.workspace.song_lines().unwrap().contains_key(&second));
}

#[test]
fn a_refresh_without_a_write_reads_no_item_until_another_connection_commits() {
    let mut f = Fixture::new();
    let (item, _) = f.broadcast("v", 1000, "0:10 Sora / Kumo");
    f.refresh("none");
    let written = f.workspace.song_lines_written();
    // Behind the back of the methods that say what they write.
    let forget = "UPDATE setlist_lines SET stamp = '', lines = '[]'";
    f.workspace.db.execute(forget, []).unwrap();
    f.refresh("none");
    assert!(f.titles("sora").is_empty());
    assert_eq!(f.workspace.song_lines_written(), written);

    let other = rusqlite::Connection::open(f._dir.path().join("workspace.db")).unwrap();
    let damage = "UPDATE setlist_lines SET stamp = 'other'";
    other.execute(damage, []).unwrap();
    f.refresh("none");
    assert_eq!(f.titles("sora"), ["v:Sora"]);
    assert_ne!(f.workspace.song_lines_written(), written);
    other
        .execute("DELETE FROM music WHERE id = ?1", [item.to_string()])
        .unwrap();
    f.refresh("none");
    assert!(f.workspace.song_lines().unwrap().is_empty());
}

#[test]
fn lines_derived_without_the_workspace_never_hide_a_write_made_meanwhile() {
    let mut f = Fixture::new();
    let (item, hash) = f.broadcast("v", 1000, "0:10 Sora / Kumo\n3:00 Ame / Kumo");
    f.refresh("none");
    let remove = |f: &mut Fixture, line| {
        let mut edit = Setlist::new(item);
        if let Some(saved) = f.archive.catalog().music.setlists.get(&item) {
            edit = saved.clone();
        }
        edit.corrections = vec![Correction {
            removed: true,
            ..correction(&hash, line)
        }];
        let _ = (f.archive)
            .save_setlist(edit, at(9000), &mut f.workspace)
            .unwrap();
    };
    for catalog in ["none", "other catalog"] {
        remove(&mut f, 2);
        let read = f.workspace.stale_song_lines(catalog).unwrap();
        remove(&mut f, 1);
        // Another request brings the lines up to date before the older ones arrive.
        f.refresh(catalog);
        let older = read.derive(&UserSongs::new([])).unwrap();
        f.workspace.save_song_lines(&older).unwrap();
        assert_eq!(f.titles("sora"), ["v:Sora"]);
        f.refresh(catalog);
        assert!(f.titles("sora").is_empty());
    }
}

#[test]
fn saved_lines_are_checked_again_only_after_a_write() {
    let mut f = Fixture::new();
    let (first, _) = f.broadcast("first", 1000, "0:10 Sora / Kumo");
    let (second, _) = f.broadcast("second", 2000, "0:10 Kaze / Fuu");
    // Lines that were not saved stay stale.
    assert_eq!(stale(&mut f, "none").len(), 2);
    assert_eq!(stale(&mut f, "none").len(), 2);

    let read = f.workspace.stale_song_lines("none").unwrap();
    let _ = (f.archive)
        .update_item(first, None, &[], &mut f.workspace, |item| {
            item.title = "Renamed".into();
        })
        .unwrap();
    let fresh = read.derive(&UserSongs::new([])).unwrap();
    f.workspace.save_song_lines(&fresh).unwrap();
    // Behind the back of the methods that say what they write.
    let forget = "UPDATE setlist_lines SET stamp = ''";
    f.workspace.db.execute(forget, []).unwrap();
    assert_eq!(stale(&mut f, "none"), [first.to_string()]);
    // A full check sees both.
    f.workspace.checked = None;
    assert_eq!(stale(&mut f, "none").len(), 2);
    assert!(f.workspace.song_lines().unwrap().contains_key(&second));
}
