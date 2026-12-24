//! Files that the WebView's player seeks wrong, made with ffmpeg's generated sources.

use std::fs::{self, File};
use std::process::{Command, Stdio};

use super::*;
use crate::import::MediaTool;
use crate::test_media::{clip, duration, ffmpeg, ffprobe, fragmented, sound, truncated};

fn checked(file: &Path) -> Option<Defect> {
    check(&ffprobe(), file).unwrap()
}

#[test]
fn a_clip_that_starts_at_zero_passes_in_every_container() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["clip.mkv", "clip.mp4", "clip.webm"] {
        let file = dir.path().join(name);
        if name.ends_with("webm") {
            crate::test_media::run(
                "-f lavfi -i testsrc=duration=2:size=64x48:rate=10 -c:v libvpx-vp9 -deadline realtime",
                &file,
            );
        } else {
            clip(&file, 0);
        }
        assert_eq!(checked(&file), None, "{name}");
    }
    let file = dir.path().join("sound.mka");
    sound(&file, 0);
    assert_eq!(checked(&file), None);
}

#[test]
fn a_start_at_100_seconds_is_found_and_copied_to_start_at_zero() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["late.mkv", "late.mp4", "late.mka"] {
        let file = dir.path().join(name);
        if name.ends_with("mka") {
            sound(&file, 100);
        } else {
            clip(&file, 100);
        }
        let Some(Defect::Offset(start)) = checked(&file) else {
            panic!("{name} starts at 0");
        };
        assert!((start - 100.0).abs() < 0.1, "{name} starts at {start}");
        let fixed = dir.path().join(format!("{name}.mkv"));
        remux(&ffmpeg(), &file, &fixed).unwrap();
        assert_eq!(checked(&fixed), None, "{name}");
        let first = first_timestamp(&ffprobe(), &fixed).unwrap().unwrap();
        assert!(first.abs() < 0.001, "{name} starts at {first}");
        assert!((duration(&fixed) - 4.0).abs() < 0.2, "{name}");
    }
}

#[test]
fn a_fragmented_mp4_is_found_and_copied_into_matroska() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fragmented.mp4");
    fragmented(&file);
    assert_eq!(checked(&file), Some(Defect::Fragmented));
    let fixed = dir.path().join("fixed.mkv");
    remux(&ffmpeg(), &file, &fixed).unwrap();
    assert_eq!(checked(&fixed), None);
    assert!((duration(&fixed) - 4.0).abs() < 0.2);
}

#[test]
fn a_truncated_or_unfinished_matroska_file_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cut.mkv");
    truncated(&file);
    assert_eq!(checked(&file), Some(Defect::Truncated));
    let fixed = dir.path().join("fixed.mkv");
    remux(&ffmpeg(), &file, &fixed).unwrap();
    assert_eq!(checked(&fixed), None);
    // The copy holds what the cut file held, and says so.
    let length = duration(&fixed);
    assert!(length > 1.0 && length < 3.5, "{length}");

    // A writer that streams Matroska leaves the size unknown until it finishes.
    let source = dir.path().join("source.mkv");
    clip(&source, 0);
    let streamed = dir.path().join("streamed.mkv");
    let status = Command::new(ffmpeg())
        .args(["-v", "error", "-i"])
        .arg(&source)
        .args(["-c", "copy", "-f", "matroska", "-"])
        .stdout(Stdio::from(File::create(&streamed).unwrap()))
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(checked(&streamed), Some(Defect::Truncated));
}

#[test]
fn a_file_ffprobe_cannot_read_cannot_be_checked() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("text.mkv");
    fs::write(&text, "not media").unwrap();
    assert!(check(&ffprobe(), &text).is_err());
}

#[test]
fn one_run_of_ffprobe_finds_what_each_check_finds() {
    let dir = tempfile::tempdir().unwrap();
    let tool = MediaTool::in_folder(&crate::test_tools()).unwrap();
    let same = |name: &str, make: &dyn Fn(&Path), sound: bool| {
        let file = dir.path().join(name);
        make(&file);
        let facts = tool.facts(&file).unwrap();
        assert_eq!(facts.seekable, checked(&file).is_none(), "{name}");
        assert_eq!(facts.length, Some(duration(&file)), "{name}");
        assert_eq!(facts.sound, sound, "{name}");
    };
    same("clip.mkv", &|file| clip(file, 0), true);
    same("late.mkv", &|file| clip(file, 100), true);
    same("late.mka", &|file| sound(file, 100), true);
    same("cut.mkv", &truncated, true);
    same("fragmented.mp4", &fragmented, true);
    let silent = "-f lavfi -i testsrc=duration=2:size=64x48:rate=10 -c:v mpeg4";
    same(
        "silent.mkv",
        &|file| crate::test_media::run(silent, file),
        false,
    );
    let text = dir.path().join("text.mkv");
    fs::write(&text, "not media").unwrap();
    assert_eq!(tool.facts(&text), None);
}

#[test]
fn mp4_boxes_past_the_file_or_inside_a_broken_one_stop_the_walk() {
    // `ftyp`, then a `moov` that claims more bytes than the file holds.
    let mut bytes = Vec::new();
    bytes.extend(16u32.to_be_bytes());
    bytes.extend(b"ftypisom");
    bytes.extend([0; 4]);
    bytes.extend(1_000u32.to_be_bytes());
    bytes.extend(b"moov");
    let length = bytes.len() as u64;
    let mut reader = io::Cursor::new(bytes);
    assert!(!mp4_fragmented(&mut reader, length).unwrap());
}

#[test]
fn ebml_sizes_read_every_length_and_the_unknown_size() {
    let read = |bytes: &[u8]| vint(&mut io::Cursor::new(bytes.to_vec())).unwrap();
    assert_eq!(read(&[0x81]), Some(Some(1)));
    assert_eq!(read(&[0x40, 0x02]), Some(Some(2)));
    assert_eq!(read(&[0x01, 0, 0, 0, 0, 0, 1, 0]), Some(Some(256)));
    assert_eq!(read(&[0xFF]), Some(None));
    assert_eq!(
        read(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]),
        Some(None)
    );
    assert_eq!(read(&[0x00]), None);
    assert_eq!(read(&[0x40]), None);
}
