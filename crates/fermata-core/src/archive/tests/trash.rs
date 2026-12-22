use jiff::Timestamp;

use super::*;

/// A live item whose VOD is the representative and whose recording is not.
struct Broadcast {
    fixture: Fixture,
    item: ItemId,
    recording: Version,
    vod: Version,
}

impl Broadcast {
    fn new() -> Self {
        let mut fixture = Fixture::new();
        let recording = fixture.staged_from(Origin::Recording, "recording");
        let mut item = Item::new("Broadcast", Some(SourceId::youtube("live")));
        item.live = Some(Live::Provisional);
        let id = item.id();
        let owner = fixture.channel;
        indexed(fixture.archive.create_item(
            owner,
            &item,
            Some(&recording),
            &[],
            &mut fixture.workspace,
        ));
        let mut vod = fixture.staged_from(Origin::Vod, "vod");
        vod.set_map(vec![Span {
            at: 0.0,
            broadcast: 1.5,
            length: 9.0,
            estimated: false,
        }]);
        indexed(
            fixture
                .archive
                .update_item(id, Some(&vod), &[], &mut fixture.workspace, |_| {}),
        );
        let vod = fixture.archive.catalog().items[&id].record.versions()[1].clone();
        assert_eq!(vod.map.len(), 1);
        Self {
            item: id,
            recording: recording.version().clone(),
            vod,
            fixture,
        }
    }

    fn discard(&mut self) -> Result<Saved> {
        let vod = self.vod.id;
        self.fixture.archive.discard(
            self.item,
            &[self.recording.id],
            Reason::Covered,
            &mut self.fixture.workspace,
            |item| {
                assert!(item.set_representative(vod));
            },
        )
    }

    fn restore(&mut self) -> Result<Saved> {
        let workspace = &mut self.fixture.workspace;
        (self.fixture.archive).restore(self.item, self.recording.id, workspace)
    }

    fn record(&self) -> &Item {
        &self.fixture.archive.catalog().items[&self.item].record
    }

    fn in_item_folder(&self) -> bool {
        let dir = self.fixture.item_dir(self.item);
        dir.join(self.recording.file_name()).exists()
    }

    fn in_trash(&self) -> bool {
        let path = self.fixture.archive.root().join("trash");
        path.join(self.recording.id_name()).exists()
    }

    fn reopen(self) -> Self {
        Self {
            fixture: self.fixture.reopen(),
            ..self
        }
    }

    /// The recording is listed in the trash with its item, wherever its file is, and nothing
    /// else is.
    fn assert_trashed(&self) {
        let catalog = self.fixture.archive.catalog();
        let [entry] = &catalog.trash[..] else {
            panic!("{:?}", catalog.trash);
        };
        let origin = entry.origin.as_ref().unwrap();
        assert_eq!(origin.item, self.item);
        assert_eq!(origin.trashed.version, self.recording);
        assert_eq!(origin.trashed.reason, Reason::Covered);
        assert_eq!(entry.size, "recording".len() as u64);
        assert_eq!(catalog.trash_size(), entry.size);
        assert_eq!(self.record().versions(), std::slice::from_ref(&self.vod));
        assert_eq!(self.record().representative(), Some(&self.vod));
        assert_eq!(catalog.problems, []);
    }

    /// The recording is listed under `versions` in its item folder, and the trash is empty.
    fn assert_listed(&self) {
        let catalog = self.fixture.archive.catalog();
        assert_eq!(catalog.trash, []);
        assert!(self.record().trash().is_empty());
        assert!(self.record().versions().contains(&self.recording));
        assert!(self.in_item_folder() && !self.in_trash());
        assert_eq!(catalog.problems, []);
    }
}

#[test]
fn a_discard_interrupted_at_each_step_keeps_the_version_listed_and_restorable() {
    for step in [
        Step::RevisionWritten,
        Step::RevisionPublished,
        Step::RecordWritten,
        Step::RecordPublished,
        Step::Moved,
    ] {
        let mut live = Broadcast::new();
        live.fixture.archive.interrupt = Some(step);
        assert!(live.discard().is_err(), "{step:?}");
        let mut live = live.reopen();
        if matches!(step, Step::RecordPublished | Step::Moved) {
            live.assert_trashed();
            assert_eq!(live.in_trash(), step == Step::Moved);
            assert_eq!(live.in_item_folder(), step != Step::Moved);
            let path = &live.fixture.archive.catalog().trash[0].path;
            assert!(path.starts_with(if step == Step::Moved {
                "trash/"
            } else {
                "channels/"
            }));
        } else {
            live.assert_listed();
            assert_eq!(live.record().representative(), Some(&live.recording));
        }

        // A restore straight after the interruption needs no retry of the discard.
        if step == Step::RecordPublished {
            indexed(live.restore());
            live.assert_listed();
            continue;
        }
        indexed(live.discard());
        let live = live.reopen();
        live.assert_trashed();
        assert!(live.in_trash() && !live.in_item_folder(), "{step:?}");
        let history = live.fixture.item_dir(live.item).join("history");
        assert_eq!(file_count(&history), 2, "{step:?}");
    }
}

#[test]
fn a_restore_interrupted_at_each_step_keeps_the_version_listed_and_can_be_retried() {
    for step in [
        Step::Moved,
        Step::RevisionWritten,
        Step::RevisionPublished,
        Step::RecordWritten,
        Step::RecordPublished,
    ] {
        let mut live = Broadcast::new();
        indexed(live.discard());
        live.fixture.archive.interrupt = Some(step);
        assert!(live.restore().is_err(), "{step:?}");
        let mut live = live.reopen();
        if step == Step::RecordPublished {
            live.assert_listed();
        } else {
            live.assert_trashed();
            assert!(live.in_item_folder() && !live.in_trash(), "{step:?}");
        }
        indexed(live.restore());
        let live = live.reopen();
        live.assert_listed();
        // The VOD stays the representative.
        assert_eq!(live.record().representative(), Some(&live.vod));
        let contents = fs::read_to_string(
            live.fixture
                .item_dir(live.item)
                .join(live.recording.file_name()),
        );
        assert_eq!(contents.unwrap(), "recording");
    }
}

#[test]
fn trash_is_deleted_7_days_after_a_discard_even_when_interrupted_at_each_step() {
    for step in [
        Step::Deleted,
        Step::RevisionWritten,
        Step::RevisionPublished,
        Step::RecordWritten,
        Step::RecordPublished,
    ] {
        let mut live = Broadcast::new();
        indexed(live.discard());
        let at = live.record().trash()[0].at;
        let workspace = &mut live.fixture.workspace;
        let early = at + TRASH_KEPT - jiff::SignedDuration::from_secs(1);
        indexed(live.fixture.archive.delete_expired_trash(early, workspace));
        live.assert_trashed();

        live.fixture.archive.interrupt = Some(step);
        let now = at + TRASH_KEPT;
        let workspace = &mut live.fixture.workspace;
        assert!(
            (live.fixture.archive)
                .delete_expired_trash(now, workspace)
                .is_err()
        );
        let mut live = live.reopen();
        assert!(!live.in_trash() && !live.in_item_folder(), "{step:?}");
        assert_eq!(live.fixture.archive.catalog().trash, []);
        assert_eq!(
            live.record().trash().is_empty(),
            step == Step::RecordPublished
        );

        let workspace = &mut live.fixture.workspace;
        indexed((live.fixture.archive).delete_expired_trash(now, workspace));
        let live = live.reopen();
        assert!(live.record().trash().is_empty());
        assert_eq!(live.record().versions(), std::slice::from_ref(&live.vod));
        assert_eq!(live.fixture.archive.catalog().problems, []);
        if step != Step::RecordPublished {
            let indexed = live.fixture.workspace.items().unwrap();
            let item = &live.fixture.archive.catalog().items[&live.item];
            assert_eq!(&indexed[&live.item], item);
        }
    }
}

#[test]
fn an_interrupted_discard_left_in_the_item_folder_is_deleted_on_time() {
    let mut live = Broadcast::new();
    live.fixture.archive.interrupt = Some(Step::RecordPublished);
    assert!(live.discard().is_err());
    let mut live = live.reopen();
    let at = live.record().trash()[0].at;
    let workspace = &mut live.fixture.workspace;
    indexed(
        live.fixture
            .archive
            .delete_expired_trash(at + TRASH_KEPT, workspace),
    );
    assert!(!live.in_item_folder() && !live.in_trash());
    assert_eq!(live.fixture.archive.catalog().trash, []);
}

#[test]
fn discards_never_remove_the_representative_or_unasked_downloads() {
    let mut live = Broadcast::new();
    let workspace = &mut live.fixture.workspace;
    let (item, recording) = (live.item, live.recording.id);
    let archive = &mut live.fixture.archive;
    let unknown = VersionId::generate();
    assert!(matches!(
        archive.discard(item, &[unknown], Reason::Covered, workspace, |_| {}),
        Err(Error::UnknownVersion(id)) if id == unknown
    ));
    assert!(matches!(
        archive.discard(item, &[recording], Reason::Covered, workspace, |_| {}),
        Err(Error::Representative(id)) if id == recording
    ));
    assert!(matches!(
        archive.restore(item, recording, workspace),
        Ok(Saved::Indexed)
    ));
    assert!(matches!(
        archive.restore(item, live.vod.id, workspace),
        Ok(Saved::Indexed)
    ));

    let mut fixture = Fixture::new();
    let id = fixture.add_item("Saved", Some("video"));
    for payload in ["first", "second"] {
        let media = fixture.staged(payload);
        let download = Download {
            version: media.version().id,
            formats: "251".into(),
            size: 7,
            sha256: "0".repeat(64),
            at: Timestamp::UNIX_EPOCH,
        };
        let workspace = &mut fixture.workspace;
        indexed(
            fixture
                .archive
                .add_download(id, &media, &download, None, &[], workspace, |_| {}),
        );
    }
    let second = fixture.archive.catalog().items[&id].record.versions()[1].id;
    let workspace = &mut fixture.workspace;
    for reason in [Reason::Covered, Reason::Excerpted] {
        assert!(matches!(
            fixture.archive.discard(id, &[second], reason, workspace, |_| {}),
            Err(Error::Protected(version)) if version == second
        ));
    }
    indexed(
        fixture
            .archive
            .discard(id, &[second], Reason::Requested, workspace, |_| {}),
    );
    let record = &fixture.archive.catalog().items[&id].record;
    assert_eq!(record.downloads().len(), 2);
    let at = record.trash()[0].at;

    // The download record goes with the deleted file.
    indexed(
        fixture
            .archive
            .delete_expired_trash(at + TRASH_KEPT, workspace),
    );
    let record = &fixture.archive.catalog().items[&id].record;
    assert_eq!(record.downloads().len(), 1);
    assert!(record.trash().is_empty());
    let fixture = fixture.reopen();
    assert_eq!(fixture.archive.catalog().problems, []);
}

#[test]
fn unnamed_files_in_trash_are_listed_and_deleted_only_on_request() {
    let mut live = Broadcast::new();
    indexed(live.discard());
    let trash = live.fixture.archive.root().join("trash");
    fs::write(trash.join("stray.mkv"), "stray").unwrap();
    fs::create_dir(trash.join("folder")).unwrap();
    fs::write(trash.join("folder/part"), "part").unwrap();
    let mut live = live.reopen();
    let unnamed = |entries: &[TrashEntry]| {
        let entries = entries.iter().filter(|entry| entry.origin.is_none());
        entries
            .map(|entry| (entry.path.clone(), entry.size))
            .collect::<Vec<_>>()
    };
    let expected = vec![
        ("trash/folder".to_owned(), 4),
        ("trash/stray.mkv".to_owned(), 5),
    ];
    assert_eq!(unnamed(&live.fixture.archive.catalog().trash), expected);
    assert_eq!(live.fixture.archive.catalog().trash_size(), 18);

    let far = Timestamp::now() + TRASH_KEPT * 100;
    let workspace = &mut live.fixture.workspace;
    indexed(live.fixture.archive.delete_expired_trash(far, workspace));
    assert_eq!(unnamed(&live.fixture.archive.catalog().trash), expected);
    assert!(live.record().trash().is_empty());

    let paths = vec![
        "trash/folder".to_owned(),
        "trash/stray.mkv".to_owned(),
        "channels/elsewhere".to_owned(),
    ];
    let workspace = &mut live.fixture.workspace;
    indexed(live.fixture.archive.delete_trash(&paths, workspace));
    assert_eq!(live.fixture.archive.catalog().trash, []);
    assert_eq!(file_count(&trash), 0);
}

#[test]
fn the_person_empties_a_discarded_version_before_its_time() {
    let mut live = Broadcast::new();
    indexed(live.discard());
    let path = live.fixture.archive.catalog().trash[0].path.clone();
    let workspace = &mut live.fixture.workspace;
    indexed(live.fixture.archive.delete_trash(&[path], workspace));
    assert!(!live.in_trash());
    assert!(live.record().trash().is_empty());
    assert!(matches!(
        live.restore(),
        Err(Error::NotInTrash(id)) if id == live.recording.id
    ));
}

#[test]
fn versions_record_their_origin_map_and_live_state() {
    let id = "6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11";
    let (recording, vod, excerpt) = (
        "0b0f8f0e-93a5-4a0e-8d4b-0d9a5c0c9e22",
        "1c1f9f1e-93a5-4a0e-8d4b-0d9a5c0c9e33",
        "2d2fafde-93a5-4a0e-8d4b-0d9a5c0c9e44",
    );
    let record = |representative: &str, live: &str, map: &str| {
        format!(
            r#"{{"format":1,"id":"{id}","title":"Broadcast",
            "versions":[
                {{"id":"{vod}","file":"vod.mkv","kind":"video","origin":"vod","map":{map}}},
                {{"id":"{excerpt}","file":"excerpt.mka","kind":"audio","origin":"excerpt",
                  "map":[{{"at":0,"broadcast":120.5,"length":30}}],"defect":"silence"}}
            ],
            "representative":"{representative}"{live},
            "trash":[{{"version":{{"id":"{recording}","file":"recording.mkv","kind":"video","origin":"recording",
                "map":[{{"at":0,"broadcast":4,"length":60}},{{"at":60,"broadcast":70,"length":5}}]}},
                "reason":"excerpted","at":"2026-12-01T00:00:00Z"}}]}}"#
        )
    };
    let span = r#"[{"at":0,"broadcast":-1.25,"length":3600.5}]"#;
    let live = r#","live":"settled""#;
    let item = parse::<Item>(record(vod, live, span).as_bytes()).unwrap();
    assert_eq!(item.live, Some(Live::Settled));
    assert_eq!(item.representative().unwrap().origin, Origin::Vod);
    assert_eq!(item.representative().unwrap().map[0].broadcast, -1.25);
    assert_eq!(item.trash()[0].reason, Reason::Excerpted);
    assert_eq!(item.trash()[0].version.map.len(), 2);
    assert_eq!(item.versions()[1].defect, Some(DefectKind::Silence));
    let written = serialize(&item);
    assert_eq!(parse::<Item>(&written).unwrap(), item);

    for invalid in [
        // An excerpt is never the representative.
        record(excerpt, live, span),
        // Live versions and maps belong to live items.
        record(vod, "", span),
        // Spans ascend without overlap and have a length.
        record(
            vod,
            live,
            r#"[{"at":10,"broadcast":0,"length":5},{"at":0,"broadcast":0,"length":5}]"#,
        ),
        record(
            vod,
            live,
            r#"[{"at":0,"broadcast":0,"length":5},{"at":4,"broadcast":9,"length":5}]"#,
        ),
        record(vod, live, r#"[{"at":0,"broadcast":0,"length":0}]"#),
        record(vod, live, r#"[{"at":-1,"broadcast":0,"length":5}]"#),
        // A version is listed once, under `versions` or `trash`.
        record(vod, live, span).replace(recording, vod),
        // Only an excerpt names what the representative lacks, and never a reorder.
        record(vod, live, span).replace(r#""origin":"vod""#, r#""origin":"vod","defect":"cut""#),
        record(vod, live, span).replace(r#""defect":"silence""#, r#""defect":"reorder""#),
    ] {
        assert!(parse::<Item>(invalid.as_bytes()).is_err(), "{invalid}");
    }
}

#[test]
fn versions_saved_before_origins_came_from_an_import_or_a_download() {
    let id = "6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11";
    let (imported, downloaded) = (
        "0b0f8f0e-93a5-4a0e-8d4b-0d9a5c0c9e22",
        "1c1f9f1e-93a5-4a0e-8d4b-0d9a5c0c9e33",
    );
    let sha = "a".repeat(64);
    let record = format!(
        r#"{{"format":1,"id":"{id}","title":"Saved",
        "versions":[{{"id":"{imported}","file":"a.mka","kind":"audio"}},{{"id":"{downloaded}","file":"b.mkv","kind":"video"}}],
        "representative":"{imported}",
        "imports":[{{"version":"{imported}","name":"a.flac","size":1,"sha256":"{sha}"}}]}}"#
    );
    let item = parse::<Item>(record.as_bytes()).unwrap();
    let origins: Vec<_> = item.versions().iter().map(|v| v.origin).collect();
    assert_eq!(origins, [Origin::Import, Origin::Download]);
}

#[test]
fn a_deletion_reads_the_record_and_spares_a_version_listed_again() {
    let mut live = Broadcast::new();
    indexed(live.discard());
    let at = live.record().trash()[0].at;
    // Someone puts back the record from before the discard, and the file, before a rescan.
    let dir = live.fixture.item_dir(live.item);
    let name = live.recording.file_name();
    let root = live.fixture.archive.root().to_owned();
    let trashed = live.recording.id_name();
    fs::rename(root.join("trash").join(&trashed), dir.join(name)).unwrap();
    fs::copy(dir.join("history/000002.json"), dir.join("item.json")).unwrap();

    let workspace = &mut live.fixture.workspace;
    indexed(
        live.fixture
            .archive
            .delete_expired_trash(at + TRASH_KEPT, workspace),
    );
    let paths = vec![format!("trash/{trashed}")];
    let workspace = &mut live.fixture.workspace;
    indexed(live.fixture.archive.delete_trash(&paths, workspace));
    assert!(live.in_item_folder());
    let live = live.reopen();
    live.assert_listed();
}

#[test]
fn only_listed_versions_take_a_map_or_become_the_representative() {
    let mut live = Broadcast::new();
    let excerpt = live.fixture.staged_from(Origin::Excerpt, "excerpt");
    let (recording, excerpt_id) = (live.recording.id, excerpt.version().id);
    let workspace = &mut live.fixture.workspace;
    indexed(
        live.fixture
            .archive
            .update_item(live.item, Some(&excerpt), &[], workspace, |item| {
                let span = Span {
                    at: 0.0,
                    broadcast: 30.0,
                    length: 2.0,
                    estimated: false,
                };
                assert!(item.set_map(recording, vec![span]));
                assert!(!item.set_map(VersionId::generate(), vec![span]));
                assert!(!item.set_representative(VersionId::generate()));
            }),
    );
    let mut record = live.record().clone();
    assert_eq!(record.versions()[0].map[0].broadcast, 30.0);
    assert!(!record.set_representative(excerpt_id));
    assert!(record.set_representative(live.vod.id));
    assert_eq!(record.representative(), Some(&live.vod));
}

#[test]
fn a_trashed_download_must_have_been_requested() {
    let id = "6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11";
    let version = "0b0f8f0e-93a5-4a0e-8d4b-0d9a5c0c9e22";
    let record = |reason: &str| {
        format!(
            r#"{{"format":1,"id":"{id}","title":"Saved","trash":[{{"version":{{"id":"{version}",
            "file":"a.mkv","kind":"video","origin":"download"}},"reason":"{reason}","at":"2026-12-01T00:00:00Z"}}]}}"#
        )
    };
    assert!(parse::<Item>(record("requested").as_bytes()).is_ok());
    assert!(parse::<Item>(record("covered").as_bytes()).is_err());
}
