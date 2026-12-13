//! The ffmpeg boundary. Everything here starts a process or parses its output.

use std::env;
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;

use super::ImportError;
use crate::MediaKind;

/// The ffmpeg programs that every import runs.
#[derive(Clone, Debug)]
pub struct MediaTool {
    pub(super) ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl MediaTool {
    /// Finds `ffmpeg` and `ffprobe` in the folders of `PATH`.
    pub fn from_env() -> Result<Self, ImportError> {
        Self::find(&env::var_os("PATH").unwrap_or_default())
    }

    /// Finds both programs in a list of folders written like `PATH`.
    pub fn find(folders: &OsStr) -> Result<Self, ImportError> {
        let locate = |name: &'static str| {
            let file = format!("{name}{}", env::consts::EXE_SUFFIX);
            env::split_paths(folders)
                .filter(|folder| folder.is_absolute())
                .map(|folder| folder.join(&file))
                .find(|path| path.is_file())
                .ok_or(ImportError::MissingTool(name))
        };
        Ok(Self {
            ffmpeg: locate("ffmpeg")?,
            ffprobe: locate("ffprobe")?,
        })
    }

    /// Reads the streams of `source`. A file without audio or video is unsupported.
    pub fn probe(&self, source: &Path) -> Result<Probe, ImportError> {
        let output = command(&self.ffprobe)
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
            .output()
            .map_err(|error| spawn_error("ffprobe", error))?;
        let unsupported = || ImportError::Unsupported(source.to_owned());
        if !output.status.success() {
            return Err(unsupported());
        }
        let raw: RawProbe = serde_json::from_slice(&output.stdout).map_err(|_| unsupported())?;
        Probe::new(raw).ok_or_else(unsupported)
    }

    /// Starts copying the audio and video streams of `source` into a new Matroska file.
    pub(super) fn remux(
        &self,
        source: &Path,
        probe: &Probe,
        target: &Path,
    ) -> Result<Remux, ImportError> {
        let mut command = command(&self.ffmpeg);
        command
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-nostats"])
            .args(["-progress", "pipe:1", "-stats_period", "0.25"])
            .arg("-i")
            .arg(source);
        for stream in probe.copied() {
            command.arg("-map").arg(format!("0:{}", stream.index));
        }
        command
            .args(["-c", "copy", "-f", "matroska", "-n"])
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| spawn_error("ffmpeg", error))?;
        let positions = read_positions(child.stdout.take().expect("stdout is piped"));
        let mut stderr = child.stderr.take().expect("stderr is piped");
        let errors = thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        });
        Ok(Remux {
            child,
            positions,
            errors: Some(errors),
        })
    }
}

/// What ffprobe found in a supported file.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub kind: MediaKind,
    pub streams: Vec<Stream>,
    pub duration: Option<Duration>,
}

impl Probe {
    fn new(raw: RawProbe) -> Option<Self> {
        let streams: Vec<Stream> = raw.streams.into_iter().map(Stream::from).collect();
        let has = |kind| streams.iter().any(|stream| stream.kind == kind);
        let kind = if has(StreamKind::Video) {
            MediaKind::Video
        } else if has(StreamKind::Audio) {
            MediaKind::Audio
        } else {
            return None;
        };
        let duration = raw
            .format
            .and_then(|format| format.duration?.parse::<f64>().ok())
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
        Some(Self {
            kind,
            streams,
            duration,
        })
    }

    /// The streams that an import keeps. Cover art, subtitles, and data streams stay behind.
    pub fn copied(&self) -> impl Iterator<Item = &Stream> {
        self.streams
            .iter()
            .filter(|stream| matches!(stream.kind, StreamKind::Video | StreamKind::Audio))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// Position in the source file.
    pub index: u32,
    pub kind: StreamKind,
    pub codec: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Video,
    Audio,
    /// A still image attached to the file, such as cover art.
    Picture,
    Subtitle,
    Other,
}

impl From<RawStream> for Stream {
    fn from(raw: RawStream) -> Self {
        let kind = match raw.codec_type.as_deref() {
            Some("video") if raw.disposition.attached_pic != 0 => StreamKind::Picture,
            Some("video") => StreamKind::Video,
            Some("audio") => StreamKind::Audio,
            Some("subtitle") => StreamKind::Subtitle,
            _ => StreamKind::Other,
        };
        Self {
            index: raw.index,
            kind,
            codec: raw.codec_name,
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
    #[serde(default)]
    disposition: Disposition,
}

#[derive(Default, Deserialize)]
struct Disposition {
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Deserialize)]
struct RawFormat {
    duration: Option<String>,
}

/// A running ffmpeg copy. Dropping it stops ffmpeg.
pub(super) struct Remux {
    child: Child,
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
            .child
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

impl Drop for Remux {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn spawn_error(name: &'static str, error: io::Error) -> ImportError {
    if error.kind() == ErrorKind::NotFound {
        ImportError::MissingTool(name)
    } else {
        ImportError::Remux(format!("{name}: {error}"))
    }
}
