use super::*;

#[test]
fn a_video_is_copied_into_matroska_without_re_encoding() {
    let fixture = Fixture::new();
    let source = fixture.video();
    let original = fs::read(&source).unwrap();
    let mut finished = None;

    let states = fixture.import_with(
        &fixture.request(&source, None),
        &Cancel::default(),
        |status| {
            if let Status::Done(id) = status {
                finished = Some(*id);
            }
        },
    );

    assert_eq!(states[0], "Probing");
    assert!(states[1].starts_with("Copying"));
    assert_eq!(states[states.len() - 2], "Publishing");
    let (item, file) = fixture.item(finished.unwrap());
    assert_eq!(item.title, "clip");
    assert_eq!(item.versions()[0].kind, MediaKind::Video);
    assert_eq!(item.representative(), item.versions().first());
    assert_eq!(file.extension(), Some(OsStr::new("mkv")));
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fixture.staged_files(), 0);
    let imported = &item.imports[0];
    assert_eq!(imported.version, item.versions()[0].id);
    assert_eq!(
        (imported.name.as_str(), imported.size),
        ("clip.mp4", original.len() as u64)
    );
    assert_eq!(
        imported.sha256,
        same::sha256(&source, None).unwrap().unwrap()
    );
}

#[test]
fn an_imported_item_survives_reopening_the_archive() {
    let fixture = Fixture::new();
    let id = done(fixture.import(&fixture.video(), Some(VIDEO)));
    let root = fixture.archive.lock().unwrap().root().to_owned();
    let Fixture {
        dir,
        archive,
        workspace,
        importer,
        ..
    } = fixture;
    drop((archive, workspace, importer));

    let archive = Archive::open(root).unwrap();
    let entry = &archive.catalog().items[&id];
    assert_eq!(entry.record.source(), Some(&SourceId::youtube(VIDEO)));
    assert!(entry.missing.is_empty());
    assert!(archive.catalog().problems.is_empty());
    drop(archive);
    drop(dir);
}

#[test]
fn files_without_audio_or_video_are_unsupported() {
    let fixture = Fixture::new();
    let text = fixture.dir.path().join("notes.txt");
    fs::write(&text, "not media").unwrap();
    let subtitles = fixture.dir.path().join("captions.srt");
    fs::write(&subtitles, "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();

    for source in [text, subtitles] {
        let error = failed(fixture.import(&source, None));
        assert!(matches!(error, ImportError::Unsupported(_)), "{error:?}");
    }
    assert!(matches!(
        failed(fixture.import(&fixture.dir.path().join("absent.mp4"), None)),
        ImportError::Source(..)
    ));
    assert_eq!(fixture.item_count(), 0);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn a_known_youtube_id_is_refused_before_copying() {
    let fixture = Fixture::new();
    let first = done(fixture.import(&fixture.video(), Some(VIDEO)));
    let cover = fixture.cover("cover.jpg", "red");

    let states = fixture.import_with(
        &fixture.request(
            &fixture.song(&fixture.dir.path().join("song.m4a"), &cover),
            Some(VIDEO),
        ),
        &Cancel::default(),
        |_| {},
    );

    assert_eq!(
        states,
        ["Probing", &format!("Failed(Duplicate({first:?}))")]
    );
    assert_eq!(fixture.item_count(), 1);
}

#[test]
fn a_youtube_id_saved_during_the_copy_is_refused_at_publication() {
    let fixture = Fixture::new();
    let cover = fixture.cover("cover.jpg", "red");
    let song = fixture.song(&fixture.dir.path().join("song.m4a"), &cover);
    let mut other = None;

    let states = fixture.import_with(
        &fixture.request(&fixture.video(), Some(VIDEO)),
        &Cancel::default(),
        |status| {
            if matches!(status, Status::Copying { .. }) && other.is_none() {
                other = Some(done(fixture.import(&song, Some(VIDEO))));
            }
        },
    );

    let other = other.unwrap();
    assert_eq!(
        states.last().unwrap(),
        &format!("Failed(Duplicate({other:?}))")
    );
    assert_eq!(fixture.item_count(), 1);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn malformed_youtube_ids_are_refused() {
    let fixture = Fixture::new();
    let source = fixture.video();
    for id in [
        "",
        "dQw4w9WgXc",
        "dQw4w9WgXcQQ",
        "dQw4w9WgXc!",
        "https://youtu",
    ] {
        let error = failed(fixture.import(&source, Some(id)));
        assert!(matches!(error, ImportError::InvalidYoutubeId(_)), "{id}");
    }
    assert_eq!(fixture.item_count(), 0);
}

#[test]
fn a_source_being_imported_cannot_be_imported_again() {
    let fixture = Fixture::new();
    let source = fixture.video();
    let same_file = source.parent().unwrap().join(".").join("clip.mp4");
    let mut second = None;

    let first = fixture.import_with(
        &fixture.request(&source, None),
        &Cancel::default(),
        |status| {
            if matches!(status, Status::Copying { .. }) && second.is_none() {
                second = Some(fixture.import(&same_file, None));
            }
        },
    );

    let error = failed(second.unwrap());
    assert!(
        matches!(error, ImportError::AlreadyImporting(_)),
        "{error:?}"
    );
    assert!(first.last().unwrap().starts_with("Done"));
}

#[test]
fn a_file_inside_the_archive_is_refused() {
    let fixture = Fixture::new();
    let root = fixture.archive.lock().unwrap().root().to_owned();
    let inside = root.join("clip.mp4");
    fs::copy(fixture.video(), &inside).unwrap();

    let error = failed(fixture.import(&inside, None));

    assert!(matches!(error, ImportError::InsideArchive(_)), "{error:?}");
    assert_eq!(fixture.item_count(), 0);
    let plan = fixture.plan(&[&inside]);
    assert_eq!(
        plan.entries().next().unwrap().verdict,
        Verdict::Unsupported {
            reason: Unsupported::InsideArchive
        }
    );
    let plan = fixture.plan(&[fixture.dir.path()]);
    assert!(plan.entries().all(|entry| !entry.media.starts_with(&root)));
}

#[test]
fn cancelling_during_the_copy_removes_only_the_partial_files() {
    let fixture = Fixture::new();
    let cover = fixture.cover("cover.jpg", "red");
    let source = fixture.song(&fixture.sources().join("song.m4a"), &cover);
    let original = fs::read(&source).unwrap();
    let cancel = Cancel::default();

    let states = fixture.import_with(&fixture.request(&source, None), &cancel, |status| {
        if matches!(status, Status::Copying { .. }) {
            cancel.cancel();
        }
    });

    assert_eq!(states.last().unwrap(), "Cancelled");
    assert!(!states.iter().any(|state| state == "Publishing"));
    assert_eq!(fixture.staged_files(), 0);
    assert_eq!(fixture.item_count(), 0);
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn a_cancelled_import_stops_before_copying() {
    let fixture = Fixture::new();
    let cancel = Cancel::default();
    cancel.cancel();

    let states = fixture.import_with(&fixture.request(&fixture.video(), None), &cancel, |_| {});

    assert_eq!(states, ["Probing", "Cancelled"]);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn a_missing_media_tool_is_an_error() {
    let empty = tempfile::tempdir().unwrap();
    let error = MediaTool::in_folder(empty.path()).unwrap_err();
    assert!(
        matches!(error, ImportError::MissingTool("ffmpeg")),
        "{error:?}"
    );
}

#[test]
fn the_copy_of_a_late_start_a_fragmented_mp4_or_a_truncated_matroska_file_is_seekable() {
    use crate::{test_media as media, timestamps};
    let fixture = Fixture::new();
    let sources = fixture.sources();
    let late = sources.join("late.mp4");
    media::clip(&late, 100);
    let fragmented = sources.join("fragmented.mp4");
    media::fragmented(&fragmented);
    let truncated = sources.join("truncated.mkv");
    media::truncated(&truncated);

    for (source, shortest) in [(late, 3.8), (fragmented, 3.8), (truncated, 1.0)] {
        assert!(
            timestamps::check(&media::ffprobe(), &source)
                .unwrap()
                .is_some()
        );
        let (_, file) = fixture.item(done(fixture.import(&source, None)));
        assert_eq!(timestamps::check(&media::ffprobe(), &file).unwrap(), None);
        let length = media::duration(&file);
        assert!(
            length >= shortest && length < 4.2,
            "{}: {length}",
            source.display()
        );
    }
    assert_eq!(fixture.staged_files(), 0);
}
