use super::*;

fn download(media: &StagedMedia) -> Download {
    Download {
        version: media.version().id,
        formats: "18".into(),
        size: 7,
        sha256: "0".repeat(64),
        at: jiff::Timestamp::UNIX_EPOCH,
    }
}

fn span(at: f64, broadcast: f64, length: f64) -> Span {
    Span {
        at,
        broadcast,
        length,
        estimated: false,
    }
}

/// A redownload that lacks the first 2 seconds of a 60-second upload.
fn late(against: VersionId, equivalent: bool) -> Placement {
    Placement {
        against,
        length: 60.0,
        map: vec![span(0.0, 2.0, 58.0)],
        equivalent,
    }
}

/// An item that never was live, with one saved version.
fn uploaded(fixture: &mut Fixture) -> (ItemId, VersionId) {
    let id = fixture.add_item("uploaded", Some("video"));
    let first = fixture.staged("first");
    let workspace = &mut fixture.workspace;
    indexed(fixture.archive.add_download(
        id,
        &first,
        &download(&first),
        None,
        &[],
        workspace,
        |_| {},
    ));
    (id, first.version().id)
}

fn format(fixture: &Fixture, id: ItemId) -> u64 {
    let bytes = fs::read(fixture.item_dir(id).join(Item::FILE)).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    value["format"].as_u64().unwrap()
}

#[test]
fn a_placed_redownload_joins_its_clock_in_one_save_through_interruptions() {
    for step in [
        Step::Media,
        Step::RevisionWritten,
        Step::RevisionPublished,
        Step::RecordWritten,
        Step::RecordPublished,
    ] {
        let mut fixture = Fixture::new();
        let (id, first) = uploaded(&mut fixture);
        let before = fs::read(fixture.item_dir(id).join(Item::FILE)).unwrap();
        let later = fixture.staged("later");
        let placement = late(first, true);
        let add = |fixture: &mut Fixture| {
            let workspace = &mut fixture.workspace;
            fixture.archive.add_download(
                id,
                &later,
                &download(&later),
                Some(&placement),
                &[],
                workspace,
                |_| {},
            )
        };

        fixture.archive.interrupt = Some(step);
        assert!(add(&mut fixture).is_err(), "{step:?}");
        let mut fixture = fixture.reopen();
        let record = &fixture.archive.catalog().items[&id].record;
        if step == Step::RecordPublished {
            assert_eq!(record.representative().unwrap().id, later.version().id);
        } else {
            // Nothing of the save shows until its record is published.
            assert_eq!(
                fs::read(fixture.item_dir(id).join(Item::FILE)).unwrap(),
                before
            );
            assert_eq!(record.versions().len(), 1, "{step:?}");
        }

        fixture.archive.interrupt = None;
        indexed(add(&mut fixture));
        // A retry after the record was published changes nothing.
        indexed(add(&mut fixture));
        let fixture = fixture.reopen();
        let record = &fixture.archive.catalog().items[&id].record;
        let [old, new] = record.versions() else {
            panic!("{:?}", record.versions());
        };
        assert_eq!(old.map, [span(0.0, 0.0, 60.0)], "{step:?}");
        assert_eq!(new.map, placement.map);
        assert_eq!(record.representative(), Some(new));
        assert_eq!(format(&fixture, id), 2);
        let dir = fixture.item_dir(id);
        assert_eq!(file_count(&dir.join("history")), 2, "{step:?}");
        assert_eq!(fs::read(dir.join("history/000002.json")).unwrap(), before);
        assert_eq!(fixture.archive.catalog().problems, []);
    }
}

#[test]
fn defects_keep_the_representative_and_an_uncertain_comparison_places_nothing() {
    let mut fixture = Fixture::new();
    let (id, first) = uploaded(&mut fixture);
    let uncertain = fixture.staged("uncertain");
    let workspace = &mut fixture.workspace;
    indexed(fixture.archive.add_download(
        id,
        &uncertain,
        &download(&uncertain),
        None,
        &[],
        workspace,
        |_| {},
    ));
    let record = &fixture.archive.catalog().items[&id].record;
    assert!(
        record
            .versions()
            .iter()
            .all(|version| version.map.is_empty())
    );
    assert_eq!(format(&fixture, id), 1);
    assert_eq!(record.clock_map(&record.versions()[0]), Clock::Own);
    assert_eq!(record.clock_map(&record.versions()[1]), Clock::Unplaced);

    let defects = fixture.staged("defects");
    let workspace = &mut fixture.workspace;
    indexed(fixture.archive.add_download(
        id,
        &defects,
        &download(&defects),
        Some(&late(first, false)),
        &[],
        workspace,
        |_| {},
    ));
    let record = &fixture.archive.catalog().items[&id].record;
    assert_eq!(record.representative().unwrap().id, first);
    let maps: Vec<_> = (record.versions().iter())
        .map(|version| version.map.clone())
        .collect();
    assert_eq!(
        maps,
        [
            vec![span(0.0, 0.0, 60.0)],
            Vec::new(),
            vec![span(0.0, 2.0, 58.0)]
        ]
    );
    assert_eq!(format(&fixture, id), 2);
    // The version the uncertain comparison left is still off the clock.
    assert_eq!(record.clock_map(&record.versions()[1]), Clock::Unplaced);
}

#[test]
fn a_placement_needs_the_representative_it_was_compared_with() {
    let mut fixture = Fixture::new();
    let (id, first) = uploaded(&mut fixture);
    let stale = fixture.staged("stale");
    let workspace = &mut fixture.workspace;
    indexed(fixture.archive.add_download(
        id,
        &stale,
        &download(&stale),
        Some(&late(VersionId::generate(), true)),
        &[],
        workspace,
        |_| {},
    ));
    let record = &fixture.archive.catalog().items[&id].record;
    assert_eq!(record.representative().unwrap().id, first);
    assert!(
        record
            .versions()
            .iter()
            .all(|version| version.map.is_empty())
    );
    assert_eq!(format(&fixture, id), 1);
}

#[test]
fn sound_alone_never_replaces_a_video_representative() {
    let mut fixture = Fixture::new();
    let (id, first) = uploaded(&mut fixture);
    let sound = fixture
        .archive
        .stage_media(MediaKind::Audio, Origin::Download);
    let sound = sound.unwrap();
    fs::write(sound.path(), "sound").unwrap();
    let workspace = &mut fixture.workspace;
    indexed(fixture.archive.add_download(
        id,
        &sound,
        &download(&sound),
        Some(&late(first, true)),
        &[],
        workspace,
        |_| {},
    ));
    let record = &fixture.archive.catalog().items[&id].record;
    assert_eq!(record.representative().unwrap().id, first);
    assert_eq!(record.versions()[1].map, [span(0.0, 2.0, 58.0)]);
}

#[test]
fn a_settled_live_item_places_a_redownload_but_keeps_its_representative() {
    let mut fixture = Fixture::new();
    let mut item = Item::new("live", Some(SourceId::youtube("live")));
    item.live = Some(Live::Settled);
    let mut recording = fixture.staged_from(Origin::Recording, "recording");
    recording.set_map(vec![span(0.0, 10.0, 50.0)]);
    let later = fixture.staged("later");
    let workspace = &mut fixture.workspace;
    indexed(
        fixture
            .archive
            .create_item(fixture.channel, &item, Some(&recording), &[], workspace),
    );
    let id = item.id();
    let placement = Placement {
        against: recording.version().id,
        length: 50.0,
        map: vec![span(0.0, 5.0, 60.0)],
        equivalent: true,
    };
    indexed(fixture.archive.add_download(
        id,
        &later,
        &download(&later),
        Some(&placement),
        &[],
        workspace,
        |_| {},
    ));
    let record = &fixture.archive.catalog().items[&id].record;
    assert_eq!(record.representative().unwrap().id, recording.version().id);
    assert_eq!(record.versions()[0].map, [span(0.0, 10.0, 50.0)]);
    assert_eq!(record.versions()[1].map, placement.map);
    // A live item's maps need no newer format.
    assert_eq!(format(&fixture, id), 1);

    // While promotion may still compare its versions, a redownload stays unplaced.
    let pending = fixture.staged("pending");
    let workspace = &mut fixture.workspace;
    indexed(
        fixture
            .archive
            .update_item(id, None, &[], workspace, |item| {
                item.live = Some(Live::Provisional)
            }),
    );
    indexed(fixture.archive.add_download(
        id,
        &pending,
        &download(&pending),
        Some(&placement),
        &[],
        workspace,
        |_| {},
    ));
    let record = &fixture.archive.catalog().items[&id].record;
    assert!(record.versions()[2].map.is_empty());
}

#[test]
fn the_clock_converts_a_note_on_a_redownload_that_lacks_the_start() {
    let mut fixture = Fixture::new();
    let (id, first) = uploaded(&mut fixture);
    let later = fixture.staged("later");
    let placement = Placement {
        against: first,
        length: 800.0,
        map: vec![span(0.0, 2.0, 798.0)],
        equivalent: true,
    };
    let workspace = &mut fixture.workspace;
    indexed(fixture.archive.add_download(
        id,
        &later,
        &download(&later),
        Some(&placement),
        &[],
        workspace,
        |_| {},
    ));
    let record = &fixture.archive.catalog().items[&id].record;
    let [old, new] = record.versions() else {
        panic!("{:?}", record.versions())
    };
    // A note at 12:34 seeks the redownload at 12:32.
    assert_eq!(record.clock_map(new).to_version(754.0), Some(752.0));
    assert_eq!(record.clock_map(new).to_item(752.0), Some(754.0));
    // The redownload lacks the first 2 seconds, which the old file still holds.
    assert_eq!(record.clock_map(new).to_version(1.0), None);
    assert_eq!(record.clock_map(old).to_version(1.0), Some(1.0));
    assert_eq!(record.clock_map(old).to_item(800.0), None);
}

#[test]
fn maps_on_an_item_that_never_was_live_need_its_newer_format() {
    let id = "6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11";
    let version = "0b0f8f0e-93a5-4a0e-8d4b-0d9a5c0c9e22";
    let record = |format: u32| {
        format!(
            r#"{{"format":{format},"id":"{id}","title":"Saved","versions":[{{"id":"{version}",
            "file":"a.mkv","kind":"video","origin":"download","map":[{{"at":0,"broadcast":0,"length":5}}]}}],
            "representative":"{version}"}}"#
        )
    };
    assert!(matches!(
        parse::<Item>(record(1).as_bytes()),
        Err(RecordError::Versions)
    ));
    let item = parse::<Item>(record(2).as_bytes()).unwrap();
    assert_eq!(item.versions()[0].map, [span(0.0, 0.0, 5.0)]);
    assert!(serialize(&item).starts_with(b"{\n  \"format\": 2,"));
    let newer = parse::<Item>(record(3).as_bytes()).unwrap_err();
    assert!(matches!(newer, RecordError::Newer(3)), "{newer:?}");
    assert_eq!(
        newer.to_string(),
        "written by a newer version of Fermata, in record format 3"
    );
}
