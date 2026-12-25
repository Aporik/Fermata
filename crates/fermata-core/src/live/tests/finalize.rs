//! Finalizing parts that are already on disk.

use super::*;

#[test]
fn the_copy_of_a_part_that_starts_late_or_was_cut_is_seekable() {
    use crate::{test_media as media, timestamps};
    let fixture = Fixture::new();
    let item = fixture.item("late");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    let record = part::Record {
        video: "late".into(),
        began: Some(Timestamp::from_second(1_700_000_000).unwrap()),
        ..part::Record::default()
    };
    // MPEG-TS as it arrives, 100 seconds into the stream's clock, then one cut mid-packet.
    media::clip(&folder.join("001.ts"), 100);
    media::truncated(&folder.join("002.mkv"));
    for number in [1, 2] {
        part::write(&folder, number, &record).unwrap();
    }
    let finalized = fixture.finalize(item);
    assert_eq!(saved(&finalized), 2, "{finalized:?}");
    let archive = lock(&fixture.shared.archive);
    let entry = &archive.catalog().items[&item];
    for version in entry.record.versions() {
        let file = archive.root().join(&entry.folder).join(version.file_name());
        assert_eq!(timestamps::check(&media::ffprobe(), &file).unwrap(), None);
        assert!(media::duration(&file) > 2.0);
    }
}

#[test]
fn a_finalized_recording_gives_its_item_the_start_that_its_parts_know() {
    let fixture = Fixture::new();
    let at = |second: i64| Timestamp::from_second(1_700_000_000 + second).unwrap();
    let item = fixture.item("dated");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    for (number, start) in [(1, None), (2, Some(at(5))), (3, Some(at(9)))] {
        crate::test_media::clip(&folder.join(format!("{}.ts", part::stem(number))), 0);
        let record = part::Record {
            video: "dated".into(),
            began: Some(at(10)),
            stream_start: start,
            ..part::Record::default()
        };
        part::write(&folder, number, &record).unwrap();
    }
    assert_eq!(saved(&fixture.finalize(item)), 3);
    let archive = lock(&fixture.shared.archive);
    assert_eq!(archive.catalog().items[&item].record.started(), Some(at(5)));
}

/// A crash during a remux leaves the part, whose record already names the staged version.
#[test]
fn a_part_is_finalized_again_after_a_crash_whose_remux_was_cleared() {
    let fixture = Fixture::new();
    let item = fixture.item("crashed");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    crate::test_media::clip(&folder.join("001.ts"), 0);
    let staged = lock(&fixture.shared.archive)
        .stage_media(MediaKind::Video, Origin::Recording)
        .unwrap();
    std::fs::write(staged.path(), "partial remux").unwrap();
    let record = part::Record {
        video: "crashed".into(),
        version: Some(staged.version().id),
        ..part::Record::default()
    };
    part::write(&folder, 1, &record).unwrap();
    let remux = staged.path().to_owned();
    drop(staged);

    let cleared = lock(&fixture.shared.archive).leftovers().unwrap().clear();
    assert_eq!(cleared.entries, 1);
    assert!(!remux.exists());
    assert!(part::list(&folder).unwrap()[0].size > 0);
    assert_eq!(saved(&fixture.finalize(item)), 1);
    let archive = lock(&fixture.shared.archive);
    assert_eq!(archive.catalog().items[&item].missing, []);
}

#[test]
fn every_part_is_saved_after_the_first_moves_the_item_folder() {
    let fixture = Fixture::new();
    let item = fixture.item("a1B2c3D4e5F");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    for number in ["001", "002"] {
        let made = std::process::Command::new(ffmpeg())
            .args(["-loglevel", "error", "-f", "lavfi", "-i"])
            .args(["testsrc2=d=2:s=160x90", "-f", "mpegts"])
            .arg(folder.join(format!("{number}.ts")))
            .status()
            .unwrap();
        assert!(made.success());
    }
    assert_eq!(saved(&fixture.finalize(item)), 2);
    assert!(!folder.exists() && !fixture.folder(item).exists());
    let archive = lock(&fixture.shared.archive);
    let entry = &archive.catalog().items[&item];
    assert!(entry.folder.ends_with("/lives/undated Live [a1B2c3D4e5F]"));
    let names: Vec<_> = (entry.record.versions().iter())
        .map(|version| version.file_name())
        .collect();
    assert_eq!(
        names,
        [
            "undated Live (recording) [a1B2c3D4e5F].mkv",
            "undated Live (recording 2) [a1B2c3D4e5F].mkv",
        ]
    );
    assert_eq!(entry.missing, []);
}
