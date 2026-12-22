use super::*;

fn download(media: &StagedMedia, formats: &str) -> Download {
    Download {
        version: media.version().id,
        formats: formats.into(),
        size: 7,
        sha256: "0".repeat(64),
        at: jiff::Timestamp::UNIX_EPOCH,
    }
}

#[test]
fn a_download_keeps_one_item_through_interruptions_versions_and_moves() {
    for step in [
        Step::Media,
        Step::Attachment,
        Step::RevisionWritten,
        Step::RevisionPublished,
        Step::RecordWritten,
        Step::RecordPublished,
    ] {
        let mut fixture = Fixture::new();
        let id = fixture.add_item("listed", Some("video"));
        let first = fixture.staged("first");
        let attachments = fixture.attachments();
        let saved = download(&first, "137+251");
        let add = |fixture: &mut Fixture| {
            let workspace = &mut fixture.workspace;
            fixture.archive.add_download(
                id,
                &first,
                &saved,
                None,
                &attachments,
                workspace,
                |item| {
                    item.title = "saved".into();
                },
            )
        };

        fixture.archive.interrupt = Some(step);
        assert!(add(&mut fixture).is_err(), "{step:?}");
        let mut fixture = fixture.reopen();
        fixture.archive.interrupt = None;
        indexed(add(&mut fixture));
        // A retry after the record was published adds nothing twice.
        indexed(add(&mut fixture));

        let second = fixture.staged("second");
        let workspace = &mut fixture.workspace;
        indexed(fixture.archive.add_download(
            id,
            &second,
            &download(&second, "251"),
            None,
            &[],
            workspace,
            |_| {},
        ));

        // Someone moves the item folder into another channel's folder while Fermata is closed.
        let other = Channel::new("Other", vec![]);
        indexed(
            fixture
                .archive
                .create_channel(&other, &mut fixture.workspace),
        );
        let from = fixture.item_dir(id);
        let other_dir = fixture
            .archive
            .root()
            .join(&fixture.archive.catalog().channels[&other.id()].folder);
        fs::create_dir(other_dir.join("catalog")).unwrap();
        fs::rename(
            &from,
            other_dir.join("catalog").join(from.file_name().unwrap()),
        )
        .unwrap();

        let fixture = fixture.reopen();
        let catalog = fixture.archive.catalog();
        assert_eq!(catalog.items.len(), 1, "{step:?}");
        assert_eq!(catalog.problems, [], "{step:?}");
        let entry = &catalog.items[&id];
        assert_eq!(entry.owner, other.id());
        assert_eq!(entry.record.title, "saved");
        assert_eq!(
            entry.record.versions(),
            [first.version().clone(), second.version().clone()]
        );
        assert_eq!(entry.record.representative(), Some(&first.version()));
        assert_eq!(
            entry.record.downloads(),
            [saved.clone(), download(&second, "251")]
        );
        let dir = fixture.item_dir(id);
        assert_attachments(&dir, &entry.record, &attachments);
        assert_eq!(
            fs::read_to_string(dir.join(first.version().file_name())).unwrap(),
            "first"
        );
        assert_eq!(
            fs::read_to_string(dir.join(second.version().file_name())).unwrap(),
            "second"
        );
        // The listed record, then the record with the first download.
        assert_eq!(file_count(&dir.join("history")), 2, "{step:?}");
        assert_eq!(file_count(&fixture.archive.root().join("staging")), 0);
    }
}

#[test]
fn a_download_must_name_its_media_and_hash() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("listed", Some("video"));
    let media = fixture.staged("payload");
    let other = fixture.staged("other");
    let mut invalid = download(&media, "137");
    invalid.sha256 = "ABC".into();
    for (record, expected) in [
        (download(&other, "137"), "DownloadVersion"),
        (invalid, "InvalidRecord"),
        (download(&media, ""), "InvalidRecord"),
    ] {
        let workspace = &mut fixture.workspace;
        let error = fixture
            .archive
            .add_download(id, &media, &record, None, &[], workspace, |_| {})
            .unwrap_err();
        assert!(format!("{error:?}").starts_with(expected), "{error:?}");
        assert!(media.path().is_file());
        assert!(
            fixture.archive.catalog().items[&id]
                .record
                .versions()
                .is_empty()
        );
    }
}

#[test]
fn only_downloads_and_later_live_versions_are_recorded_as_downloads() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("listed", Some("video"));
    let workspace = &mut fixture.workspace;
    indexed(
        fixture
            .archive
            .update_item(id, None, &[], workspace, |item| {
                item.live = Some(Live::Provisional);
            }),
    );
    for (origin, accepted) in [
        (Origin::PostLive, true),
        (Origin::Vod, true),
        (Origin::Recording, false),
        (Origin::Excerpt, false),
        (Origin::Import, false),
    ] {
        let media = fixture.staged_from(origin, "payload");
        let record = download(&media, "137");
        let workspace = &mut fixture.workspace;
        let result =
            fixture
                .archive
                .add_download(id, &media, &record, None, &[], workspace, |_| {});
        match result {
            Ok(_) => assert!(accepted, "{origin:?}"),
            Err(error) => {
                assert!(!accepted, "{origin:?}: {error:?}");
                assert!(format!("{error:?}").starts_with("DownloadVersion"));
            }
        }
    }
}
