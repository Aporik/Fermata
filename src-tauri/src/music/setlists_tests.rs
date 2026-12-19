use fermata_core::archive::music::{Choice, Observation, Snapshot, SourceKind};
use fermata_core::archive::{Archive, Channel, Item, SourceId};
use fermata_core::music::{NewRow, RowKey};

use super::*;

/// A Library over a disposable Archive with one broadcast and its pinned setlist comment, and a
/// music folder without a song database. The folder comes first, so a destructuring `let`
/// drops it last, after the Library closes its files.
fn library() -> (tempfile::TempDir, Library, SongDb, ItemId, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = Workspace::open(dir.path().join("index.db")).unwrap();
    let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
    let _: archive::Saved = archive.create_channel(&channel, &mut workspace).unwrap();
    let item = Item::new("【歌枠】Night", Some(SourceId::youtube("video")));
    let _: archive::Saved = archive
        .create_item(channel.id(), &item, None, &[], &mut workspace)
        .unwrap();
    let snapshot = Snapshot {
        kind: SourceKind::Comment,
        id: "c1".into(),
        text: "0:10 Sora / Kumo\n3:00 MC\n6:00 Ame / Kumo".into(),
        stamps: Vec::new(),
        author_handle: Some("@listener".into()),
        author_channel_id: None,
        observed: Timestamp::from_second(0).unwrap(),
    };
    let hash = snapshot.hash();
    let seen = Observation::Seen {
        snapshot,
        pinned: true,
        uploader: false,
    };
    let _: archive::Saved = archive
        .save_setlist_sources(item.id(), [seen], &mut workspace)
        .unwrap();
    drop(workspace);
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    let db = SongDb::new(dir.path().join("music"));
    (dir, library, db, item.id(), hash)
}

#[test]
fn edits_check_the_revision_and_link_user_songs_without_a_database() {
    let (_dir, library, db, item, hash) = library();
    let view = view_of(&library, &db, item).unwrap();
    assert_eq!(view.view.shown, Some(Choice::Snapshot(hash.clone())));
    assert_eq!(view.view.rows.len(), 3);
    assert!(view.view.rows[0].first && !view.view.rows[1].first);

    let song = create(&library, " Sora ", "Kumo").unwrap();
    assert_eq!(
        suggest(&library, &db, "so").unwrap(),
        std::slice::from_ref(&song)
    );
    assert!(suggest(&library, &db, "x").unwrap().is_empty());
    let link = Edit::Change {
        row: RowKey::Line {
            snapshot: hash.clone(),
            line: 3,
        },
        change: music::Change {
            links: Some(vec![song.clone()]),
            ..music::Change::default()
        },
    };
    let linked = edit(&library, &db, item, 0, link.clone()).unwrap();
    assert_eq!(linked.view.revision, 1);
    // The new song also matches the first line by itself.
    assert_eq!(linked.view.rows[0].links, std::slice::from_ref(&song));
    assert_eq!(linked.view.rows[2].links, [song]);
    assert_eq!(edit(&library, &db, item, 0, link), Err(CHANGED.into()));

    let add = Edit::Add {
        from: Some(Choice::Snapshot(hash)),
        row: NewRow {
            start: Some(500.0),
            title: "Kaze".into(),
            artist: Some("Fuu".into()),
            non_song: false,
            links: Vec::new(),
        },
    };
    let added = edit(&library, &db, item, 1, add).unwrap();
    assert!(matches!(added.view.shown, Some(Choice::Authored(_))));
    assert_eq!(added.view.candidates.len(), 2);
    let found = search(&library, &db, "kaze fuu").unwrap();
    assert_eq!(found.count, 1);
    assert_eq!(found.lines[0].start, Some(500.0));
    assert_eq!(
        search(&library, &db, "sora").unwrap().lines[0].songs[0].title,
        "Sora"
    );
}
