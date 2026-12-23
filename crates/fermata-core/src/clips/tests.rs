use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::Timestamp;
use serde_json::json;

use super::*;
use crate::archive::{ItemId, VersionId};
use crate::import::{Cancel, MediaTool};
use crate::test_media::{ffmpeg, ffprobe, run};

/// A fresh ID, as the Archive gives one.
fn new_id<T: std::str::FromStr<Err: std::fmt::Debug>>() -> T {
    uuid::Uuid::new_v4().to_string().parse().unwrap()
}

fn clip_of(name: &str, version: VersionId, start: f64, end: f64) -> Clip {
    Clip::new(name, version, start, end, Timestamp::now())
}

fn span(at: f64, broadcast: f64, length: f64) -> serde_json::Value {
    json!({ "at": at, "broadcast": broadcast, "length": length })
}

/// An item of `versions`, each `(id, map)`, whose representative is `representative`, with
/// `trashed` in its trash.
fn item(
    versions: &[(VersionId, Vec<serde_json::Value>)],
    representative: VersionId,
    trashed: &[(VersionId, Vec<serde_json::Value>)],
) -> Item {
    let version = |(id, map): &(VersionId, Vec<serde_json::Value>)| json!({ "id": id, "file": format!("{id}.mkv"), "kind": "video", "origin": "download", "map": map });
    serde_json::from_value(json!({
        "format": 1,
        "id": new_id::<ItemId>(),
        "title": "Item",
        "versions": versions.iter().map(version).collect::<Vec<_>>(),
        "representative": representative,
        "trash": trashed.iter().map(|trashed| json!({
            "version": version(trashed),
            "reason": "requested",
            "at": "2026-12-01T00:00:00Z",
        })).collect::<Vec<_>>(),
    }))
    .unwrap()
}

fn placed(version: VersionId, start: f64, end: f64) -> Option<Placed> {
    Some(Placed {
        version,
        start,
        end,
    })
}

#[test]
fn a_bar_gives_each_piece_its_share_of_the_clip_and_skips_gaps() {
    let (first, second, sound) = (
        new_id::<VersionId>(),
        new_id::<VersionId>(),
        new_id::<VersionId>(),
    );
    let cut = |version, at| Cut { version, at };
    let pieces = [
        Piece {
            start: 0.0,
            end: 12.0,
            picture: cut(first, 3.0),
            sound: None,
        },
        Piece {
            start: 14.0,
            end: 20.0,
            picture: cut(second, 0.0),
            sound: Some(cut(sound, 1.0)),
        },
    ];
    assert_eq!(
        on_bar(&pieces, 10.5, 16.5),
        [
            Part {
                picture: cut(first, 13.5),
                sound: None,
                length: 1.5,
            },
            Part {
                picture: cut(second, 0.0),
                sound: Some(cut(sound, 1.0)),
                length: 2.5,
            },
        ]
    );
    assert!(on_bar(&pieces, 12.0, 14.0).is_empty());
}

#[test]
fn a_clip_on_the_representative_keeps_its_seconds() {
    let version = new_id::<VersionId>();
    let item = item(&[(version, vec![span(0.0, 4.0, 50.0)])], version, &[]);
    let clip = clip_of("Song", version, 10.0, 20.0);
    assert_eq!(place(&item, &clip, |_| None), placed(version, 10.0, 20.0));
}

#[test]
fn a_clip_follows_the_maps_to_a_new_representative() {
    let (old, new) = (new_id::<VersionId>(), new_id::<VersionId>());
    // The new version starts 2 seconds later.
    let item = item(
        &[
            (old, vec![span(0.0, 0.0, 100.0)]),
            (new, vec![span(0.0, 2.0, 100.0)]),
        ],
        new,
        &[],
    );
    let clip = clip_of("Song", old, 10.0, 20.0);
    assert_eq!(place(&item, &clip, |_| None), placed(new, 8.0, 18.0));
}

#[test]
fn where_the_representative_lacks_the_range_the_clip_plays_on_its_own_version() {
    let (old, new) = (new_id::<VersionId>(), new_id::<VersionId>());
    let item = item(
        &[
            (old, vec![span(0.0, 0.0, 100.0)]),
            (new, vec![span(0.0, 0.0, 10.0)]),
        ],
        new,
        &[],
    );
    let clip = clip_of("Song", old, 15.0, 18.0);
    assert_eq!(place(&item, &clip, |_| None), placed(old, 15.0, 18.0));
    // Nor does a representative play past its end.
    let whole = || vec![span(0.0, 0.0, 100.0)];
    let item = super::tests::item(&[(old, whole()), (new, whole())], new, &[]);
    let length = |version: &Version| (version.id == new).then_some(16.0);
    assert_eq!(place(&item, &clip, length), placed(old, 15.0, 18.0));
}

#[test]
fn a_clip_whose_version_left_the_item_follows_the_map_it_kept() {
    let (gone, kept) = (new_id::<VersionId>(), new_id::<VersionId>());
    let item = item(
        &[(kept, vec![span(0.0, 0.0, 100.0)])],
        kept,
        &[(gone, vec![span(0.0, 30.0, 20.0)])],
    );
    let clip = clip_of("Song", gone, 5.0, 8.0);
    assert_eq!(place(&item, &clip, |_| None), placed(kept, 35.0, 38.0));
}

#[test]
fn a_clip_that_no_version_holds_plays_on_the_representative_at_its_own_seconds() {
    let (forgotten, kept) = (new_id::<VersionId>(), new_id::<VersionId>());
    let item = item(&[(kept, vec![span(0.0, 0.0, 10.0)])], kept, &[]);
    let clip = clip_of("Song", forgotten, 15.0, 18.0);
    assert_eq!(place(&item, &clip, |_| None), placed(kept, 15.0, 18.0));
}

#[test]
fn a_clip_across_a_cut_in_the_representative_plays_on_a_version_that_holds_it_whole() {
    let (recording, vod) = (new_id::<VersionId>(), new_id::<VersionId>());
    let item = item(
        &[
            (recording, vec![span(0.0, 0.0, 30.0)]),
            (vod, vec![span(0.0, 0.0, 10.0), span(10.0, 13.0, 17.0)]),
        ],
        vod,
        &[],
    );
    let clip = clip_of("Song", recording, 9.0, 14.0);
    assert_eq!(place(&item, &clip, |_| None), placed(recording, 9.0, 14.0));
}

// Exports of generated media. Each second of picture shows its own gray level, so a frame tells
// which second it is.

fn tool() -> MediaTool {
    MediaTool::in_folder(&crate::test_tools()).unwrap()
}

/// `seconds` of 64x48 video whose second `n` has luma `16 + 7 * (n + from)`, with a tone, in
/// MPEG-4 Part 2 and AAC with a keyframe every second.
fn scene(target: &Path, from: u32, seconds: u32) {
    run(
        &format!(
            "-f lavfi -i color=c=gray:s=64x48:r=10:d={seconds},format=yuv420p,\
             geq=lum='16+7*floor(T+{from})':cb=128:cr=128 \
             -f lavfi -i sine=duration={seconds}:frequency=440 \
             -c:v mpeg4 -q:v 2 -g 10 -c:a aac -shortest"
        ),
        target,
    );
}

/// Which second of [`scene`] shows at `at` seconds into `file`.
fn second_at(file: &Path, at: f64) -> i32 {
    let output = Command::new(ffmpeg())
        .args(["-v", "error", "-ss", &format!("{at}"), "-i"])
        .arg(file)
        .args([
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "no frame at {at}");
    // The luma plane of a 64x48 frame comes first.
    let plane = &output.stdout[..64 * 48];
    let luma = plane.iter().map(|&y| f64::from(y)).sum::<f64>() / plane.len() as f64;
    ((luma - 16.0) / 7.0).round() as i32
}

fn streams(file: &Path) -> Vec<String> {
    let output = Command::new(ffprobe())
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| line.trim().to_owned())
        .collect()
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

struct Setup {
    _dir: tempfile::TempDir,
    archive: PathBuf,
    folder: PathBuf,
    media: PathBuf,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("archive");
    let folder = dir.path().join("exports");
    let media = dir.path().join("media");
    for path in [&archive, &folder, &media] {
        fs::create_dir(path).unwrap();
    }
    Setup {
        _dir: dir,
        archive,
        folder,
        media,
    }
}

fn stretch(file: &Path, at: f64, length: f64) -> Stretch {
    Stretch {
        picture: Source {
            file: file.to_owned(),
            at,
        },
        sound: None,
        length,
    }
}

fn write(setup: &Setup, mode: Mode, stretches: &[Stretch]) -> Result<PathBuf, ExportError> {
    write_tagged(setup, mode, stretches, &[])
}

fn write_tagged(
    setup: &Setup,
    mode: Mode,
    stretches: &[Stretch],
    metadata: &[(&str, &str)],
) -> Result<PathBuf, ExportError> {
    let tool = tool();
    let export = Export {
        tool: &tool,
        mode,
        stretches,
        archive: &setup.archive,
        folder: &setup.folder,
        name: "Song",
        metadata,
    };
    super::export(&export, &Cancel::default(), |_| {})
}

/// The file's tags, keys lowercased, as players read them.
fn tags(file: &Path) -> Vec<(String, String)> {
    let output = Command::new(ffprobe())
        .args(["-v", "error", "-show_entries", "format_tags", "-of", "json"])
        .arg(file)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut tags: Vec<(String, String)> = (json["format"]["tags"].as_object())
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| Some((key.to_lowercase(), value.as_str()?.to_owned())))
        .filter(|(key, _)| ["title", "artist", "album_artist", "album"].contains(&key.as_str()))
        .collect();
    tags.sort();
    tags
}

#[test]
fn every_export_writes_the_tags_it_is_given() {
    let setup = setup();
    let source = setup.media.join("source.mkv");
    scene(&source, 0, 8);
    let metadata = [
        ("title", "Sora"),
        ("artist", "Kumo"),
        ("album_artist", "Channel"),
        ("album", "Evening"),
    ];
    let mut expected: Vec<(String, String)> = (metadata.iter())
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    expected.sort();
    for mode in [Mode::Copy, Mode::Exact, Mode::Sound] {
        let file = write_tagged(&setup, mode, &[stretch(&source, 2.0, 3.0)], &metadata).unwrap();
        assert_eq!(tags(&file), expected, "{mode:?}");
    }
    let (first, second) = (setup.media.join("001.mkv"), setup.media.join("002.mka"));
    scene(&first, 0, 4);
    crate::test_media::sound(&second, 0);
    let stretches = [stretch(&first, 0.0, 2.0), stretch(&second, 1.0, 2.0)];
    let file = write_tagged(&setup, Mode::Sound, &stretches, &metadata).unwrap();
    assert_eq!(tags(&file), expected);
}

#[test]
fn an_exact_export_starts_at_the_clip_frame_and_lasts_its_length() {
    let setup = setup();
    let source = setup.media.join("source.mkv");
    scene(&source, 0, 12);
    let file = write(&setup, Mode::Exact, &[stretch(&source, 3.5, 4.0)]).unwrap();
    assert_eq!(file, setup.folder.join("Song.mp4"));
    assert_eq!(streams(&file), ["h264", "aac"]);
    assert!((crate::test_media::duration(&file) - 4.0).abs() < 0.1);
    assert_eq!(second_at(&file, 0.0), 3);
    assert_eq!(second_at(&file, 3.8), 7);
    assert_eq!(names(&setup.folder), ["Song.mp4"]);
}

#[test]
fn an_exact_export_joins_files_without_a_gap_or_a_repeat() {
    let setup = setup();
    let (first, second) = (setup.media.join("001.mkv"), setup.media.join("002.mkv"));
    scene(&first, 0, 12);
    scene(&second, 14, 12);
    let file = write(
        &setup,
        Mode::Exact,
        &[stretch(&first, 10.5, 1.5), stretch(&second, 0.0, 2.5)],
    )
    .unwrap();
    assert!((crate::test_media::duration(&file) - 4.0).abs() < 0.1);
    assert_eq!(second_at(&file, 0.0), 10);
    assert_eq!(second_at(&file, 1.3), 11);
    assert_eq!(second_at(&file, 1.6), 14);
    assert_eq!(second_at(&file, 3.9), 16);
}

#[test]
fn a_copy_export_keeps_the_streams_and_starts_at_the_keyframe_before_the_clip() {
    let setup = setup();
    let source = setup.media.join("source.mkv");
    scene(&source, 0, 12);
    let file = write(&setup, Mode::Copy, &[stretch(&source, 3.5, 4.0)]).unwrap();
    assert_eq!(file, setup.folder.join("Song.mkv"));
    assert_eq!(streams(&file), ["mpeg4", "aac"]);
    assert_eq!(second_at(&file, 0.0), 3);
    let length = crate::test_media::duration(&file);
    assert!((4.0..=5.1).contains(&length), "{length}");
}

#[test]
fn a_copy_refuses_files_of_different_formats() {
    let setup = setup();
    let (first, second) = (setup.media.join("001.mkv"), setup.media.join("002.mkv"));
    scene(&first, 0, 4);
    run(
        "-f lavfi -i testsrc=duration=4:size=32x24:rate=10 -c:v mpeg4",
        &second,
    );
    let stretches = [stretch(&first, 0.0, 2.0), stretch(&second, 0.0, 2.0)];
    assert!(matches!(
        write(&setup, Mode::Copy, &stretches),
        Err(ExportError::Mixed)
    ));
    assert!(names(&setup.folder).is_empty());
}

#[test]
fn a_sound_export_copies_the_sound_alone() {
    let setup = setup();
    let source = setup.media.join("source.mkv");
    scene(&source, 0, 8);
    let file = write(&setup, Mode::Sound, &[stretch(&source, 2.0, 3.0)]).unwrap();
    assert_eq!(file, setup.folder.join("Song.m4a"));
    assert_eq!(streams(&file), ["aac"]);
    assert!((crate::test_media::duration(&file) - 3.0).abs() < 0.1);
}

#[test]
fn sound_of_different_codecs_is_encoded_as_one() {
    let setup = setup();
    let (first, second) = (setup.media.join("001.mkv"), setup.media.join("002.mka"));
    scene(&first, 0, 4);
    crate::test_media::sound(&second, 0);
    let file = write(
        &setup,
        Mode::Sound,
        &[stretch(&first, 0.0, 2.0), stretch(&second, 1.0, 2.0)],
    )
    .unwrap();
    assert_eq!(file, setup.folder.join("Song.m4a"));
    assert_eq!(streams(&file), ["aac"]);
    assert!((crate::test_media::duration(&file) - 4.0).abs() < 0.1);
}

#[test]
fn sound_from_another_file_plays_over_the_picture() {
    let setup = setup();
    let (picture, sound) = (setup.media.join("vod.mkv"), setup.media.join("excerpt.mka"));
    scene(&picture, 0, 8);
    crate::test_media::sound(&sound, 0);
    let stretches = [Stretch {
        picture: Source {
            file: picture.clone(),
            at: 2.5,
        },
        sound: Some(Source {
            file: sound,
            at: 1.0,
        }),
        length: 2.0,
    }];
    let file = write(&setup, Mode::Exact, &stretches).unwrap();
    assert_eq!(streams(&file), ["h264", "aac"]);
    assert_eq!(second_at(&file, 0.0), 2);
    let copied = write(&setup, Mode::Copy, &stretches).unwrap();
    assert_eq!(streams(&copied), ["mpeg4", "opus"]);
}

#[test]
fn an_export_into_the_archive_is_refused() {
    let setup = setup();
    let source = setup.media.join("source.mkv");
    scene(&source, 0, 4);
    let inside = setup.archive.join("channels");
    fs::create_dir(&inside).unwrap();
    let tool = tool();
    let stretches = [stretch(&source, 0.0, 2.0)];
    for folder in [&setup.archive, &inside] {
        let export = Export {
            tool: &tool,
            mode: Mode::Copy,
            stretches: &stretches,
            archive: &setup.archive,
            folder,
            name: "Song",
            metadata: &[],
        };
        assert!(matches!(
            super::export(&export, &Cancel::default(), |_| {}),
            Err(ExportError::InsideArchive)
        ));
    }
    assert_eq!(names(&setup.archive), ["channels"]);
    assert!(names(&inside).is_empty());
}

#[test]
fn a_cancelled_export_leaves_no_file() {
    let setup = setup();
    let source = setup.media.join("source.mkv");
    scene(&source, 0, 30);
    let tool = tool();
    let stretches = [stretch(&source, 0.0, 30.0)];
    for mode in [Mode::Copy, Mode::Exact, Mode::Sound] {
        let export = Export {
            tool: &tool,
            mode,
            stretches: &stretches,
            archive: &setup.archive,
            folder: &setup.folder,
            name: "Song",
            metadata: &[],
        };
        let cancel = Cancel::default();
        let result = super::export(&export, &cancel, |_| cancel.cancel());
        assert!(matches!(result, Err(ExportError::Cancelled)), "{mode:?}");
        assert!(names(&setup.folder).is_empty(), "{mode:?}");
    }
}

#[test]
fn an_export_never_replaces_a_file() {
    let setup = setup();
    let source = setup.media.join("source.mkv");
    scene(&source, 0, 4);
    fs::write(setup.folder.join("Song.mkv"), b"mine").unwrap();
    let file = write(&setup, Mode::Copy, &[stretch(&source, 0.0, 2.0)]).unwrap();
    assert_eq!(file, setup.folder.join("Song (2).mkv"));
    assert_eq!(fs::read(setup.folder.join("Song.mkv")).unwrap(), b"mine");
}
