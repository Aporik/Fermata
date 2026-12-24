//! Whether the in-app player can seek a media file exactly, and the stream copy that makes it so.
//!
//! The WebView's `<video>` seeks to the wrong place in a file whose first timestamp is not 0, in
//! a fragmented MP4, and in a Matroska file shorter than its header says. [`check`] finds these,
//! and [`remux`] copies the streams into a new Matroska file that starts at 0, which fixes all
//! three. Imports and finalized recordings always make such a copy. A save checks the file that
//! yt-dlp left, and copies it only when it needs to.

use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;

use crate::process::{Process, command};

/// The furthest the first audio or video timestamp may be from 0, in seconds.
const TOLERANCE: f64 = 0.1;
/// MP4 boxes read before a file counts as not fragmented, so a broken file cannot keep it busy.
const MOST_BOXES: usize = 4096;

/// Why the in-app player would seek a file to the wrong place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Defect {
    /// The first audio or video timestamp, in seconds.
    Offset(f64),
    /// A fragmented MP4.
    Fragmented,
    /// A Matroska file shorter than its header says, or one whose writer never finished it.
    Truncated,
}

/// What a file's timestamps need. `Err` when the file or ffprobe's report of it cannot be read.
pub(crate) fn check(ffprobe: &Path, file: &Path) -> io::Result<Option<Defect>> {
    if let Some(defect) = container(file)? {
        return Ok(Some(defect));
    }
    Ok(first_timestamp(ffprobe, file)?.and_then(offset))
}

/// What the container alone shows is wrong with a file, without ffprobe.
pub fn container(file: &Path) -> io::Result<Option<Defect>> {
    let mut reader = BufReader::new(File::open(file)?);
    let length = reader.get_ref().metadata()?.len();
    let mut magic = [0; 8];
    let read = read_up_to(&mut reader, &mut magic)?;
    Ok(match &magic[..read] {
        [0x1A, 0x45, 0xDF, 0xA3, ..] => {
            (!matroska_complete(&mut reader, length)?).then_some(Defect::Truncated)
        }
        [_, _, _, _, b'f', b't', b'y', b'p'] => {
            mp4_fragmented(&mut reader, length)?.then_some(Defect::Fragmented)
        }
        _ => None,
    })
}

/// What a first audio or video timestamp of `seconds` shows is wrong with a file.
pub(crate) fn offset(seconds: f64) -> Option<Defect> {
    (seconds.abs() > TOLERANCE).then_some(Defect::Offset(seconds))
}

/// Copies every stream of `source` into a new Matroska file at `target`. Without `-copyts`,
/// ffmpeg moves the earliest timestamp to 0.
pub(crate) fn remux(ffmpeg: &Path, source: &Path, target: &Path) -> Result<(), String> {
    let mut copy = command(ffmpeg);
    copy.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-n"])
        .arg("-i")
        .arg(source)
        .args([
            "-map",
            "0",
            "-ignore_unknown",
            "-c",
            "copy",
            "-f",
            "matroska",
        ])
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let output = Process::output(copy).map_err(|error| format!("ffmpeg: {error}"))?;
    let errors = String::from_utf8_lossy(&output.stderr);
    // ffmpeg exits cleanly after a read error, with what it read until then.
    let broken = errors
        .lines()
        .find(|line| line.contains("Error during demuxing") || line.contains("I/O error"));
    match (output.status.success(), broken) {
        (true, None) => Ok(()),
        (_, Some(line)) => Err(format!("ffmpeg could not read the whole file: {line}")),
        (false, None) => Err(format!(
            "ffmpeg could not copy the streams: {}",
            errors.lines().last().unwrap_or("no message")
        )),
    }
}

fn read_up_to(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Whether the Segment after the EBML header ends inside the file. Its size is unknown only
/// while a writer streams it.
fn matroska_complete(reader: &mut (impl Read + Seek), length: u64) -> io::Result<bool> {
    reader.seek(SeekFrom::Start(4))?;
    let Some(header) = vint(reader)?.flatten() else {
        return Ok(false);
    };
    let Some(segment) = reader.stream_position()?.checked_add(header) else {
        return Ok(false);
    };
    reader.seek(SeekFrom::Start(segment))?;
    let mut id = [0; 4];
    if read_up_to(reader, &mut id)? < 4 {
        return Ok(false);
    }
    // Some other EBML document, which this cannot judge.
    if id != [0x18, 0x53, 0x80, 0x67] {
        return Ok(true);
    }
    let Some(size) = vint(reader)? else {
        return Ok(false);
    };
    let start = reader.stream_position()?;
    Ok(size.is_some_and(|size| start.saturating_add(size) <= length))
}

/// An EBML variable-size integer. `None` at the end of the file or for an invalid one, and
/// `Some(None)` for the reserved value that means an unknown size.
fn vint(reader: &mut impl Read) -> io::Result<Option<Option<u64>>> {
    let mut first = [0; 1];
    if read_up_to(reader, &mut first)? < 1 || first[0] == 0 {
        return Ok(None);
    }
    let extra = first[0].leading_zeros() as usize;
    let mut rest = [0; 7];
    if read_up_to(reader, &mut rest[..extra])? < extra {
        return Ok(None);
    }
    let marker = 0x80 >> extra;
    let mut value = u64::from(first[0] & (marker - 1));
    let mut unknown = value == u64::from(marker - 1);
    for byte in &rest[..extra] {
        value = (value << 8) | u64::from(*byte);
        unknown &= *byte == 0xFF;
    }
    Ok(Some((!unknown).then_some(value)))
}

/// Whether an MP4 holds a `moof` box at its top level, or a `moov` with `mvex` inside.
fn mp4_fragmented(reader: &mut (impl Read + Seek), length: u64) -> io::Result<bool> {
    let mut at = 0;
    for _ in 0..MOST_BOXES {
        let Some((kind, start, end)) = mp4_box(reader, at, length)? else {
            return Ok(false);
        };
        match &kind {
            b"moof" => return Ok(true),
            b"moov" => {
                let mut child = start;
                while let Some((kind, _, next)) = mp4_box(reader, child, end)? {
                    if &kind == b"mvex" {
                        return Ok(true);
                    }
                    child = next;
                }
            }
            _ => {}
        }
        at = end;
    }
    Ok(false)
}

/// The type of the box at `at`, where its content starts, and where it ends. `None` past `limit`
/// or for a box that does not fit.
fn mp4_box(
    reader: &mut (impl Read + Seek),
    at: u64,
    limit: u64,
) -> io::Result<Option<([u8; 4], u64, u64)>> {
    if at.saturating_add(8) > limit {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(at))?;
    let mut header = [0; 8];
    if read_up_to(reader, &mut header)? < 8 {
        return Ok(None);
    }
    let kind = [header[4], header[5], header[6], header[7]];
    let (size, start) = match u32::from_be_bytes([header[0], header[1], header[2], header[3]]) {
        0 => (limit - at, at + 8),
        1 => {
            let mut large = [0; 8];
            if read_up_to(reader, &mut large)? < 8 {
                return Ok(None);
            }
            (u64::from_be_bytes(large), at + 16)
        }
        size => (u64::from(size), at + 8),
    };
    let end = at.saturating_add(size);
    Ok((end >= start && end <= limit).then_some((kind, start, end)))
}

#[derive(Deserialize)]
struct Report {
    #[serde(default)]
    streams: Vec<ReportedStream>,
}

#[derive(Deserialize)]
struct ReportedStream {
    codec_type: Option<String>,
    start_time: Option<String>,
}

/// The earliest start of an audio or video stream, in seconds. `None` when no stream says.
fn first_timestamp(ffprobe: &Path, file: &Path) -> io::Result<Option<f64>> {
    let mut probe = command(ffprobe);
    probe
        .args(["-v", "error", "-of", "json"])
        .args(["-show_entries", "stream=codec_type,start_time"])
        .arg("-i")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = Process::output(probe)?;
    if !output.status.success() {
        return Err(io::Error::other("ffprobe could not read the file"));
    }
    let report: Report = serde_json::from_slice(&output.stdout).map_err(io::Error::other)?;
    let streams = report.streams.iter();
    Ok(earliest(streams.map(|stream| {
        (stream.codec_type.as_deref(), stream.start_time.as_deref())
    })))
}

/// The earliest start among the audio and video streams, from ffprobe's `codec_type` and
/// `start_time` of each stream.
pub(crate) fn earliest<'a>(
    streams: impl Iterator<Item = (Option<&'a str>, Option<&'a str>)>,
) -> Option<f64> {
    streams
        .filter(|(kind, _)| matches!(kind, Some("audio" | "video")))
        .filter_map(|(_, start)| start?.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite())
        .reduce(f64::min)
}

#[cfg(test)]
mod tests;
