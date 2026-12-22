use super::*;
use crate::archive::{Clock, Download, Live, Span, VersionId};
use crate::library::MediaState;

const RENAMED: &str = "My own name.mkv";

impl Fixture {
    /// Renames the item's first file as a person does. Returns its old and new paths.
    fn rename_media(&self, id: ItemId) -> (PathBuf, PathBuf) {
        let (_, file) = self.item(id);
        let renamed = file.with_file_name(RENAMED);
        fs::rename(&file, &renamed).unwrap();
        (file, renamed)
    }

    /// Imports the only file that `picked` plans.
    fn import_planned(&self, picked: &Path) -> (Verdict, String) {
        let plan = self.plan(&[picked]);
        let verdict = plan.entries().next().unwrap().verdict.clone();
        let batch = Batch::new(plan).unwrap();
        let states = self.run(&batch).into_values().next().unwrap();
        (verdict, states.last().unwrap().clone())
    }

    fn state(&self, id: ItemId) -> MediaState {
        MediaState::of(&self.archive.lock().unwrap().catalog().items[&id])
    }

    /// Adds `media` as Fermata's own save would, with or without a hash of it.
    fn saved(&self, id: ItemId, origin: Origin, media: &Path) -> VersionId {
        let mut archive = self.archive.lock().unwrap();
        let workspace = &mut self.workspace.lock().unwrap();
        let mut staged = archive.stage_media(MediaKind::Video, origin).unwrap();
        fs::copy(media, staged.path()).unwrap();
        let version = staged.version().id;
        let _ = if origin == Origin::Download {
            let download = Download {
                version,
                formats: "137+251".into(),
                size: fs::metadata(media).unwrap().len(),
                sha256: same::sha256(media, None).unwrap().unwrap(),
                at: "2026-01-01T00:00:00Z".parse().unwrap(),
            };
            archive.add_download(id, &staged, &download, None, &[], workspace, |_| {})
        } else {
            // The recording starts 30 minutes into its broadcast.
            staged.set_map(vec![Span {
                at: 0.0,
                broadcast: 1800.0,
                length: 1.0,
                estimated: false,
            }]);
            archive.update_item(id, Some(&staged), &[], workspace, |item| {
                item.live = Some(Live::Settled);
            })
        }
        .unwrap();
        version
    }
}

#[test]
fn the_source_of_a_missing_import_puts_its_version_back() {
    let fixture = Fixture::new();
    let source = fixture.video();
    let id = done(fixture.import(&source, Some(VIDEO)));
    let before = fixture.item(id).0;
    let packets = fixture.packets(&fixture.item(id).1);
    let (file, renamed) = fixture.rename_media(id);
    let left = fs::read(&renamed).unwrap();
    // The hash tells, whatever the picked file is called now.
    let picked = fixture.dir.path().join("another name.mp4");
    fs::rename(&source, &picked).unwrap();
    let bytes = fs::read(&picked).unwrap();

    let (verdict, state) = fixture.import_planned(&picked);

    assert_eq!(verdict, Verdict::Attach { item: id });
    assert_eq!(state, format!("Done({id:?})"));
    assert_eq!(fixture.item(id).0, before, "the record does not change");
    assert_eq!(fixture.packets(&file), packets);
    assert_eq!(fixture.state(id), MediaState::Saved);
    assert_eq!(fs::read(&renamed).unwrap(), left);
    assert_eq!(fs::read(&picked).unwrap(), bytes);
    assert_eq!(fixture.staged_files(), 0);
    assert_eq!(fixture.item_count(), 1);

    let error = failed(fixture.import(&picked, Some(VIDEO)));
    assert!(matches!(error, ImportError::Duplicate(item) if item == id));
}

#[test]
fn a_renamed_download_picked_in_the_archive_is_copied_back_as_it_is() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Cake", VIDEO);
    let media = fixture.clip(&fixture.dir.path().join("saved.mkv"), 300);
    let version = fixture.saved(id, Origin::Download, &media);
    let before = fixture.item(id).0;
    let (file, renamed) = fixture.rename_media(id);

    let (verdict, state) = fixture.import_planned(&renamed);

    assert_eq!(verdict, Verdict::Attach { item: id });
    assert_eq!(state, format!("Done({id:?})"));
    let bytes = fs::read(&media).unwrap();
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert_eq!(fs::read(&renamed).unwrap(), bytes);
    assert_eq!(fixture.item(id).0, before);
    assert_eq!(before.versions()[0].id, version);

    // Nothing is missing now, so the folder is closed to imports again.
    let error = failed(fixture.import(&renamed, None));
    assert!(matches!(error, ImportError::InsideArchive(_)), "{error:?}");
}

#[test]
fn a_file_that_the_record_cannot_prove_becomes_a_new_version() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Cake", VIDEO);
    let media = fixture.clip(&fixture.dir.path().join("saved.mkv"), 300);
    // A recording has no recorded hash.
    let recording = fixture.saved(id, Origin::Recording, &media);
    let (file, renamed) = fixture.rename_media(id);
    let left = fs::read(&renamed).unwrap();

    let (verdict, state) = fixture.import_planned(&renamed);

    assert_eq!(verdict, Verdict::Attach { item: id });
    assert_eq!(state, format!("Done({id:?})"));
    let item = fixture.item(id).0;
    let [old, new] = item.versions() else {
        panic!("expected two versions: {item:?}");
    };
    assert_eq!((old.id, new.origin), (recording, Origin::Import));
    assert_eq!(item.representative().unwrap().id, new.id, "it plays");
    // It keeps the broadcast's clock without claiming a measured place on it.
    let Clock::Mapped([span]) = item.clock_map(new) else {
        panic!("expected one span: {new:?}");
    };
    assert_eq!((span.broadcast, span.estimated), (1800.0, true));
    assert_eq!(item.clock_map(old).to_item(0.5), Some(1800.5));
    assert_eq!(item.title, "Cake");
    assert!(!file.exists());
    assert_eq!(fs::read(&renamed).unwrap(), left);
    let copy = file.with_file_name(new.file_name());
    assert_eq!(fixture.packets(&copy), fixture.packets(&renamed));
    assert_eq!(fixture.state(id), MediaState::Saved);
}

#[test]
fn another_file_of_a_video_whose_file_is_missing_keeps_what_the_item_says() {
    let fixture = Fixture::new();
    let first = fixture.clip(&fixture.dir.path().join("first.mp4"), 300);
    let id = done(fixture.import(&first, Some(VIDEO)));
    let before = fixture.item(id).0;
    fixture.rename_media(id);
    let folder = fixture.sources();
    for (name, tone) in [("a", 400), ("b", 500)] {
        fixture.clip(&folder.join(format!("{name} [{VIDEO}].mp4")), tone);
    }
    let stem = format!("a [{VIDEO}]");
    info_json(&folder, &stem, VIDEO, (CHANNEL_A, "Channel A"));

    let plan = fixture.plan(&[&folder]);
    let mut verdicts: Vec<_> = plan.entries().map(|entry| entry.verdict.clone()).collect();
    verdicts.sort_by_key(|verdict| !verdict.imports());
    assert!(
        matches!(verdicts[..], [Verdict::Attach { item }, Verdict::DuplicateInBatch { .. }] if item == id),
        "{verdicts:?}"
    );
    let source = folder.join(format!("{stem}.mp4"));
    let (_, state) = fixture.import_planned(&source);
    assert_eq!(state, format!("Done({id:?})"));
    let item = fixture.item(id).0;
    assert_eq!(item.versions().len(), 2);
    assert_eq!(
        (&item.title, &item.published, &item.description),
        (&before.title, &before.published, &before.description)
    );
    assert!(
        attachments(&item)
            .iter()
            .any(|(_, kind)| *kind == AttachmentKind::Info)
    );
}

#[test]
fn both_missing_files_of_one_video_come_back_in_one_batch() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Cake", VIDEO);
    let folder = fixture.sources();
    let copies: Vec<_> = [300, 400]
        .into_iter()
        .map(|tone| {
            let copy = fixture.clip(&folder.join(format!("{tone} [{VIDEO}].mkv")), tone);
            fixture.saved(id, Origin::Download, &copy);
            copy
        })
        .collect();
    fs::copy(&copies[0], folder.join(format!("again [{VIDEO}].mkv"))).unwrap();
    let before = fixture.item(id).0;
    let dir = fixture.item_dir(id);
    for version in before.versions() {
        fs::remove_file(dir.join(version.file_name())).unwrap();
    }

    // A file that nothing proves waits for the others, and then has no place left.
    fixture.clip(&folder.join(format!("0 [{VIDEO}].mp4")), 500);
    let plan = fixture.plan(&[&folder]);
    let count = |imports| {
        plan.entries()
            .filter(|e| e.verdict.imports() == imports)
            .count()
    };
    assert_eq!((count(true), count(false)), (2, 2));
    fixture.run(&Batch::new(plan).unwrap());

    assert_eq!(fixture.item(id).0, before);
    for (version, copy) in before.versions().iter().zip(&copies) {
        let back = fs::read(dir.join(version.file_name())).unwrap();
        assert_eq!(back, fs::read(copy).unwrap());
    }
}

#[test]
fn a_cancelled_refill_leaves_the_version_missing() {
    let fixture = Fixture::new();
    let source = fixture.video();
    let id = done(fixture.import(&source, None));
    let (file, _) = fixture.rename_media(id);
    let cancel = Cancel::default();
    let states = fixture.import_with(&fixture.request(&source, None), &cancel, |status| {
        if matches!(status, Status::Copying { .. }) {
            cancel.cancel();
        }
    });
    assert_eq!(states.last().unwrap(), "Cancelled");
    assert!(!file.exists());
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn only_a_file_that_no_version_names_can_be_picked_in_the_archive() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Cake", VIDEO);
    for tone in [300, 400] {
        let media = fixture.clip(&fixture.dir.path().join(format!("{tone}.mkv")), tone);
        fixture.saved(id, Origin::Download, &media);
    }
    let (item, first) = fixture.item(id);
    let second = first.with_file_name(item.versions()[1].file_name());
    fixture.rename_media(id);
    // The other version's own file, though the item misses one.
    let error = failed(fixture.import(&second, None));
    assert!(matches!(error, ImportError::InsideArchive(_)), "{error:?}");
    // The folder as a whole stays closed.
    let plan = fixture.plan(&[&fixture.item_dir(id)]);
    assert_eq!(plan.entries().count(), 0);
}
