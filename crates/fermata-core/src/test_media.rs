//! Media that tests make with ffmpeg's generated sources, and what they read back from it.

mod cache;
pub(crate) mod synth;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn ffmpeg() -> PathBuf {
    crate::process::bundled(&crate::test_tools(), "ffmpeg").expect("ffmpeg is bundled")
}

pub(crate) fn ffprobe() -> PathBuf {
    crate::process::bundled(&crate::test_tools(), "ffprobe").expect("ffprobe is bundled")
}

/// Runs ffmpeg with `args`, split at spaces, writing `target`.
pub(crate) fn run(args: &str, target: &Path) {
    let status = Command::new(ffmpeg())
        .args(["-v", "error", "-y"])
        .args(args.split(' '))
        .arg(target)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "ffmpeg could not write {}",
        target.display()
    );
}

/// Four seconds of video with sound, starting at `start` seconds, in the container that the
/// extension of `target` names. MPEG-4 Part 2 has B-frames, as most saved video does.
pub(crate) fn clip(target: &Path, start: u32) {
    run(
        &format!(
            "-f lavfi -i testsrc=duration=4:size=64x48:rate=10 \
             -f lavfi -i sine=duration=4:frequency=440 \
             -c:v mpeg4 -bf 2 -c:a aac -shortest -output_ts_offset {start}"
        ),
        target,
    );
}

/// Four seconds of sound alone, starting at `start` seconds.
pub(crate) fn sound(target: &Path, start: u32) {
    run(
        &format!(
            "-f lavfi -i sine=duration=4:frequency=440 -c:a libopus -output_ts_offset {start}"
        ),
        target,
    );
}

/// A clip as a fragmented MP4, the way a live stream's DASH parts join.
pub(crate) fn fragmented(target: &Path) {
    run(
        "-f lavfi -i testsrc=duration=4:size=64x48:rate=10 \
         -f lavfi -i sine=duration=4:frequency=440 \
         -c:v mpeg4 -bf 2 -c:a aac -shortest \
         -movflags +frag_keyframe+empty_moov+default_base_moof",
        target,
    );
}

/// A Matroska clip cut at 70%, as by a copy that stopped.
pub(crate) fn truncated(target: &Path) {
    clip(target, 0);
    let bytes = fs::read(target).unwrap();
    fs::write(target, &bytes[..bytes.len() * 7 / 10]).unwrap();
}

/// The file's length in seconds, as its container says.
pub(crate) fn duration(file: &Path) -> f64 {
    let output = Command::new(ffprobe())
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}
