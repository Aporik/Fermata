//! Clips across media changes, checked on generated media. Each second of picture shows its own
//! gray level, so a frame of an export tells which second of the broadcast it is.

use std::path::Path;
use std::process::Command;

use fermata_core::MediaKind;
use fermata_core::archive::{DefectKind, Download, Live, Origin, Placement, Reason, Span};
use jiff::Timestamp;

use super::*;
use crate::channels::tests::{open, registered};

fn ffmpeg() -> PathBuf {
    crate::tools::bundled_folder().join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX))
}

/// Writes 64x48 video whose second `n` shows broadcast second `broadcast(n)`, with a tone.
fn scene(target: &Path, seconds: u32, broadcast: &str) {
    let status = Command::new(ffmpeg())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "color=c=gray:s=64x48:r=10:d={seconds},format=yuv420p,\
             geq=lum='16+7*floor({broadcast})':cb=128:cr=128"
        ))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("sine=duration={seconds}:frequency=440"))
        .args([
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
            "-g",
            "10",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .args(["-f", "matroska"])
        .arg(target)
        .status()
        .unwrap();
    assert!(status.success());
}

/// Which broadcast second shows at `at` seconds into `file`, a video or, at 0, a picture.
fn second_at(file: &Path, at: f64) -> i32 {
    let mut command = Command::new(ffmpeg());
    command.args(["-v", "error"]);
    // A seek finds nothing in a single picture.
    if at > 0.0 {
        command.args(["-ss", &format!("{at}")]);
    }
    let output = command
        .arg("-i")
        .arg(file)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=64:48:out_range=tv",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "no frame at {at}");
    let plane = &output.stdout[..64 * 48];
    let luma = plane.iter().map(|&y| f64::from(y)).sum::<f64>() / plane.len() as f64;
    ((luma - 16.0) / 7.0).round() as i32
}

fn span(at: f64, broadcast: f64, length: f64) -> Span {
    Span {
        at,
        broadcast,
        length,
        estimated: false,
    }
}

/// A version to add: its origin, seconds, the broadcast second each second shows, its map, and
/// the defect an excerpt fills.
struct Made {
    origin: Origin,
    seconds: u32,
    broadcast: &'static str,
    map: Vec<Span>,
    defect: Option<DefectKind>,
}

fn made(origin: Origin, seconds: u32, broadcast: &'static str, map: Vec<Span>) -> Made {
    Made {
        origin,
        seconds,
        broadcast,
        map,
        defect: None,
    }
}

/// Adds `made` to `item`, creating the item with its first version. Returns the version.
fn add(library: &Library, item: &Item, made: Made) -> VersionId {
    let mut archive = lock(&library.archive);
    let mut media = archive.stage_media(MediaKind::Video, made.origin).unwrap();
    scene(media.path(), made.seconds, made.broadcast);
    media.set_map(made.map);
    if let Some(defect) = made.defect {
        media.set_defect(defect);
    }
    let version = media.version().id;
    let workspace = &mut lock(&library.workspace);
    if archive.catalog().items.contains_key(&item.id()) {
        let _saved = archive
            .update_item(item.id(), Some(&media), &[], workspace, |_| {})
            .unwrap();
    } else {
        let channel = archive.catalog().channels.keys().next().copied().unwrap();
        let _saved = archive
            .create_item(channel, item, Some(&media), &[], workspace)
            .unwrap();
    }
    version
}

/// Saves a `seconds`-long redownload of `item` placed on the clock of `against`, whose sound
/// lasts `length` seconds, by `map`. Returns the version.
fn redownload(
    library: &Library,
    item: ItemId,
    against: VersionId,
    length: f64,
    seconds: u32,
    map: Vec<Span>,
) -> VersionId {
    let mut archive = lock(&library.archive);
    let media = archive
        .stage_media(MediaKind::Video, Origin::Download)
        .unwrap();
    scene(media.path(), seconds, "T");
    let version = media.version().id;
    let download = Download {
        version,
        formats: "18".into(),
        size: 1,
        sha256: "0".repeat(64),
        at: Timestamp::UNIX_EPOCH,
    };
    let placement = Placement {
        against,
        length,
        map,
        equivalent: false,
    };
    let _saved = archive
        .add_download(
            item,
            &media,
            &download,
            Some(&placement),
            &[],
            &mut lock(&library.workspace),
            |_| {},
        )
        .unwrap();
    version
}

fn make_representative(library: &Library, item: ItemId, version: VersionId) {
    let _saved = lock(&library.archive)
        .update_item(item, None, &[], &mut lock(&library.workspace), |record| {
            assert!(record.set_representative(version));
        })
        .unwrap();
}

/// Discards `versions` as a promotion does once another version holds them.
fn discard(library: &Library, item: ItemId, versions: &[VersionId], reason: Reason) {
    let _saved = lock(&library.archive)
        .discard(
            item,
            versions,
            reason,
            &mut lock(&library.workspace),
            |_| {},
        )
        .unwrap();
}

fn mark(library: &Library, item: ItemId, clip: Clip) -> ClipId {
    let id = clip.id();
    let _saved = lock(&library.archive)
        .edit_user_work(
            item,
            Timestamp::now(),
            &mut lock(&library.workspace),
            |work| {
                work.add_clip(clip);
            },
        )
        .unwrap();
    id
}

fn live_item(library: &Library) -> Item {
    registered(library);
    let mut item = Item::new("Live", None);
    item.live = Some(Live::Provisional);
    item
}

/// Exports the clip exactly into `folder` and returns the file.
fn exported(library: &Library, item: ItemId, clip: ClipId, folder: &Path) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let result = export(
        library,
        item,
        ExportTarget::Clip { id: clip },
        ExportMode::Exact,
        folder,
        &Cancel::default(),
        |_| {},
    )
    .unwrap();
    let Exported::Saved { file } = result else {
        panic!("{result:?}");
    };
    folder.join(file)
}

fn on_clock(start: f64, end: f64) -> ClipPlace {
    ClipPlace {
        version: None,
        start,
        end,
    }
}

#[test]
fn a_clip_across_a_reconnect_joins_both_recording_parts() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let item = live_item(&library);
    // The stream dropped for 2 seconds between the parts.
    let first = add(
        &library,
        &item,
        made(Origin::Recording, 12, "T", vec![span(0.0, 0.0, 12.0)]),
    );
    add(
        &library,
        &item,
        made(Origin::Recording, 12, "T+14", vec![span(0.0, 14.0, 12.0)]),
    );
    let clip = mark(
        &library,
        item.id(),
        Clip::new("Song", first, 10.5, 16.5, Timestamp::now()),
    );
    assert_eq!(place(&library, item.id(), clip), Ok(on_clock(10.5, 16.5)));
    let file = exported(&library, item.id(), clip, &dir.path().join("out"));
    // The gap plays nothing.
    let length = fermata_core::import::MediaTool::in_folder(&crate::tools::bundled_folder())
        .unwrap()
        .probe(&file)
        .unwrap()
        .duration
        .unwrap()
        .as_secs_f64();
    assert!((length - 4.0).abs() < 0.1, "{length}");
    assert_eq!(second_at(&file, 0.0), 10);
    assert_eq!(second_at(&file, 1.3), 11);
    assert_eq!(second_at(&file, 1.6), 14);
    assert_eq!(second_at(&file, 3.9), 16);
}

#[test]
fn a_clip_keeps_its_scene_after_the_vod_replaces_the_recording() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let item = live_item(&library);
    let recording = add(
        &library,
        &item,
        made(Origin::Recording, 20, "T", vec![span(0.0, 0.0, 20.0)]),
    );
    let clip = mark(
        &library,
        item.id(),
        Clip::new("Song", recording, 5.5, 8.5, Timestamp::now()),
    );
    let before = exported(&library, item.id(), clip, &dir.path().join("before"));
    // The VOD starts 2 seconds into the broadcast, so its seconds differ from the recording's.
    let vod = add(
        &library,
        &item,
        made(Origin::Vod, 24, "T+2", vec![span(0.0, 2.0, 24.0)]),
    );
    make_representative(&library, item.id(), vod);
    discard(&library, item.id(), &[recording], Reason::Covered);
    assert_eq!(place(&library, item.id(), clip), Ok(on_clock(5.5, 8.5)));
    let listed = crate::user::records::records(&library, dir.path()).unwrap();
    assert_eq!(listed.work[0].clips[0].id(), clip);
    let after = exported(&library, item.id(), clip, &dir.path().join("after"));
    for file in [&before, &after] {
        assert_eq!(second_at(file, 0.0), 5);
        assert_eq!(second_at(file, 2.9), 8);
    }
}

#[test]
fn a_clip_over_a_studio_cut_plays_the_excerpt_that_holds_the_cut() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let item = live_item(&library);
    let recording = add(
        &library,
        &item,
        made(Origin::Recording, 26, "T", vec![span(0.0, 0.0, 26.0)]),
    );
    let clip = mark(
        &library,
        item.id(),
        Clip::new("Song", recording, 8.5, 14.5, Timestamp::now()),
    );
    // The VOD lacks broadcast seconds 10 to 13, which an excerpt of the recording keeps.
    let vod = add(
        &library,
        &item,
        made(
            Origin::Vod,
            23,
            "if(lt(T,10),T,T+3)",
            vec![span(0.0, 0.0, 10.0), span(10.0, 13.0, 13.0)],
        ),
    );
    add(
        &library,
        &item,
        Made {
            defect: Some(DefectKind::Cut),
            ..made(Origin::Excerpt, 3, "T+10", vec![span(0.0, 10.0, 3.0)])
        },
    );
    make_representative(&library, item.id(), vod);
    discard(&library, item.id(), &[recording], Reason::Excerpted);
    assert_eq!(place(&library, item.id(), clip), Ok(on_clock(8.5, 14.5)));
    let file = exported(&library, item.id(), clip, &dir.path().join("out"));
    assert_eq!(second_at(&file, 0.0), 8);
    assert_eq!(second_at(&file, 1.6), 10);
    assert_eq!(second_at(&file, 4.4), 12);
    assert_eq!(second_at(&file, 4.6), 13);
    assert_eq!(second_at(&file, 5.9), 14);
}

#[test]
fn a_clip_on_an_unplaced_version_plays_there() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    registered(&library);
    let item = Item::new("Upload", None);
    let old = add(&library, &item, made(Origin::Download, 20, "T", vec![]));
    let new = add(&library, &item, made(Origin::Download, 10, "T", vec![]));
    make_representative(&library, item.id(), new);
    let clip = mark(
        &library,
        item.id(),
        Clip::new("Song", old, 15.5, 18.5, Timestamp::now()),
    );
    assert_eq!(
        place(&library, item.id(), clip),
        Ok(ClipPlace {
            version: Some(old),
            start: 15.5,
            end: 18.5,
        })
    );
    let file = exported(&library, item.id(), clip, &dir.path().join("out"));
    assert_eq!(second_at(&file, 0.0), 15);
    // Nothing places the two on one clock, even where both have the seconds.
    let early = mark(
        &library,
        item.id(),
        Clip::new("Intro", old, 2.5, 4.5, Timestamp::now()),
    );
    assert_eq!(
        place(&library, item.id(), early),
        Ok(ClipPlace {
            version: Some(old),
            start: 2.5,
            end: 4.5,
        })
    );
}

#[test]
fn a_clip_of_a_placed_redownload_plays_on_the_bar() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    registered(&library);
    let item = Item::new("Upload", None);
    let old = add(&library, &item, made(Origin::Download, 20, "T", vec![]));
    let _new = redownload(
        &library,
        item.id(),
        old,
        20.0,
        10,
        vec![span(0.0, 0.0, 10.0)],
    );
    let clip = mark(
        &library,
        item.id(),
        Clip::new("Song", old, 15.5, 18.5, Timestamp::now()),
    );
    assert_eq!(place(&library, item.id(), clip), Ok(on_clock(15.5, 18.5)));
    let file = exported(&library, item.id(), clip, &dir.path().join("out"));
    assert_eq!(second_at(&file, 0.0), 15);
}

#[test]
fn a_frame_a_little_in_stands_for_a_clip_until_it_moves() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let item = live_item(&library);
    let recording = add(
        &library,
        &item,
        made(Origin::Recording, 12, "T", vec![span(0.0, 0.0, 12.0)]),
    );
    let clip = mark(
        &library,
        item.id(),
        Clip::new("Song", recording, 2.9, 9.0, Timestamp::now()),
    );
    let shown = |library: &Library, clip| {
        let (still, mime) = super::still(library, item.id(), clip)?;
        assert_eq!(mime, "image/jpeg");
        let file = dir.path().join("still.jpg");
        std::fs::write(&file, still).unwrap();
        Some(second_at(&file, 0.0))
    };
    // Neither the last frames of the scene before it nor one past the 2 seconds it looks at.
    let second = shown(&library, clip).unwrap();
    assert!((3..=5).contains(&second), "{second}");

    let path = {
        let archive = lock(&library.archive);
        let entry = &archive.catalog().items[&item.id()];
        let version = &entry.record.versions()[0];
        archive.root().join(&entry.folder).join(version.file_name())
    };
    std::fs::remove_file(path).unwrap();
    assert_eq!(shown(&library, clip), Some(second));
    let moved = mark(
        &library,
        item.id(),
        Clip::new("Next", recording, 4.0, 9.0, Timestamp::now()),
    );
    assert_eq!(shown(&library, moved), None);
}

#[test]
fn an_export_of_a_clip_no_longer_in_the_item_fails() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let item = live_item(&library);
    let recording = add(
        &library,
        &item,
        made(Origin::Recording, 4, "T", vec![span(0.0, 0.0, 4.0)]),
    );
    let clip = Clip::new("Song", recording, 1.0, 2.0, Timestamp::now());
    let result = export(
        &library,
        item.id(),
        ExportTarget::Clip { id: clip.id() },
        ExportMode::Copy,
        dir.path(),
        &Cancel::default(),
        |_| {},
    );
    assert_eq!(result, Err("the clip is no longer in the item".to_owned()));
}

#[test]
fn a_song_exports_its_range_of_the_bar_with_tags_and_leaves_no_clip() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let item = live_item(&library);
    let recording = add(
        &library,
        &item,
        made(Origin::Recording, 20, "T", vec![span(0.0, 0.0, 20.0)]),
    );
    let vod = add(
        &library,
        &item,
        made(Origin::Vod, 24, "T+2", vec![span(0.0, 2.0, 24.0)]),
    );
    make_representative(&library, item.id(), vod);
    discard(&library, item.id(), &[recording], Reason::Covered);
    let folder = dir.path().join("songs");
    std::fs::create_dir_all(&folder).unwrap();
    let range = |title: &str, artist: Option<&str>| {
        ExportTarget::Song(SongRange {
            id: Clip::new("Key", vod, 0.0, 1.0, Timestamp::now()).id(),
            start: 5.0,
            end: 9.0,
            title: title.to_owned(),
            artist: artist.map(str::to_owned),
        })
    };
    let result = export(
        &library,
        item.id(),
        range("Sora: live", Some("Kumo")),
        ExportMode::Exact,
        &folder,
        &Cancel::default(),
        |_| {},
    )
    .unwrap();
    let Exported::Saved { file } = result else {
        panic!("{result:?}");
    };
    assert!(file.starts_with("Sora live - Kumo ("), "{file}");
    let file = folder.join(file);
    assert_eq!(second_at(&file, 0.0), 5);
    assert_eq!(second_at(&file, 3.9), 8);
    let probe = Command::new(
        crate::tools::bundled_folder().join(format!("ffprobe{}", std::env::consts::EXE_SUFFIX)),
    )
    .args(["-v", "error", "-show_entries", "format_tags", "-of", "json"])
    .arg(&file)
    .output()
    .unwrap();
    let tags: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
    let tags = &tags["format"]["tags"];
    assert_eq!(tags["title"], "Sora: live");
    assert_eq!(tags["artist"], "Kumo");
    assert_eq!(tags["album"], "Live");
    assert!(tags["album_artist"].is_string());
    // Nothing of the bar lies past its end.
    let past = ExportTarget::Song(SongRange {
        start: 30.0,
        end: 40.0,
        ..match range("Sora", None) {
            ExportTarget::Song(range) => range,
            ExportTarget::Clip { .. } => unreachable!(),
        }
    });
    let result = export(
        &library,
        item.id(),
        past,
        ExportMode::Copy,
        &folder,
        &Cancel::default(),
        |_| {},
    );
    assert_eq!(result, Ok(Exported::Empty));
    let archive = lock(&library.archive);
    let work = archive.catalog().user_work.get(&item.id());
    assert!(work.is_none_or(|work| work.clips().is_empty()));
}
