//! How loud a media file is, so the player can turn loud files down.
//!
//! [`measure`] reads the integrated loudness of the first audio stream with ffmpeg's `ebur128`,
//! once per version. [`Loudness::gain`] turns a file louder than [`TARGET`] down to it and never
//! turns a quiet one up.

use std::io::{self, ErrorKind};
use std::path::Path;
use std::process::Stdio;

use crate::process::{Process, command};

/// Integrated loudness that playback turns loud files down to, in LUFS.
pub const TARGET: f64 = -16.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loudness {
    /// Integrated loudness in LUFS.
    Lufs(f64),
    /// No sound to measure, or none that ffmpeg could give a value for.
    Silent,
}

impl Loudness {
    /// The factor on the person's volume that brings the file down to [`TARGET`]. At most 1.
    pub fn gain(self) -> f64 {
        match self {
            Self::Lufs(lufs) => 10_f64.powf((TARGET - lufs) / 20.0).min(1.0),
            Self::Silent => 1.0,
        }
    }
}

/// The integrated loudness of `file`'s first audio stream, which the caller knows it has. `Err`
/// when the file could not be read, which may pass, as while the Archive is away.
pub(crate) fn measure(ffmpeg: &Path, file: &Path) -> io::Result<Loudness> {
    let mut ebur128 = command(ffmpeg);
    ebur128
        .args(["-nostdin", "-hide_banner", "-nostats", "-i"])
        .arg(file)
        .args(["-map", "0:a:0", "-af", "ebur128=framelog=quiet"])
        .args(["-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let output = Process::output(ebur128)?;
    if !output.status.success() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "ffmpeg could not read the file",
        ));
    }
    let report = String::from_utf8_lossy(&output.stderr);
    Ok(integrated(&report).map_or(Loudness::Silent, Loudness::Lufs))
}

/// The `I:` value under `Integrated loudness:` in the summary that `ebur128` prints last.
fn integrated(report: &str) -> Option<f64> {
    let summary = &report[report.rfind("Integrated loudness:")?..];
    let line = summary
        .lines()
        .find_map(|line| line.trim().strip_prefix("I:"))?;
    let value = line
        .trim()
        .strip_suffix("LUFS")?
        .trim()
        .parse::<f64>()
        .ok()?;
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::MediaTool;
    use crate::test_media::{clip, run};

    /// Measures `file` as the player does, after ffprobe read its facts.
    fn measured(file: &Path) -> Loudness {
        let tool = MediaTool::in_folder(&crate::test_tools()).unwrap();
        let facts = tool.facts(file).unwrap();
        tool.loudness(file, facts).unwrap()
    }

    #[test]
    fn loud_files_are_turned_down_and_quiet_ones_are_left() {
        let gain = |lufs| Loudness::Lufs(lufs).gain();
        assert!((gain(-10.0) - 10_f64.powf(-6.0 / 20.0)).abs() < 1e-12);
        assert_eq!(gain(-16.0), 1.0);
        assert_eq!(gain(-30.0), 1.0);
        assert_eq!(Loudness::Silent.gain(), 1.0);
    }

    #[test]
    fn the_summary_value_is_read() {
        let report = "[Parsed_ebur128_0 @ 0] t: 0.1 I: -70.0 LUFS\n\
            [Parsed_ebur128_0 @ 0] Summary:\n\n  Integrated loudness:\n    I:         -21.8 LUFS\n\
            \x20   Threshold: -31.8 LUFS\n\n  Loudness range:\n    LRA:         0.0 LU\n";
        assert_eq!(integrated(report), Some(-21.8));
        assert_eq!(integrated("no summary"), None);
    }

    #[test]
    fn a_louder_tone_measures_louder() {
        let dir = tempfile::tempdir().unwrap();
        let quiet = dir.path().join("quiet.mka");
        let loud = dir.path().join("loud.mka");
        run(
            "-f lavfi -i sine=duration=4:frequency=440 -af volume=-20dB -c:a libopus",
            &quiet,
        );
        run(
            "-f lavfi -i sine=duration=4:frequency=440 -af volume=8dB -c:a libopus",
            &loud,
        );
        let (Loudness::Lufs(quiet), Loudness::Lufs(loud)) = (measured(&quiet), measured(&loud))
        else {
            panic!("a tone has a value");
        };
        assert!((loud - quiet - 28.0).abs() < 1.0, "{quiet} {loud}");
        assert!(loud > TARGET, "{loud}");
    }

    #[test]
    fn a_video_with_sound_is_measured_and_one_without_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let with = dir.path().join("with.mkv");
        clip(&with, 0);
        assert!(matches!(measured(&with), Loudness::Lufs(_)));
        let without = dir.path().join("without.mkv");
        run(
            "-f lavfi -i testsrc=duration=2:size=64x48:rate=10 -c:v mpeg4",
            &without,
        );
        assert_eq!(measured(&without), Loudness::Silent);
    }

    #[test]
    fn a_missing_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(measure(&crate::test_media::ffmpeg(), &dir.path().join("gone.mkv")).is_err());
    }
}
