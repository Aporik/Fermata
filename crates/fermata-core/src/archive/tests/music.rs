use super::*;
use crate::archive::music::*;
use jiff::Timestamp;

const ORIGINAL: &str = "0:00 星\n2:00 Moon\n5:00 Sun";
const EDITED: &str = "0:00 Stars\n2:00 Moon\n5:00 Sun";
const THIRD: &str = "0:00 Sky\n2:00 Moon\n5:00 Sun";

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

fn snapshot(text: &str, second: i64) -> Snapshot {
    Snapshot {
        kind: SourceKind::Comment,
        id: "c1".into(),
        text: text.into(),
        stamps: vec![Stamp { start: 0, end: 4 }],
        author_handle: Some("@listener".into()),
        author_channel_id: Some("UC-listener".into()),
        observed: at(second),
    }
}

fn observe(f: &mut Fixture, item: ItemId, text: &str, second: i64) -> String {
    let snapshot = snapshot(text, second);
    let hash = snapshot.hash();
    let seen = Observation::Seen {
        snapshot,
        pinned: second == 0,
        uploader: second != 0,
    };
    indexed(
        f.archive
            .save_setlist_sources(item, [seen], &mut f.workspace),
    );
    hash
}

fn medley(song: &UserSong) -> Vec<SongLink> {
    vec![
        SongLink {
            kind: SongKind::Work,
            id: Uuid::new_v4().to_string(),
            title: "First".into(),
            artist: "Quartet".into(),
            recording: Some(Uuid::new_v4()),
        },
        SongLink {
            kind: SongKind::ArtistTitle,
            id: format!("{}:second", Uuid::new_v4()),
            title: "Second".into(),
            artist: "Trio".into(),
            recording: None,
        },
        SongLink {
            kind: SongKind::User,
            id: song.id().to_string(),
            title: song.title.clone(),
            artist: song.artist.clone(),
            recording: None,
        },
    ]
}

fn correction(hash: &str, line: usize, links: Option<Vec<SongLink>>) -> Correction {
    Correction {
        snapshot: hash.into(),
        line,
        start: Some(SetlistTime {
            clock: Timebase::RemoteVod,
            seconds: 0.25,
        }),
        non_song: Some(false),
        removed: false,
        links,
    }
}

#[test]
fn copied_archive_keeps_evidence_and_the_corrected_choice_without_media_or_a_database() {
    let mut f = Fixture::new();
    let item = f.add_item("Broadcast", Some("video"));
    let original = observe(&mut f, item, ORIGINAL, 0);
    assert_eq!(
        original,
        "9a16b3606f387b0c56d816139a179fe3b7c68f8363e557ca0aeffe2d402af901"
    );
    let mut edit = Setlist::new(item);
    edit.choice = Some(Choice::Snapshot(original.clone()));
    indexed(f.archive.save_setlist(edit, at(1), &mut f.workspace));
    let edited = observe(&mut f, item, EDITED, 2);
    let music = &f.archive.catalog().music;
    let mut edit = music.setlists[&item].clone();
    assert_eq!(
        edit.selected(music.sources.get(&item)),
        Some(Choice::Snapshot(edited.clone()))
    );
    let song = UserSong::new("Third".into(), "Duo".into(), at(3));
    indexed(f.archive.create_user_song(&song, &mut f.workspace));
    let links = medley(&song);
    edit.corrections = vec![
        correction(&edited, 1, Some(links.clone())),
        correction(&edited, 2, Some(vec![])),
        Correction {
            removed: true,
            ..correction(&edited, 3, None)
        },
    ];
    indexed(f.archive.save_setlist(edit, at(4), &mut f.workspace));
    let hidden = observe(&mut f, item, THIRD, 5);
    let mut edit = f.archive.catalog().music.setlists[&item].clone();
    edit.deleted.insert(hidden.clone());
    indexed(f.archive.save_setlist(edit, at(6), &mut f.workspace));
    let path = f.item_dir(item).join("setlist.json");
    let bytes = fs::read(&path).unwrap();
    observe(&mut f, item, EDITED, 7);
    observe(&mut f, item, THIRD, 8);
    observe(&mut f, item, ORIGINAL, 9);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(f.workspace.music().unwrap(), f.archive.catalog().music);

    let copy = f.dir.path().join("copy");
    copy_tree(f.archive.root(), &copy);
    let mut archive = Archive::open(&copy).unwrap();
    assert!(archive.catalog().problems.is_empty());
    assert!(archive.catalog().items[&item].record.versions().is_empty());
    let mut workspace = Workspace::open(f.dir.path().join("fresh.db")).unwrap();
    archive.reindex(&mut workspace).unwrap();
    let music = workspace.music().unwrap();
    assert_eq!(music, f.archive.catalog().music);
    let offline = Archive::disconnected(&copy, &workspace).unwrap().unwrap();
    assert_eq!(offline.catalog().music, music);
    let evidence = &music.sources[&item];
    assert_eq!(evidence.snapshots().len(), 3);
    assert_eq!(evidence.snapshots()[&original], snapshot(ORIGINAL, 0));
    assert_eq!(evidence.snapshots()[&edited], snapshot(EDITED, 2));
    assert_eq!(evidence.snapshots()[&hidden], snapshot(THIRD, 5));
    let state = evidence.source(&edited).unwrap();
    assert_eq!(state.latest, original);
    assert!(state.uploader && !state.pinned);
    let saved = &music.setlists[&item];
    assert_eq!(
        saved.selected(Some(evidence)),
        Some(Choice::Snapshot(edited))
    );
    assert!(saved.deleted.contains(&hidden));
    assert_eq!(saved.corrections[0].links.as_ref().unwrap(), &links);
    assert_eq!(saved.corrections[1].links, Some(vec![]));
    assert!(saved.corrections[2].removed && saved.corrections[2].links.is_none());
    let mut unlink = saved.clone();
    unlink.corrections[0].links = Some(vec![]);
    indexed(archive.save_setlist(unlink, at(10), &mut workspace));
    archive.rescan().unwrap();
    assert_eq!(archive.catalog().music.songs[&song.id()], song);
}

#[test]
fn stale_revisions_and_superseded_deletes_and_corrections_are_rejected() {
    let mut f = Fixture::new();
    let id = f.add_item("Live", None);
    let hash = observe(&mut f, id, ORIGINAL, 0);
    let mut edit = Setlist::new(id);
    edit.choice = Some(Choice::Snapshot(hash.clone()));
    indexed(
        f.archive
            .save_setlist(edit.clone(), at(1), &mut f.workspace),
    );
    assert!(matches!(
        f.archive.save_setlist(edit, at(2), &mut f.workspace),
        Err(Error::Changed(_))
    ));
    let before = f.archive.catalog().music.setlists[&id].clone();
    let mut delete = before.clone();
    delete.deleted.insert(hash.clone());
    let mut correct = before.clone();
    correct.corrections.push(correction(&hash, 1, None));
    let latest = observe(&mut f, id, EDITED, 3);
    for stale in [delete, correct] {
        assert!(matches!(
            f.archive.save_setlist(stale, at(4), &mut f.workspace),
            Err(Error::Changed(_))
        ));
    }
    let mut edit = before.clone();
    edit.deleted.insert(latest.clone());
    indexed(f.archive.save_setlist(edit, at(5), &mut f.workspace));
    assert!(matches!(
        f.archive.save_setlist(before, at(6), &mut f.workspace),
        Err(Error::Changed(_))
    ));
    observe(&mut f, id, ORIGINAL, 7);
    observe(&mut f, id, EDITED, 8);
    let music = &f.archive.catalog().music;
    assert_eq!(music.setlists[&id].revision(), 2);
    assert_eq!(music.setlists[&id].selected(music.sources.get(&id)), None);
    assert!(music.setlists[&id].deleted.contains(&latest));
}

#[test]
fn authored_lists_keep_row_clocks_and_group_edits_at_the_ten_minute_boundary() {
    let mut f = Fixture::new();
    let id = f.add_item("Live", None);
    let first = f.staged("representative");
    indexed(
        f.archive
            .update_item(id, Some(&first), &[], &mut f.workspace, |_| {}),
    );
    let version = f.staged("version");
    indexed(
        f.archive
            .update_item(id, Some(&version), &[], &mut f.workspace, |_| {}),
    );
    let list = AuthoredList::new(
        [
            Timebase::Item,
            Timebase::Version(version.version().id),
            Timebase::RemoteVod,
        ]
        .into_iter()
        .map(|clock| {
            let mut row = AuthoredRow::new("Title".into());
            row.start = Some(SetlistTime {
                clock,
                seconds: 0.0,
            });
            row.end = Some(SetlistTime {
                clock,
                seconds: 15.0,
            });
            row
        })
        .collect(),
    );
    let mut edit = Setlist::new(id);
    edit.choice = Some(Choice::Authored(list.id()));
    edit.authored.push(list.clone());
    let mut invalid = edit.clone();
    invalid.authored[0].rows[0].end.as_mut().unwrap().seconds = 0.0;
    assert!(matches!(
        f.archive.save_setlist(invalid, at(0), &mut f.workspace),
        Err(Error::InvalidRecord { .. })
    ));
    let mut unknown = edit.clone();
    unknown.authored[0].rows[0].start.as_mut().unwrap().clock =
        Timebase::Version(f.staged("unknown").version().id);
    assert!(matches!(
        f.archive.save_setlist(unknown, at(0), &mut f.workspace),
        Err(Error::UnknownVersion(_))
    ));
    indexed(f.archive.save_setlist(edit, at(0), &mut f.workspace));
    indexed(f.archive.discard(
        id,
        &[version.version().id],
        Reason::Requested,
        &mut f.workspace,
        |item| assert!(item.set_representative(first.version().id)),
    ));
    let mut f = f.reopen();
    let mut edit = f.archive.catalog().music.setlists[&id].clone();
    assert_eq!(edit.authored, [list]);
    assert_eq!(edit.selected(None), edit.choice);
    edit.singing = Some(false);
    indexed(f.archive.save_setlist(edit, at(599), &mut f.workspace));
    let dir = f.item_dir(id);
    let history = dir.join("history/setlist");
    assert!(!history.exists());
    let old = fs::read(dir.join("setlist.json")).unwrap();
    let mut edit = f.archive.catalog().music.setlists[&id].clone();
    edit.authored.clear();
    indexed(f.archive.save_setlist(edit, at(1199), &mut f.workspace));
    assert_eq!(fs::read(history.join("000001.json")).unwrap(), old);
    let music = f.workspace.music().unwrap();
    assert!(music.setlists[&id].authored.is_empty());
    assert_eq!(music.setlists[&id].choice, None);
}

#[test]
fn only_confirmed_absence_marks_chapters_missing() {
    let mut f = Fixture::new();
    let id = f.add_item("Live", None);
    let chapters = Snapshot {
        kind: SourceKind::Chapters,
        id: "chapters".into(),
        ..snapshot(ORIGINAL, 0)
    };
    let seen = || Observation::Seen {
        snapshot: chapters.clone(),
        pinned: false,
        uploader: false,
    };
    indexed(
        f.archive
            .save_setlist_sources(id, [seen()], &mut f.workspace),
    );
    observe(&mut f, id, ORIGINAL, 1);
    for (batch, absent) in [
        (vec![], false),
        (vec![Observation::ChaptersAbsent], true),
        (vec![seen()], false),
    ] {
        indexed(f.archive.save_setlist_sources(id, batch, &mut f.workspace));
        let music = f.workspace.music().unwrap();
        assert_eq!(music.sources[&id].snapshots().len(), 2);
        assert_eq!(
            music.sources[&id].source(&chapters.hash()).unwrap().absent,
            absent
        );
    }
}

#[test]
fn unreadable_music_records_are_reported_and_never_replaced() {
    let mut f = Fixture::new();
    let id = f.add_item("Live", None);
    let dir = f.item_dir(id);
    let song = UserSong::new("Melody".into(), "Group".into(), at(1));
    indexed(f.archive.create_user_song(&song, &mut f.workspace));
    let song_file = f.archive.root().join(format!("songs/{}.json", song.id()));
    let paths = [
        dir.join("setlist.json"),
        dir.join("setlist-sources.json"),
        song_file,
    ];
    for bad in ["{", r#"{"format":2}"#] {
        for path in &paths {
            fs::write(path, bad).unwrap();
        }
        f.archive.rescan().unwrap();
        assert_eq!(f.archive.catalog().problems.len(), 3);
        assert_eq!(f.archive.catalog().music, Music::default());
        assert!(f.archive.catalog().items.contains_key(&id));
        assert!(
            f.archive
                .save_setlist(Setlist::new(id), at(1), &mut f.workspace)
                .is_err()
        );
        assert!(
            f.archive
                .save_setlist_sources(id, [Observation::ChaptersAbsent], &mut f.workspace)
                .is_err()
        );
        assert!(f.archive.create_user_song(&song, &mut f.workspace).is_err());
        for path in &paths {
            assert_eq!(fs::read_to_string(path).unwrap(), bad);
        }
    }
    assert!(!Attachment::is_valid_name("Setlist.json"));
    assert!(!Attachment::is_valid_name("SETLIST-SOURCES.JSON"));
}

#[test]
fn a_damaged_snapshot_cannot_be_replaced_by_a_new_observation() {
    let mut f = Fixture::new();
    let id = f.add_item("Live", None);
    let hash = observe(&mut f, id, ORIGINAL, 0);
    let mut edit = Setlist::new(id);
    edit.choice = Some(Choice::Snapshot(hash.clone()));
    indexed(f.archive.save_setlist(edit, at(1), &mut f.workspace));
    let path = f.item_dir(id).join("setlist-sources.json");
    let mut damaged = serde_json::to_value(&f.archive.catalog().music.sources[&id]).unwrap();
    damaged["snapshots"][&hash]["text"] = THIRD.into();
    let bytes = serde_json::to_vec(&damaged).unwrap();
    fs::write(&path, &bytes).unwrap();
    let mut f = f.reopen();
    let catalog = f.archive.catalog();
    assert_eq!(catalog.problems.len(), 1);
    assert!(catalog.music.sources.is_empty());
    assert_eq!(catalog.music.setlists[&id].selected(None), None);
    let mut independent = catalog.music.setlists[&id].clone();
    independent.singing = Some(false);
    independent
        .authored
        .push(AuthoredList::new(vec![AuthoredRow::new("First".into())]));
    indexed(f.archive.save_setlist(independent, at(2), &mut f.workspace));
    let seen = Observation::Seen {
        snapshot: snapshot(EDITED, 2),
        pinned: false,
        uploader: false,
    };
    assert!(matches!(
        f.archive.save_setlist_sources(id, [seen], &mut f.workspace),
        Err(Error::InvalidRecord {
            source: RecordError::SetlistSources,
            ..
        })
    ));
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn bad_lines_and_noncanonical_song_ids_are_invalid_edits() {
    let mut f = Fixture::new();
    let id = f.add_item("Live", None);
    let hash = observe(&mut f, id, ORIGINAL, 0);
    let song = UserSong::new("Song".into(), "Group".into(), at(1));
    let mut invalid = vec![correction(&hash, 0, None), correction(&hash, 4, None)];
    for mut link in medley(&song) {
        link.id = link.id.replace('-', "");
        invalid.push(correction(&hash, 1, Some(vec![link])));
    }
    for correction in invalid {
        let mut draft = Setlist::new(id);
        draft.corrections.push(correction);
        assert!(matches!(
            f.archive.save_setlist(draft, at(2), &mut f.workspace),
            Err(Error::InvalidRecord {
                source: RecordError::Setlist,
                ..
            })
        ));
    }
    assert!(!f.item_dir(id).join("setlist.json").exists());
}
