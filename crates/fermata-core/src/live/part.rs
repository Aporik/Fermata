//! The parts of a recording in its item folder.
//!
//! ```text
//! recording/001.json   what the part is: its video, playlist index, and broadcast clock
//! recording/001.<ext>  MPEG-TS as it arrives, whatever extension yt-dlp gives it
//! ```
//!
//! The record is written before the program starts, and replaced atomically as the part learns
//! more, so a kill leaves both readable. A part leaves the folder only once its version is saved.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::assume;
use crate::archive::VersionId;

/// The folder of an item's parts.
pub const FOLDER: &str = "recording";
const RECORD: &str = "json";

/// What a part is. Each field that the part learns later is absent until then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub video: String,
    /// The playlist index it started from: from the start when positive, from the end when
    /// negative.
    pub index: i64,
    pub began: Option<Timestamp>,
    /// The stream's actual start, from the probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_start: Option<Timestamp>,
    /// Seconds per segment, from the probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment: Option<f64>,
    /// The media sequence of its first segment, the earlier one when video and audio come from
    /// playlists of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_sequence: Option<u64>,
    /// ffmpeg's `start:` of the stream, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// Seconds of media written, as ffmpeg last reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received: Option<f64>,
    /// The version that finalizing it saves, once one was staged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<VersionId>,
}

impl Record {
    /// Where the part starts on the broadcast clock.
    pub fn broadcast_at(&self) -> Option<f64> {
        self.began.and_then(|began| {
            assume::broadcast_at(
                self.first_sequence,
                self.segment,
                self.start,
                began,
                self.stream_start,
            )
        })
    }

    /// Its place on the broadcast clock comes from the wall clock, without a media sequence or
    /// ffmpeg's `start:`.
    pub fn wall_clock(&self) -> bool {
        assume::measured_at(self.first_sequence, self.segment, self.start).is_none()
    }
}

/// One part on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub number: u32,
    pub record: Record,
    /// The media file, when one exists.
    pub media: Option<PathBuf>,
    pub size: u64,
}

/// The stem of part `number`'s files.
pub(super) fn stem(number: u32) -> String {
    format!("{number:03}")
}

pub(super) fn record_path(folder: &Path, number: u32) -> PathBuf {
    folder.join(format!("{}.{RECORD}", stem(number)))
}

/// Replaces part `number`'s record atomically.
pub(super) fn write(folder: &Path, number: u32, record: &Record) -> io::Result<()> {
    let path = record_path(folder, number);
    let temporary = path.with_extension("json.tmp");
    let mut file = File::create(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(record).map_err(io::Error::other)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, &path)
}

/// Every part in `folder`, by number. A part whose record cannot be read keeps its media, and
/// counts with an empty record.
pub fn list(folder: &Path) -> io::Result<Vec<Part>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut parts: Vec<Part> = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((number, is_record)) = file(&name) else {
            continue;
        };
        let at = match parts.iter().position(|part| part.number == number) {
            Some(at) => at,
            None => {
                parts.push(Part {
                    number,
                    record: Record::default(),
                    media: None,
                    size: 0,
                });
                parts.len() - 1
            }
        };
        let path = entry.path();
        if is_record {
            if let Some(record) = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            {
                parts[at].record = record;
            }
        } else {
            // A file a program holds open can show 0 through its directory entry.
            parts[at].size = fs::metadata(&path)?.len();
            parts[at].media = Some(path);
        }
    }
    parts.sort_by_key(|part| part.number);
    Ok(parts)
}

/// When the earliest part in `folder` began, which is when its recording started, even after a
/// relaunch resumed it. `None` without a part that knows.
pub fn began(folder: &Path) -> Option<Timestamp> {
    let parts = list(folder).ok()?;
    parts.iter().filter_map(|part| part.record.began).min()
}

/// The broadcast's zero that the newest part which knows one was placed by. A resumed recording
/// goes on with it, so its parts share one clock.
pub fn stream_start(folder: &Path) -> Option<Timestamp> {
    let parts = list(folder).ok()?;
    (parts.iter().rev()).find_map(|part| part.record.stream_start)
}

/// Which part a file of the folder belongs to, and whether it is the part's record. `None` for
/// a temporary file or anything else.
fn file(name: &str) -> Option<(u32, bool)> {
    let (stem, extension) = name.split_once('.')?;
    let number = stem.parse().ok().filter(|_| stem.len() >= 3)?;
    (!extension.ends_with("tmp")).then_some((number, extension == RECORD))
}

/// Part `number`'s media file, whatever extension the program gave it.
pub(super) fn media(folder: &Path, number: u32) -> Option<PathBuf> {
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .find(|entry| file(&entry.file_name().to_string_lossy()) == Some((number, false)))
        .map(|entry| entry.path())
}

/// Bytes of part `number`'s media, read by path, since a directory entry can show 0 for a file
/// that a program holds open.
pub(super) fn size(folder: &Path, number: u32) -> u64 {
    media(folder, number)
        .and_then(|path| fs::metadata(path).ok())
        .map_or(0, |metadata| metadata.len())
}

/// Deletes part `number`'s files. The record goes last, so an interruption leaves the part listed.
pub(super) fn remove(folder: &Path, number: u32) -> io::Result<()> {
    if let Some(media) = media(folder, number) {
        remove_file(&media)?;
    }
    remove_file(&record_path(folder, number))?;
    // The folder goes once it is empty, and stays when anything else is in it.
    let _ = fs::remove_dir(folder);
    Ok(())
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// What a line of ffmpeg's output tells about the part it receives.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Line {
    /// A segment or playlist opened, and the segment's media sequence when it is one.
    Opened(Option<u64>),
    /// The input's first timestamp, in seconds.
    Start(f64),
    /// Seconds of media written so far.
    Time(f64),
}

impl Line {
    pub(super) fn parse(line: &str) -> Option<Self> {
        if let Some(at) = line.find("Opening '") {
            let rest = &line[at + 9..];
            let url = rest.split('\'').next()?;
            return Some(Self::Opened(assume::sequence(url)));
        }
        if line.trim_start().starts_with("Duration:")
            && let Some(at) = line.find("start: ")
        {
            let value = line[at + 7..].split(',').next()?.trim();
            return value.parse().ok().map(Self::Start);
        }
        if let Some(at) = line.find("time=") {
            return clock(line[at + 5..].split_whitespace().next()?).map(Self::Time);
        }
        None
    }
}

/// `HH:MM:SS.cc` in seconds.
fn clock(text: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for field in text.split(':') {
        seconds = seconds * 60.0 + field.parse::<f64>().ok()?;
    }
    (seconds.is_finite() && seconds >= 0.0).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_lines_give_the_sequence_start_and_progress() {
        assert_eq!(
            Line::parse("[hls @ 000001] Opening 'http://127.0.0.1:1/live/seg-0007.ts' for reading"),
            Some(Line::Opened(Some(7)))
        );
        assert_eq!(
            Line::parse("[hls @ 000001] Opening 'http://127.0.0.1:1/live.m3u8' for reading"),
            Some(Line::Opened(None))
        );
        assert_eq!(
            Line::parse("  Duration: N/A, start: 723.900000, bitrate: N/A"),
            Some(Line::Start(723.9))
        );
        assert_eq!(
            Line::parse("size=    1024KiB time=00:01:02.50 bitrate= 134.2kbits/s speed=1x"),
            Some(Line::Time(62.5))
        );
        assert_eq!(Line::parse("Press [q] to stop"), None);
    }

    #[test]
    fn parts_list_by_number_and_keep_media_without_a_record() {
        let folder = tempfile::tempdir().unwrap();
        let record = Record {
            video: "v".into(),
            index: 0,
            began: Some(Timestamp::from_second(0).unwrap()),
            first_sequence: Some(3),
            segment: Some(2.0),
            ..Record::default()
        };
        write(folder.path(), 2, &record).unwrap();
        fs::write(folder.path().join("002.mp4"), b"ts").unwrap();
        fs::write(folder.path().join("001.ts"), b"orphan").unwrap();
        fs::write(folder.path().join("notes.txt"), b"x").unwrap();
        let parts = list(folder.path()).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].number, 1);
        assert_eq!(parts[0].size, 6);
        assert_eq!(parts[1].record, record);
        assert_eq!(parts[1].record.broadcast_at(), Some(6.0));
        assert_eq!(began(folder.path()), Timestamp::from_second(0).ok());
        remove(folder.path(), parts[1].number).unwrap();
        assert_eq!(list(folder.path()).unwrap().len(), 1);
    }
}
