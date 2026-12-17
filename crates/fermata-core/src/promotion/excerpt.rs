//! Cuts the ranges that only one version holds out of it, by stream copy, so an excerpt keeps
//! the source's encoding.
//!
//! A video cut starts at the last keyframe at or before its range and ends at the first keyframe
//! at or after it, so it plays from its first frame and loses nothing at either edge. A cut of
//! sound starts where a seek to its range lands, which in a video is that keyframe, and ends with
//! the packet that holds the range's end.

use std::path::Path;
use std::process::Stdio;

use super::{Comparator, Range};
use crate::MediaKind;
use crate::archive::Span;
use crate::process::{Process, command};

/// How far around a range ffprobe looks for keyframes, in seconds.
const KEYFRAME_SEARCH: f64 = 30.0;
/// Ranges of one source closer than this in its own time are cut as one excerpt, in seconds.
const JOIN: f64 = 1.0;

/// One excerpt to cut, in the source's own seconds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cut {
    pub(crate) start: f64,
    /// `None` cuts to the end of the source.
    pub(crate) end: Option<f64>,
}

/// The source's own ranges that hold the broadcast `ranges`, joined where they nearly touch.
pub(crate) fn own_ranges(map: &[Span], ranges: &[Range]) -> Vec<Range> {
    let mut own: Vec<Range> = map
        .iter()
        .flat_map(|span| {
            ranges.iter().filter_map(move |range| {
                let start = range.start.max(span.broadcast);
                let end = range.end.min(span.broadcast + span.length);
                (end > start).then_some(Range {
                    start: span.at + start - span.broadcast,
                    end: span.at + end - span.broadcast,
                })
            })
        })
        .collect();
    own.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut joined: Vec<Range> = Vec::with_capacity(own.len());
    for range in own {
        match joined.last_mut() {
            Some(last) if range.start - last.end < JOIN => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

/// The part of `map` that falls in the source's own `start..end`, from the excerpt's time 0.
pub(crate) fn slice(map: &[Span], start: f64, end: Option<f64>) -> Vec<Span> {
    map.iter()
        .filter_map(|span| {
            let from = span.at.max(start);
            let to = end.map_or(span.at + span.length, |end| {
                (span.at + span.length).min(end)
            });
            (to > from).then(|| Span {
                at: round(from - start),
                broadcast: round(span.broadcast + from - span.at),
                length: round(to - from),
                estimated: span.estimated,
            })
        })
        .collect()
}

fn round(seconds: f64) -> f64 {
    (seconds * 1000.0).round() / 1000.0
}

impl Comparator {
    /// Where to cut `range` of `source`, whose media is `kind`, keeping only its sound when
    /// `sound` says.
    pub(crate) fn cut_for(
        &self,
        source: &Path,
        kind: MediaKind,
        sound: bool,
        range: Range,
    ) -> Result<Cut, String> {
        if kind == MediaKind::Audio {
            return Ok(Cut {
                start: self.landing(source, range.start.max(0.0))?,
                end: Some(range.end),
            });
        }
        let keyframes = self.keyframes(source, range)?;
        let start = (keyframes.iter())
            .rev()
            .find(|&&at| at <= range.start)
            .copied()
            .unwrap_or(0.0);
        // A seek lands on the video's keyframe even when only the sound is copied.
        let end = if sound {
            Some(range.end)
        } else {
            keyframes.iter().find(|&&at| at >= range.end).copied()
        };
        Ok(Cut { start, end })
    }

    /// Where a seek to `at` in `source`'s audio lands. A stream copy keeps the sound from there,
    /// which can be seconds before `at`.
    fn landing(&self, source: &Path, at: f64) -> Result<f64, String> {
        if at <= 0.0 {
            return Ok(0.0);
        }
        let times = self.packets(source, "a:0", &format!("{at:.3}%+1"))?;
        Ok(times
            .iter()
            .map(|(time, _)| *time)
            .min_by(f64::total_cmp)
            .unwrap_or(at)
            .min(at)
            .max(0.0))
    }

    /// Video keyframe times near `range`, ascending.
    fn keyframes(&self, source: &Path, range: Range) -> Result<Vec<f64>, String> {
        let from = (range.start - KEYFRAME_SEARCH).max(0.0);
        let to = range.end + KEYFRAME_SEARCH;
        let mut keyframes: Vec<f64> =
            (self.packets(source, "v:0", &format!("{from:.3}%{to:.3}"))?)
                .into_iter()
                .filter_map(|(time, key)| key.then_some(time))
                .collect();
        keyframes.sort_by(f64::total_cmp);
        Ok(keyframes)
    }

    /// The time of each packet of `stream` that ffprobe reads in `interval`, and whether it is
    /// a keyframe.
    fn packets(
        &self,
        source: &Path,
        stream: &str,
        interval: &str,
    ) -> Result<Vec<(f64, bool)>, String> {
        let mut probe = command(&self.ffprobe);
        probe
            .args(["-v", "error", "-select_streams", stream])
            .args(["-show_entries", "packet=pts_time,flags", "-of", "csv=p=0"])
            .args(["-read_intervals", interval])
            .arg(source)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = Process::output(probe).map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let (time, flags) = line.split_once(',')?;
                Some((time.trim().parse().ok()?, flags.contains('K')))
            })
            .collect())
    }

    /// The shorter side of `source`'s video in pixels. `None` when it holds sound alone.
    pub(crate) fn height(&self, source: &Path) -> Result<Option<u32>, String> {
        let mut probe = command(&self.ffprobe);
        probe
            .args(["-v", "error", "-select_streams", "v:0"])
            .args(["-show_entries", "stream=width,height", "-of", "csv=p=0"])
            .arg(source)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = Process::output(probe).map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty()) else {
            return Ok(None);
        };
        let sides: Option<Vec<u32>> = (line.split(',').take(2))
            .map(|side| side.trim().parse().ok())
            .collect();
        match sides.as_deref() {
            Some(&[width, height]) => Ok(Some(width.min(height))),
            _ => Err(format!("ffprobe gave no size: {line}")),
        }
    }

    /// Copies `cut` of `source` to `target` without re-encoding, only its sound when `kind` is
    /// audio.
    pub(crate) fn excerpt(
        &self,
        source: &Path,
        cut: &Cut,
        kind: MediaKind,
        target: &Path,
    ) -> Result<(), String> {
        let mut copy = command(&self.ffmpeg);
        copy.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
        if cut.start > 0.0 {
            // Just past the keyframe or landing, so rounding never seeks to the one before it.
            copy.args(["-ss", &format!("{:.3}", cut.start + 0.001)]);
        }
        copy.arg("-i").arg(source);
        if let Some(end) = cut.end {
            copy.args(["-t", &format!("{:.3}", end - cut.start)]);
        }
        if kind == MediaKind::Audio {
            copy.args(["-map", "0:a"]);
        } else {
            copy.args(["-map", "0:v?", "-map", "0:a?"]);
        }
        copy.args(["-c", "copy"])
            .args(["-avoid_negative_ts", "make_zero", "-f", "matroska", "-y"])
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let output = Process::output(copy).map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
        }
    }
}
