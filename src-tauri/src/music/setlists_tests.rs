use fermata_core::archive::music::{Choice, Observation, Snapshot, SourceKind};
use fermata_core::archive::{Archive, Channel, Item, SourceId};
use fermata_core::music::{NewRow, RowKey};

use super::*;

/// A Library over a disposable Archive with one broadcast and its pinned setlist comment, and a
/// music folder without a song database. The folder comes first, so a destructuring `let`
/// drops it last, after the Library closes its files.
fn library() -> (tempfile::TempDir, Library, ItemId, String) {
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
    (dir, library, item.id(), hash)
}

#[test]
fn edits_check_the_revision_and_link_user_songs_without_a_database() {
    let (_dir, library, item, hash) = library();
    let view = view_of(
        &library,
        item,
        &played(&library, item, On::Item, None).unwrap(),
    )
    .unwrap();
    assert_eq!(view.view.shown, Some(Choice::Snapshot(hash.clone())));
    assert_eq!(view.view.rows.len(), 3);
    assert!(view.view.rows[0].first && !view.view.rows[1].first);

    let song = create(&library, " Sora ", "Kumo").unwrap();
    assert_eq!(
        suggest(&library, "so").unwrap(),
        std::slice::from_ref(&song)
    );
    assert!(suggest(&library, "x").unwrap().is_empty());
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
    let linked = edit(&library, item, 0, link.clone(), On::Item, None).unwrap();
    assert_eq!(linked.view.revision, 1);
    // The new song also matches the first line by itself.
    assert_eq!(linked.view.rows[0].links, std::slice::from_ref(&song));
    assert_eq!(linked.view.rows[2].links, [song]);
    assert_eq!(
        edit(&library, item, 0, link, On::Item, None),
        Err(CHANGED.into())
    );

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
    let added = edit(&library, item, 1, add, On::Item, None).unwrap();
    assert!(matches!(added.view.shown, Some(Choice::Authored(_))));
    assert_eq!(added.view.candidates.len(), 2);
    let found = search(&library, &SearchScope::new("kaze fuu"), || Ok(())).unwrap();
    assert_eq!(found.count, 1);
    assert_eq!(found.lines[0].line.start, Some(500.0));
    assert_eq!(
        search(&library, &SearchScope::new("sora"), || Ok(()))
            .unwrap()
            .lines[0]
            .line
            .songs[0]
            .title,
        "Sora"
    );
}

#[test]
fn only_a_broadcasts_title_puts_the_setlist_on() {
    let (_dir, library, item, _) = library();
    let singing = || {
        let played = played(&library, item, On::Item, None).unwrap();
        view_of(&library, item, &played).unwrap().view.singing
    };
    assert!(!singing());
    let channel = lock(&library.archive).catalog().items[&item].owner;
    let _: archive::Saved = lock(&library.archive)
        .update_channel(channel, &mut lock(&library.workspace), |channel| {
            let source = SourceId::youtube("UC-creator");
            channel.set_order(source, Tab::Live, vec!["video".into()]);
        })
        .unwrap();
    assert!(singing());
}

#[test]
fn an_item_without_media_has_tracks_only_on_the_online_video() {
    let (_dir, library, item, _) = library();
    assert!(
        (view_of(
            &library,
            item,
            &played(&library, item, On::Item, None).unwrap()
        )
        .unwrap()
        .tracks)
            .is_empty()
    );
    let online = view_of(
        &library,
        item,
        &played(&library, item, On::Remote, Some(600.0)).unwrap(),
    )
    .unwrap();
    let tracks: Vec<_> = (online.tracks.iter())
        .map(|t| (t.title.as_str(), t.start, t.end, t.estimated))
        .collect();
    assert_eq!(
        tracks,
        [("Sora", 10.0, 180.0, true), ("Ame", 360.0, 600.0, true)]
    );
    assert_eq!(online.view.rows[0].start.unwrap().at, Some(10.0));
    // Before the embed tells its length, the rows still place.
    let unknown = view_of(
        &library,
        item,
        &played(&library, item, On::Remote, None).unwrap(),
    )
    .unwrap();
    let ends: Vec<_> = (unknown.tracks.iter()).map(|t| (t.start, t.end)).collect();
    assert_eq!(ends, [(10.0, 180.0), (360.0, 720.0)]);
}

#[test]
fn a_refresh_by_hand_waits_for_the_setlist_thread() {
    let (_dir, library, item, _) = library();
    assert_eq!(check_state(&library, item), Ok(Manual::Idle));
    assert_eq!(refresh_check(&library, item), Ok(Manual::Waiting));
    assert_eq!(check_state(&library, item), Ok(Manual::Waiting));
    let check = lock(&library.workspace)
        .setlist_check(item)
        .unwrap()
        .unwrap();
    // Automation is off, and the check runs anyway.
    assert!(check.next(false).is_some());
    let gone: ItemId = "00000000-0000-4000-8000-000000000000".parse().unwrap();
    assert!(refresh_check(&library, gone).is_err());
}

#[test]
fn a_refresh_matches_the_songs_saved_while_it_derived() {
    let (_dir, library, ..) = library();
    std::thread::scope(|scope| {
        let saves = scope.spawn(|| {
            for number in 0..20 {
                create(&library, &format!("Song {number}"), "Kumo").unwrap();
            }
        });
        while !saves.is_finished() {
            let (mut workspace, songs) = refreshed(&library).unwrap();
            let saved = library.songs.open(&workspace.user_songs().unwrap());
            assert_eq!(songs.stamp, saved.stamp);
            assert!(workspace.stale_song_lines(&saved.stamp).unwrap().is_empty());
        }
    });
}
