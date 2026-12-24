//! The ffmpeg boundary. Everything here starts a process or parses its output.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;

use super::ImportError;
use crate::MediaKind;
use crate::loudness::Loudness;
use crate::process::{Process, bundled, command};
use crate::timestamps;

/// The ffmpeg programs that every import runs.
#[derive(Clone, Debug)]
pub struct MediaTool {
    pub(crate) ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl MediaTool {
    /// Finds the bundled `ffmpeg` and `ffprobe` in `folder`. Never looks in `PATH`.
    pub fn in_folder(folder: &Path) -> Result<Self, ImportError> {
        let locate = |name| bundled(folder, name).ok_or(ImportError::MissingTool(name));
        Ok(Self {
            ffmpeg: locate("ffmpeg")?,
            ffprobe: locate("ffprobe")?,
        })
    }

    /// Reads the streams of `source`. A file without audio or video is unsupported.
    pub fn probe(&self, source: &Path) -> Result<Probe, ImportError> {
        let mut probe = command(&self.ffprobe);
        probe
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_streams",
                "-show_format",
            ])
            .arg("-i")
            .arg(source)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = Process::output(probe).map_err(|error| spawn_error("ffprobe", error))?;
        let unsupported = || ImportError::Unsupported(source.to_owned());
        if !output.status.success() {
            return Err(unsupported());
        }
        let raw: RawProbe = serde_json::from_slice(&output.stdout).map_err(|_| unsupported())?;
        Probe::new(raw).ok_or_else(unsupported)
    }

    /// What the player and the jobs ask of `file`, from one run of ffprobe. `None` when the file
    /// could not be read this time or has no audio or video.
    pub fn facts(&self, file: &Path) -> Option<Facts> {
        let container = timestamps::container(file).ok()?;
        let probe = self.probe(file).ok()?;
        let defect = container.or_else(|| probe.start.and_then(timestamps::offset));
        Some(Facts {
            seekable: defect.is_none(),
            length: probe.duration.map(|length| length.as_secs_f64()),
            sound: (probe.streams.iter()).any(|stream| stream.kind == StreamKind::Audio),
        })
    }

    /// The integrated loudness of the first audio stream of `file`, which `facts` describe. A
    /// file that cannot be read now is an error, so a later play asks again.
    pub fn loudness(&self, file: &Path, facts: Facts) -> io::Result<Loudness> {
        if !facts.sound {
            return Ok(Loudness::Silent);
        }
        crate::loudness::measure(&self.ffmpeg, file)
    }

    /// Starts copying `source` into a new Matroska file, and each attached picture into its own
    /// file. Every output is a stream copy.
    pub(super) fn remux(
        &self,
        source: &Path,
        probe: &Probe,
        target: &Path,
        pictures: &[(&Stream, &Path)],
    ) -> Result<Remux, ImportError> {
        let mut command = command(&self.ffmpeg);
        command
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostats",
                "-n",
            ])
            .args(["-progress", "pipe:1", "-stats_period", "0.25"])
            .arg("-i")
            .arg(source);
        for stream in probe.copied() {
            command.arg("-map").arg(format!("0:{}", stream.index));
        }
        command.args(["-c", "copy", "-f", "matroska"]).arg(target);
        for (stream, path) in pictures {
            command
                .arg("-map")
                .arg(format!("0:{}", stream.index))
                .args([
                    "-c",
                    "copy",
                    "-frames:v",
                    "1",
                    "-update",
                    "1",
                    "-f",
                    "image2",
                ])
                .arg(path);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut process = Process::spawn(command).map_err(|error| spawn_error("ffmpeg", error))?;
        let positions = read_positions(process.stdout().expect("stdout is piped"));
        let mut stderr = process.stderr().expect("stderr is piped");
        let errors = thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        });
        Ok(Remux {
            process,
            positions,
            errors: Some(errors),
        })
    }

    /// The text of a WebVTT or SubRip stream, copied without conversion.
    pub(super) fn subtitle_text(
        &self,
        source: &Path,
        stream: &Stream,
    ) -> Result<String, ImportError> {
        let format = match stream.codec.as_deref() {
            Some("webvtt") => "webvtt",
            _ => "srt",
        };
        let mut copy = command(&self.ffmpeg);
        copy.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(source)
            .args([
                "-map",
                &format!("0:{}", stream.index),
                "-c",
                "copy",
                "-f",
                format,
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = Process::output(copy).map_err(|error| spawn_error("ffmpeg", error))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            let errors = String::from_utf8_lossy(&output.stderr);
            Err(ImportError::Remux(errors.trim().to_owned()))
        }
    }

    /// One JPEG frame of the first video stream of `source`, 640 pixels wide, from 5 seconds in
    /// or, in a shorter video, its first frame. `None` for a file without video.
    pub fn still(&self, source: &Path) -> Option<Vec<u8>> {
        ["5", "0"]
            .into_iter()
            .find_map(|seek| self.jpeg(source, &["-ss", seek], "scale=640:-2"))
    }

    /// A JPEG that stands for the `length` seconds of `source` from `start`, 640 pixels wide: the
    /// most usual frame of 2 seconds a little in, so that neither a cut nor a fade stands for it.
    /// Its first frame where that finds none. `None` for a file without video.
    pub fn clip_still(&self, source: &Path, start: f64, length: f64) -> Option<Vec<u8>> {
        let lead = (length * 0.1).min(1.0);
        let from = format!("{:.3}", start + lead);
        let look = format!("{:.3}", (length - lead).clamp(0.1, 2.0));
        self.jpeg(
            source,
            &["-ss", &from, "-t", &look],
            "fps=4,thumbnail=8,scale=640:-2",
        )
        .or_else(|| self.jpeg(source, &["-ss", &format!("{start:.3}")], "scale=640:-2"))
    }

    /// The picture file `source` as a JPEG at most `height` pixels tall.
    pub fn small(&self, source: &Path, height: u32) -> Option<Vec<u8>> {
        self.jpeg(source, &[], &format!("scale=-2:'min({height},ih)'"))
    }

    /// The first frame that `filter` gives of the first video stream of `source`, which `input`
    /// says where to read.
    fn jpeg(&self, source: &Path, input: &[&str], filter: &str) -> Option<Vec<u8>> {
        let mut jpeg = command(&self.ffmpeg);
        jpeg.args(["-nostdin", "-hide_banner", "-loglevel", "error"])
            .args(input)
            .arg("-i")
            .arg(source)
            .args(["-map", "0:v:0", "-frames:v", "1", "-vf", filter])
            .args(["-c:v", "mjpeg", "-q:v", "3", "-f", "image2pipe", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let output = Process::output(jpeg).ok()?;
        (output.status.success() && !output.stdout.is_empty()).then_some(output.stdout)
    }
}

/// Subtitle codecs that Matroska holds as they are. Others, such as MP4's `mov_text`, stay in the
/// source.
const MATROSKA_SUBTITLES: [&str; 8] = [
    "subrip",
    "ass",
    "ssa",
    "webvtt",
    "text",
    "dvd_subtitle",
    "hdmv_pgs_subtitle",
    "dvb_subtitle",
];

/// Attached picture codecs and the extension of the file that holds one packet as it is.
const PICTURES: [(&str, &str); 5] = [
    ("mjpeg", "jpg"),
    ("png", "png"),
    ("webp", "webp"),
    ("bmp", "bmp"),
    ("gif", "gif"),
];

/// What the player and the jobs ask of a saved file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Facts {
    /// The in-app player can seek the file exactly, as [`crate::timestamps`] checks.
    pub seekable: bool,
    /// Seconds, when the container says.
    pub length: Option<f64>,
    /// The file has an audio stream.
    pub sound: bool,
}

/// What ffprobe found in a supported file.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub kind: MediaKind,
    pub streams: Vec<Stream>,
    pub duration: Option<Duration>,
    /// The earliest start of an audio or video stream, in seconds.
    pub start: Option<f64>,
    /// Container tags, then the tags of each stream, with lowercase keys.
    pub tags: Vec<(String, String)>,
}

impl Probe {
    fn new(raw: RawProbe) -> Option<Self> {
        let format = raw.format.unwrap_or_default();
        let mut tags = lowercase(format.tags);
        for stream in &raw.streams {
            tags.extend(lowercase(stream.tags.clone()));
        }
        let start = timestamps::earliest(
            (raw.streams.iter())
                .map(|stream| (stream.codec_type.as_deref(), stream.start_time.as_deref())),
        );
        let streams: Vec<Stream> = raw.streams.into_iter().map(Stream::from).collect();
        let has = |kind| streams.iter().any(|stream| stream.kind == kind);
        let kind = if has(StreamKind::Video) {
            MediaKind::Video
        } else if has(StreamKind::Audio) {
            MediaKind::Audio
        } else {
            return None;
        };
        let duration = format
            .duration
            .and_then(|seconds| seconds.parse::<f64>().ok())
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
        Some(Self {
            kind,
            streams,
            duration,
            start,
            tags,
        })
    }

    /// The streams that the Matroska copy keeps: video, audio, attachments, and the subtitles that
    /// Matroska holds. Attached pictures become files instead. Data streams stay behind.
    pub fn copied(&self) -> impl Iterator<Item = &Stream> {
        self.streams.iter().filter(|stream| match stream.kind {
            StreamKind::Video | StreamKind::Audio | StreamKind::Attachment => true,
            StreamKind::Subtitle => stream
                .codec
                .as_deref()
                .is_some_and(|codec| MATROSKA_SUBTITLES.contains(&codec)),
            StreamKind::Picture | StreamKind::Other => false,
        })
    }

    /// Attached pictures that can be saved as image files, with the extension of each.
    pub fn pictures(&self) -> impl Iterator<Item = (&Stream, &'static str)> {
        self.streams
            .iter()
            .filter(|stream| stream.kind == StreamKind::Picture)
            .filter_map(|stream| {
                let codec = stream.codec.as_deref()?;
                let (_, extension) = PICTURES.iter().find(|(name, _)| *name == codec)?;
                Some((stream, *extension))
            })
    }

    /// The first value of a tag, in the container or any stream.
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|(name, value)| name == key && !value.trim().is_empty())
            .map(|(_, value)| value.as_str())
    }
}

fn lowercase(tags: BTreeMap<String, String>) -> Vec<(String, String)> {
    tags.into_iter()
        .map(|(key, value)| (key.to_lowercase(), value))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// Position in the source file.
    pub index: u32,
    pub kind: StreamKind,
    pub codec: Option<String>,
    /// Pixels of a video stream.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Frames per second of a video stream, as `<numerator>/<denominator>`.
    pub rate: Option<String>,
    pub profile: Option<String>,
    /// Pixel layout of a video stream, such as `yuv420p`.
    pub pixels: Option<String>,
    /// Samples per second of an audio stream.
    pub sample_rate: Option<String>,
    pub channels: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Video,
    Audio,
    /// A still image attached to the file, such as cover art.
    Picture,
    Subtitle,
    /// A file inside a Matroska container, such as a font.
    Attachment,
    Other,
}

impl From<RawStream> for Stream {
    fn from(raw: RawStream) -> Self {
        let kind = match raw.codec_type.as_deref() {
            Some("video") if raw.disposition.attached_pic != 0 => StreamKind::Picture,
            Some("video") => StreamKind::Video,
            Some("audio") => StreamKind::Audio,
            Some("subtitle") => StreamKind::Subtitle,
            Some("attachment") => StreamKind::Attachment,
            _ => StreamKind::Other,
        };
        Self {
            index: raw.index,
            kind,
            codec: raw.codec_name,
            width: raw.width,
            height: raw.height,
            rate: raw.avg_frame_rate.filter(|rate| rate != "0/0"),
            profile: raw.profile,
            pixels: raw.pix_fmt,
            sample_rate: raw.sample_rate,
            channels: raw.channels,
        }
    }
}

#[derive(Deserialize)]
struct RawProbe {
    #[serde(default)]
    streams: Vec<RawStream>,
    format: Option<RawFormat>,
}

#[derive(Deserialize)]
struct RawStream {
    index: u32,
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    profile: Option<String>,
    pix_fmt: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u32>,
    start_time: Option<String>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
struct Disposition {
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Default, Deserialize)]
struct RawFormat {
    duration: Option<String>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

/// A running ffmpeg copy. Dropping it stops ffmpeg.
pub(super) struct Remux {
    process: Process,
    positions: Receiver<Duration>,
    errors: Option<JoinHandle<String>>,
}

pub(super) enum Event {
    Position(Duration),
    Idle,
    Ended,
}

impl Remux {
    pub(super) fn next(&self, wait: Duration) -> Event {
        match self.positions.recv_timeout(wait) {
            Ok(position) => Event::Position(position),
            Err(RecvTimeoutError::Timeout) => Event::Idle,
            Err(RecvTimeoutError::Disconnected) => Event::Ended,
        }
    }

    /// Waits for ffmpeg to exit and reports its error output when it fails.
    pub(super) fn finish(mut self) -> Result<(), ImportError> {
        let status = self
            .process
            .wait()
            .map_err(|error| ImportError::Remux(error.to_string()))?;
        let errors = self
            .errors
            .take()
            .and_then(|errors| errors.join().ok())
            .unwrap_or_default();
        if status.success() {
            Ok(())
        } else {
            Err(ImportError::Remux(format!("{status}: {}", errors.trim())))
        }
    }
}

/// Parses `-progress` output, which reports the copied position as `out_time_us`.
fn read_positions(stdout: ChildStdout) -> Receiver<Duration> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let position = line
                .strip_prefix("out_time_us=")
                .and_then(|micros| micros.parse::<u64>().ok());
            if let Some(micros) = position
                && send.send(Duration::from_micros(micros)).is_err()
            {
                break;
            }
        }
    });
    receive
}

fn spawn_error(name: &'static str, error: io::Error) -> ImportError {
    if error.kind() == ErrorKind::NotFound {
        ImportError::MissingTool(name)
    } else {
        ImportError::Remux(format!("{name}: {error}"))
    }
}
