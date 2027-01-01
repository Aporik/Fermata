//! The yt-dlp boundary. Everything here starts a process or parses its output.

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;

use super::{DownloadError, Failure, Quality};
use crate::MediaKind;
use crate::archive::AttachmentKind;
use crate::import::sidecar;
use crate::process::{Process, bundled, command};
use crate::promotion::{Comparator, Stage};
use crate::timestamps;

/// The media file's name in the working folder, before its extension.
pub(super) const STEM: &str = "media";
/// The automatic captions' name in the working folder, before the track's key and extension.
pub(super) const AUTOMATIC: &str = "automatic";

/// How much of stderr a failure is classified from.
const KEPT_ERRORS: usize = 256 * 1024;

/// One line for every progress report: status, bytes received, total bytes, estimated total,
/// and the codecs of the file being received.
const PROGRESS: &str = "download:fermata-progress %(progress.status)s \
    %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s \
    %(info.vcodec)s %(info.acodec)s";
/// One line when yt-dlp starts and ends each step after the download, such as merging.
const POSTPROCESS: &str =
    "postprocess:fermata-postprocess %(progress.status)s %(progress.postprocessor)s";

/// One line before the first file of a video and its sound that are merged: the bytes of each,
/// estimated where YouTube tells none. HLS formats have only a bitrate, in kbit/s.
const SIZES: &str = "before_dl:fermata-sizes \
    %(requested_formats.0.filesize,requested_formats.0.filesize_approx,requested_formats.0.tbr*duration*125)s \
    %(requested_formats.1.filesize,requested_formats.1.filesize_approx,requested_formats.1.tbr*duration*125)s";

/// How long `--version` may take. The Windows build unpacks itself first.
const VERSION_TIMEOUT: Duration = Duration::from_secs(60);

/// Skips a stream that is live, scheduled, or still being processed after it ended.
const NOT_READY: &str = "live_status!=is_live & live_status!=is_upcoming & live_status!=post_live";
/// One line that yt-dlp prints before [`NOT_READY`] can skip the video.
const BROADCAST: &str = "pre_process:fermata-broadcast %(live_status)s %(media_type)s";
/// Saves only the replay YouTube serves right after a stream ends, from its first fragment, and
/// fails rather than leave a fragment out. The P17 study saved each 10-minute replay in 2 minutes.
/// yt-dlp fetches the replay's video and then its audio, one fragment at a time by default, and
/// YouTube sends each DASH connection about 1 MiB/s, so longer replays took 20 to 35 minutes. 8
/// concurrent fragments fetch each format over 8 connections.
const POST_LIVE: [&str; 6] = [
    "--match-filters",
    "live_status=post_live",
    "--live-from-start",
    "--abort-on-unavailable-fragments",
    "--concurrent-fragments",
    "8",
];

/// At most 25 comments in YouTube's own order, without replies.
const TOP_COMMENTS: &str = "comment_sort=top;max_comments=25,20,0,0";

/// What one run of yt-dlp saves.
#[derive(Clone, Copy, Debug)]
pub(super) enum Fetch<'a> {
    /// The media at `quality` and info.json. Without `hls`, formats that come over HLS are
    /// left out.
    Media {
        quality: Quality,
        hls: bool,
        /// A live item's later version. The post-live replay replaces the not-ready filter.
        live: Option<Stage>,
    },
    /// Publisher captions, an info.json that only [`Fetch::Automatic`] reads, and the thumbnail
    /// when asked for.
    Attachments {
        thumbnail: bool,
    },
    /// The automatic captions track with this yt-dlp key, from the info.json in `work`.
    Automatic(&'a str),
    /// The publisher captions with this yt-dlp key, from the info.json in `work`.
    Publisher(&'a str),
    Analysis,
    /// An info.json with the top comments.
    Comments,
}

/// What a signed-in run passes to yt-dlp.
#[derive(Clone, Copy)]
pub(super) struct SignedIn<'a> {
    pub cookies: &'a Path,
    /// The channel the account acts as, which yt-dlp otherwise reads from the page.
    pub data_sync_id: Option<&'a str>,
}

/// The bundled programs that a save runs beside yt-dlp, which each save names. yt-dlp finds
/// `ffmpeg` and `ffprobe` in `folder`.
#[derive(Clone, Debug)]
pub(super) struct Programs {
    deno: PathBuf,
    folder: PathBuf,
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    /// A script that Deno runs in place of yt-dlp.
    #[cfg(test)]
    pub(super) fake: Option<PathBuf>,
}

impl Programs {
    /// Fails with the name of the first program missing.
    pub(super) fn in_folder(folder: &Path) -> Result<Self, &'static str> {
        let locate = |name| bundled(folder, name).ok_or(name);
        let ffprobe = locate("ffprobe")?;
        let ffmpeg = locate("ffmpeg")?;
        Ok(Self {
            folder: ffmpeg
                .parent()
                .expect("a bundled file has a folder")
                .to_owned(),
            deno: locate("deno")?,
            ffmpeg,
            ffprobe,
            #[cfg(test)]
            fake: None,
        })
    }

    pub(super) fn comparator(&self) -> Comparator {
        Comparator::new(self.ffmpeg.clone(), self.ffprobe.clone())
    }

    /// Moves yt-dlp's file to `target`, or copies its streams there when the in-app player would
    /// seek it wrong. A file that ffprobe cannot read, or that ffmpeg fails to copy, moves as it
    /// is, so a save never loses what it fetched; the player checks it again when first played.
    pub(super) fn place(&self, file: &Path, target: &Path) -> Result<(), DownloadError> {
        if let Ok(Some(_)) = timestamps::check(&self.ffprobe, file) {
            if timestamps::remux(&self.ffmpeg, file, target).is_ok() {
                return Ok(());
            }
            // A partial copy may be left behind.
            let _ = fs::remove_file(target);
        }
        fs::rename(file, target).map_err(super::io_error(file))
    }

    /// Starts saving what `fetch` names from `url` into `work`. yt-dlp reads no configuration,
    /// plugins, browser cookies, or programs of its own, and writes nothing outside `work` and
    /// `temp`. It reads and rewrites the signed-in cookie file when given, and runs without
    /// cookies otherwise.
    ///
    /// yt-dlp's Windows build unpacks itself into `temp` and leaves that copy behind when it is
    /// stopped, so `temp` should be removed after it exits.
    pub(super) fn start(
        &self,
        yt_dlp: &Path,
        url: &str,
        fetch: Fetch<'_>,
        work: &Path,
        temp: &Path,
        account: Option<SignedIn<'_>>,
    ) -> Result<Running, DownloadError> {
        let mut deno = OsString::from("deno:");
        deno.push(&self.deno);
        let mut command = command(yt_dlp);
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            command = crate::process::command(&self.deno);
            command.args(["run", "--allow-all", "--quiet"]).arg(fake);
        }
        // A second `--extractor-args` for YouTube would replace the first.
        let mut youtube = Vec::new();
        match account {
            Some(account) => {
                command.arg("--cookies").arg(account.cookies);
                if let Some(id) = account.data_sync_id {
                    youtube.push(format!("data_sync_id={id}"));
                }
            }
            None => {
                command.arg("--no-cookies");
            }
        }
        if matches!(fetch, Fetch::Comments) {
            youtube.push(TOP_COMMENTS.into());
        }
        if !youtube.is_empty() {
            command
                .arg("--extractor-args")
                .arg(format!("youtube:{}", youtube.join(";")));
        }
        command
            .args([
                "--ignore-config",
                "--no-plugin-dirs",
                "--no-remote-components",
            ])
            .args(["--no-update", "--no-cache-dir"])
            .arg("--no-cookies-from-browser")
            .args(["--no-js-runtimes", "--js-runtimes"])
            .arg(deno)
            .arg("--ffmpeg-location")
            .arg(&self.folder)
            // `--print` implies `--quiet`, which would hide the match filter's message.
            .args(["--no-playlist", "--no-simulate", "--no-quiet"])
            // A caption or chat that fails is left out instead of failing the save.
            .arg("--ignore-errors")
            .args(["--newline", "--progress"])
            .args(["--progress-template", PROGRESS])
            .args(["--progress-template", POSTPROCESS]);
        match fetch {
            // Reads the info.json of an earlier run and asks YouTube for nothing but the captions.
            Fetch::Automatic(_) | Fetch::Publisher(_) => {}
            Fetch::Media {
                live: Some(Stage::PostLive),
                ..
            } => {
                command.args(POST_LIVE);
            }
            Fetch::Media { live: None, .. } => {
                command.args(["--match-filters", NOT_READY, "--print", BROADCAST]);
            }
            _ => {
                command.args(["--match-filters", NOT_READY]);
            }
        }
        match fetch {
            Fetch::Media { quality, hls, .. } => {
                let container = quality.kind().extension();
                // Video merges into Matroska. yt-dlp refuses `mka` as a merge format, and audio
                // alone needs no merge, so it is only remuxed.
                let merge: &[&str] = match quality.kind() {
                    MediaKind::Video => &["--merge-output-format", container],
                    MediaKind::Audio => &[],
                };
                command
                    .args(["--format", &quality.selector(hls)])
                    .args(merge)
                    .args(["--remux-video", container])
                    .arg("--write-info-json")
                    .args(["--print", SIZES])
                    .args(["--print", "after_move:fermata-done %(format_id)s"]);
            }
            Fetch::Analysis => {
                command.args([
                    "--format",
                    "ba",
                    "--remux-video",
                    "mka",
                    "--abort-on-unavailable-fragments",
                    "--print",
                    "after_move:fermata-done %(format_id)s",
                ]);
            }
            Fetch::Attachments { .. } => {
                command.args(["--skip-download", "--write-info-json"]);
            }
            Fetch::Comments => {
                command.args(["--skip-download", "--write-info-json", "--write-comments"]);
            }
            Fetch::Automatic(track) | Fetch::Publisher(track) => {
                let write = match fetch {
                    Fetch::Automatic(_) => "--write-auto-subs",
                    _ => "--write-subs",
                };
                command
                    .args(["--skip-download", write, "--sub-langs", track])
                    .arg("--load-info-json")
                    .arg(work.join(super::INFO));
            }
        }
        let stem = match fetch {
            Fetch::Automatic(_) => AUTOMATIC,
            _ => STEM,
        };
        command
            .arg("--paths")
            .arg(work)
            .args(["--output", &format!("{stem}.%(ext)s")]);
        if let Fetch::Media { .. } | Fetch::Attachments { thumbnail: true } = fetch {
            command.arg("--write-thumbnail");
        }
        if matches!(fetch, Fetch::Media { .. } | Fetch::Attachments { .. }) {
            // Publisher captions only. `live_chat` is Top chat, so Fermata fetches the full replay
            // itself.
            command.args(["--write-subs", "--sub-langs", "all,-live_chat"]);
        }
        if !matches!(fetch, Fetch::Analysis | Fetch::Comments) {
            command.args(["--sub-format", "srv3/best", "--sleep-subtitles", "3"]);
        }
        if !matches!(fetch, Fetch::Automatic(_) | Fetch::Publisher(_)) {
            command.arg("--").arg(url);
        }
        command
            .current_dir(work)
            .env("TEMP", temp)
            .env("TMP", temp)
            .env("TMPDIR", temp)
            .env("PYTHONIOENCODING", "utf-8")
            .env("DENO_DIR", work.join(".deno"))
            .env("DENO_NO_UPDATE_CHECK", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut process = Process::spawn(command).map_err(|error| DownloadError::Io {
            path: yt_dlp.to_owned(),
            source: error,
        })?;
        let (send, events) = mpsc::channel();
        let stdout = process.stdout().expect("stdout is piped");
        let stderr = process.stderr().expect("stderr is piped");
        read_stdout(stdout, send.clone());
        let errors = read_stderr(stderr, send);
        Ok(Running {
            process,
            events,
            errors: Some(errors),
        })
    }
}

/// What `yt_dlp --version` prints, such as `2026.12.14.235905`. The Windows build unpacks itself
/// into `temp` and may leave that copy behind, so `temp` should be removed afterwards.
pub fn version(yt_dlp: &Path, temp: &Path) -> io::Result<String> {
    let mut command = command(yt_dlp);
    command
        .args(["--ignore-config", "--no-update", "--version"])
        .env("TEMP", temp)
        .env("TMP", temp)
        .env("TMPDIR", temp)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut process = Process::spawn(command)?;
    let mut stdout = process.stdout().expect("stdout is piped");
    let (send, output) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = send.send(stdout.read_to_end(&mut bytes).map(|_| bytes));
    });
    let Ok(output) = output.recv_timeout(VERSION_TIMEOUT) else {
        process.stop();
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "yt-dlp --version did not finish",
        ));
    };
    let output = output?;
    let status = process.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "yt-dlp --version failed: {status}"
        )));
    }
    Ok(String::from_utf8_lossy(&output).trim().to_owned())
}

/// What a running save is receiving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Video with its sound, or the video alone where the size of either is unknown.
    Video,
    Audio,
    Captions,
}

/// The bytes of a video and of the sound merged into it, which come one after the other and count
/// as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pair {
    video: u64,
    audio: u64,
}

impl Pair {
    /// Takes what one file received, and says what both did. The size that the file reports is
    /// closer than the one told before it.
    pub(super) fn count(
        &mut self,
        part: Part,
        received: u64,
        size: Option<u64>,
    ) -> (Part, u64, Option<u64>) {
        let (slot, before) = match part {
            Part::Video => (&mut self.video, 0),
            Part::Audio => {
                let video = self.video;
                (&mut self.audio, video)
            }
            Part::Captions => return (part, received, size),
        };
        *slot = size.unwrap_or(*slot).max(received);
        (
            Part::Video,
            before + received,
            Some(self.video + self.audio),
        )
    }
}

/// A line of yt-dlp's output that a save acts on.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Line {
    Progress {
        part: Part,
        received: u64,
        size: Option<u64>,
    },
    /// A video and its sound follow.
    Pair(Pair),
    /// yt-dlp started merging or converting the downloaded files.
    Processing,
    /// The format IDs joined by `+`. Every file is complete and in its final place.
    Done(String),
    /// The video is a stream that is live now. A Premiere, whose type is `video`, is not one.
    Live,
    /// The video is live, scheduled, or still processing, so yt-dlp skipped it.
    NotReady,
}

impl Line {
    pub(super) fn parse(line: &str) -> Option<Self> {
        if line.starts_with("[download] ") && line.contains(" does not pass filter ") {
            return Some(Self::NotReady);
        }
        let (tag, rest) = line.trim_end().split_once(' ')?;
        match tag {
            "fermata-broadcast" => (rest == "is_live livestream").then_some(Self::Live),
            "fermata-done" => Some(Self::Done(rest.to_owned())),
            "fermata-postprocess" => {
                (rest.split(' ').next() == Some("started")).then_some(Self::Processing)
            }
            "fermata-sizes" => {
                let (video, audio) = rest.split_once(' ')?;
                Some(Self::Pair(Pair {
                    video: bytes(video)?,
                    audio: bytes(audio)?,
                }))
            }
            "fermata-progress" => {
                let fields: Vec<&str> = rest.split(' ').collect();
                let [_, received, total, estimate, vcodec, acodec] = fields[..] else {
                    return None;
                };
                let part = if codec(vcodec) {
                    Part::Video
                } else if codec(acodec) || (vcodec, acodec) == ("none", "NA") {
                    // yt-dlp does not know the codec of YouTube's HLS sound.
                    Part::Audio
                } else {
                    Part::Captions
                };
                Some(Self::Progress {
                    part,
                    received: bytes(received).unwrap_or(0),
                    size: bytes(total).or_else(|| bytes(estimate)),
                })
            }
            _ => None,
        }
    }
}

/// yt-dlp writes `none` for a stream without that kind of media and `NA` for an unknown field.
fn codec(value: &str) -> bool {
    !matches!(value, "none" | "NA" | "")
}

/// yt-dlp writes byte counts as integers, and estimates as decimals.
fn bytes(value: &str) -> Option<u64> {
    let bytes: f64 = value.parse().ok()?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "range checked"
    )]
    (bytes.is_finite() && (0.0..u64::MAX as f64).contains(&bytes)).then_some(bytes as u64)
}

/// yt-dlp warns with this when the cookies it was given stopped working during the run.
const EXPIRED: &str = "cookies are no longer valid";

/// Phrases in yt-dlp's errors, compared in lowercase. The first rule that matches wins, so a
/// bot check, whose message also asks to sign in, never reads as a sign-in requirement.
const RULES: [(Failure, &[&str]); 10] = [
    (
        Failure::BotCheck,
        &[
            "confirm you're not a bot",
            "confirm you\u{2019}re not a bot",
            "captcha",
        ],
    ),
    (
        Failure::RateLimited,
        &["http error 429", "too many requests", "rate-limited"],
    ),
    (
        Failure::SignInRequired,
        &[
            "members-only",
            "join this channel",
            "available to this channel's members",
        ],
    ),
    (
        Failure::SignInRequired,
        &[
            "sign in to confirm your age",
            "this video may be inappropriate for some users",
        ],
    ),
    (
        Failure::Unavailable,
        &[
            "private video",
            "video has been removed",
            "account associated with this video has been terminated",
            "due to a copyright claim",
            "available in your country",
            "geo restriction",
        ],
    ),
    (
        Failure::NotReady,
        &["this live event will begin", "premieres in"],
    ),
    (
        Failure::Unavailable,
        &["video unavailable", "this video is unavailable"],
    ),
    (
        Failure::FormatUnavailable,
        &["requested format is not available"],
    ),
    (
        Failure::Outdated,
        &[
            "signature extraction failed",
            "nsig extraction failed",
            "challenge solving failed",
            "failed to extract any player response",
            "unable to extract",
            "no video formats found",
            "please report this issue",
            "traceback (most recent call last)",
        ],
    ),
    (Failure::MergeFailed, &["postprocessing: conversion failed"]),
];

fn rule(text: &str) -> Option<Failure> {
    RULES
        .iter()
        .find(|(_, phrases)| phrases.iter().any(|phrase| text.contains(phrase)))
        .map(|(failure, _)| *failure)
}

/// Classifies yt-dlp's stderr from its `ERROR:` lines, or from all of it when it has none, such
/// as after a crash. Warnings often mention extraction problems that did not stop the save. A
/// 403 in the middle of a download, a timeout, or anything unknown may pass on a retry. A run
/// whose cookies stopped working failed because of it, unless YouTube limited it.
pub(super) fn classify(errors: &str) -> Failure {
    let lower = errors.to_lowercase();
    let error_lines: Vec<&str> = lower.lines().filter(|line| is_error(line)).collect();
    let text = if error_lines.is_empty() {
        lower.clone()
    } else {
        error_lines.join("\n")
    };
    match rule(&text) {
        Some(failure @ (Failure::BotCheck | Failure::RateLimited)) => failure,
        _ if lower.contains(EXPIRED) => Failure::Expired,
        failure => failure.unwrap_or(Failure::Transient),
    }
}

/// Whether a lowercase stderr line is one of yt-dlp's errors rather than a warning or a retry.
fn is_error(line: &str) -> bool {
    line.starts_with("error:")
}

/// yt-dlp's last message about a caption or thumbnail that it left out of `work`.
/// `--ignore-errors` turns these into warnings, or errors that only set the exit code, and the
/// save goes on without the file. A failed thumbnail falls back to a smaller one, so it counts
/// only when `work` holds none.
fn missed(errors: &str, work: &Path) -> Option<String> {
    let thumbnail = || {
        fs::read_dir(work)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                sidecar::sidecar_stems(&entry.file_name().to_string_lossy())
                    .iter()
                    .any(|(_, kind)| *kind == AttachmentKind::Thumbnail)
            })
    };
    errors
        .lines()
        .rev()
        .filter_map(|line| {
            line.strip_prefix("WARNING: ")
                .or_else(|| line.strip_prefix("ERROR: "))
        })
        .find(|line| {
            let line = line.to_lowercase();
            line.contains("unable to download video subtitles")
                || (line.contains("unable to download video thumbnail") && !thumbnail())
        })
        .map(|line| line.trim().to_owned())
}

/// The last `ERROR:` line, or else the last line of stderr.
fn last_error(errors: &str) -> Option<&str> {
    errors
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("ERROR: "))
        .or_else(|| errors.lines().rev().find(|line| !line.trim().is_empty()))
        .map(str::trim)
}

/// Whether yt-dlp picked a format that comes over HLS, and info.json lists video and audio that
/// do not, with video at least as tall. A merge that failed on HLS parts can then use them.
pub(super) fn can_avoid_hls(info: &[u8]) -> bool {
    let Ok(info) = serde_json::from_slice::<Value>(info) else {
        return false;
    };
    if !text(&info, "protocol").contains("m3u8") {
        return false;
    }
    let Some(Value::Array(formats)) = info.get("formats") else {
        return false;
    };
    let chosen = info.get("height").and_then(Value::as_u64).unwrap_or(0);
    let direct = formats
        .iter()
        .filter(|format| !text(format, "protocol").contains("m3u8"));
    let mut video = false;
    let mut audio = false;
    for format in direct {
        let has = |key| !matches!(text(format, key), "none" | "");
        let height = format.get("height").and_then(Value::as_u64).unwrap_or(0);
        video |= has("vcodec") && height >= chosen;
        audio |= has("acodec") && !has("vcodec");
    }
    video && audio
}

fn text<'a>(format: &'a Value, key: &str) -> &'a str {
    format.get(key).and_then(Value::as_str).unwrap_or("none")
}

/// A running yt-dlp. Dropping it stops yt-dlp and every program it started.
pub(super) struct Running {
    process: Process,
    events: Receiver<Event>,
    errors: Option<JoinHandle<String>>,
}

pub(super) enum Event {
    Line(String),
    /// stderr reported a bot check or a request limit. Further requests would make it worse.
    Limited(Failure, String),
    Idle,
    Ended,
}

impl Running {
    pub(super) fn next(&self, wait: Duration) -> Event {
        match self.events.recv_timeout(wait) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => Event::Idle,
            Err(RecvTimeoutError::Disconnected) => Event::Ended,
        }
    }

    /// Stops yt-dlp and everything it started, and waits until they have exited.
    pub(super) fn stop(mut self) {
        self.process.stop();
    }

    /// Waits for yt-dlp to exit and classifies its failure. Returns yt-dlp's message about a
    /// caption or thumbnail that it left out of `work`. After `media_done`, the media is in
    /// `work`, so a failed exit can only mean such a file.
    pub(super) fn finish(
        mut self,
        work: &Path,
        media_done: bool,
    ) -> Result<Option<String>, DownloadError> {
        let status = self.process.wait();
        let errors = self
            .errors
            .take()
            .and_then(|errors| errors.join().ok())
            .unwrap_or_default();
        let status = status.map_err(|error| DownloadError::YtDlp {
            failure: Failure::Transient,
            message: error.to_string(),
        })?;
        if status.success() {
            return Ok(missed(&errors, work));
        }
        if media_done {
            return Ok(Some(missed(&errors, work).unwrap_or_else(|| {
                last_error(&errors).map_or_else(|| status.to_string(), str::to_owned)
            })));
        }
        Err(DownloadError::YtDlp {
            failure: classify(&errors),
            message: last_error(&errors).map_or_else(|| status.to_string(), str::to_owned),
        })
    }
}

/// Reads lines that end in `\n` or `\r`, as progress output may.
fn lines(stream: impl Read, mut each: impl FnMut(String) -> bool) {
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        for piece in buffer.split(|byte| matches!(byte, b'\r' | b'\n')) {
            if !piece.is_empty() && !each(String::from_utf8_lossy(piece).into_owned()) {
                return;
            }
        }
    }
}

fn read_stdout(stdout: impl Read + Send + 'static, send: Sender<Event>) {
    thread::spawn(move || lines(stdout, |line| send.send(Event::Line(line)).is_ok()));
}

/// Keeps the end of stderr, and reports the first error about a bot check or request limit as it
/// arrives. yt-dlp retries a limited request and leaves out a limited caption with a warning, so
/// those do not stop the save.
fn read_stderr(stderr: impl Read + Send + 'static, send: Sender<Event>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut kept = String::new();
        let mut limited = false;
        lines(stderr, |line| {
            let lower = line.to_lowercase();
            if !limited
                && is_error(&lower)
                && let Some(failure @ (Failure::BotCheck | Failure::RateLimited)) = rule(&lower)
            {
                limited = true;
                let _ = send.send(Event::Limited(failure, line.trim().to_owned()));
            }
            kept.push_str(&line);
            kept.push('\n');
            if kept.len() > 2 * KEPT_ERRORS {
                let mut cut = kept.len() - KEPT_ERRORS;
                while !kept.is_char_boundary(cut) {
                    cut += 1;
                }
                kept.drain(..cut);
            }
            true
        });
        drop(send);
        kept
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines_name_the_part_and_its_size() {
        let parse = |line| Line::parse(line).unwrap();
        assert_eq!(
            parse("fermata-progress downloading 1024 10464440 NA avc1.640028 none"),
            Line::Progress {
                part: Part::Video,
                received: 1024,
                size: Some(10_464_440),
            }
        );
        assert_eq!(
            parse("fermata-progress finished 498944 NA 500000.5 none opus"),
            Line::Progress {
                part: Part::Audio,
                received: 498_944,
                size: Some(500_000),
            }
        );
        assert!(matches!(
            parse("fermata-progress downloading 10 20 NA none NA"),
            Line::Progress {
                part: Part::Audio,
                ..
            }
        ));
        assert!(matches!(
            parse("fermata-progress downloading 10 20 NA NA NA"),
            Line::Progress {
                part: Part::Captions,
                ..
            }
        ));
        assert_eq!(
            parse("fermata-postprocess started Merger"),
            Line::Processing
        );
        assert_eq!(Line::parse("fermata-postprocess finished Merger"), None);
        assert_eq!(
            parse("fermata-done 137+251\r"),
            Line::Done("137+251".to_owned())
        );
        assert_eq!(
            parse("[download] Stream does not pass filter (live_status!=is_live), skipping .."),
            Line::NotReady
        );
        assert_eq!(parse("fermata-broadcast is_live livestream\r"), Line::Live);
        for other in ["is_live video", "post_live livestream", "NA NA"] {
            let line = format!("fermata-broadcast {other}");
            assert_eq!(Line::parse(&line), None, "{other}");
        }
        assert_eq!(Line::parse("[download] 5.0% of 9.98MiB"), None);
        assert_eq!(Line::parse("fermata-progress downloading 1"), None);
    }

    #[test]
    fn a_video_and_its_sound_count_as_one() {
        assert_eq!(Line::parse("fermata-sizes NA NA"), None);
        assert_eq!(Line::parse("fermata-sizes 900 NA"), None);
        let Some(Line::Pair(mut pair)) = Line::parse("fermata-sizes 900 100.5\r") else {
            panic!("both sizes are known");
        };
        let mut count = |part, received, size| pair.count(part, received, size);
        assert_eq!(
            count(Part::Captions, 5, Some(10)),
            (Part::Captions, 5, Some(10))
        );
        assert_eq!(
            count(Part::Video, 450, None),
            (Part::Video, 450, Some(1000))
        );
        // The video turned out larger than yt-dlp estimated.
        assert_eq!(
            count(Part::Video, 1100, Some(1100)),
            (Part::Video, 1100, Some(1200))
        );
        assert_eq!(
            count(Part::Audio, 50, Some(200)),
            (Part::Video, 1150, Some(1300))
        );
        assert_eq!(
            count(Part::Audio, 200, Some(200)),
            (Part::Video, 1300, Some(1300))
        );
    }

    #[test]
    fn failures_follow_the_first_matching_rule() {
        let cases = [
            (
                "ERROR: [youtube] abc: Sign in to confirm you\u{2019}re not a bot. Use --cookies",
                Failure::BotCheck,
            ),
            (
                "ERROR: unable to download webpage: HTTP Error 429: Too Many Requests",
                Failure::RateLimited,
            ),
            (
                "ERROR: [youtube] abc: This content isn't available, try again later. The current \
                 session has been rate-limited by YouTube for up to an hour.",
                Failure::RateLimited,
            ),
            (
                "ERROR: [youtube] abc: requiring a captcha challenge before playback",
                Failure::BotCheck,
            ),
            (
                "WARNING: [youtube] The provided YouTube account cookies are no longer valid. \
                 They have likely been rotated in the browser as a security measure.\n\
                 ERROR: [youtube] abc: Join this channel to get access to members-only content",
                Failure::Expired,
            ),
            (
                "WARNING: [youtube] The provided YouTube account cookies are no longer valid.\n\
                 ERROR: unable to download webpage: HTTP Error 429: Too Many Requests",
                Failure::RateLimited,
            ),
            (
                "ERROR: [youtube] abc: Join this channel to get access to members-only content",
                Failure::SignInRequired,
            ),
            (
                "ERROR: [youtube] abc: Sign in to confirm your age",
                Failure::SignInRequired,
            ),
            (
                "ERROR: [youtube] abc: Private video. Sign in if you've been granted access",
                Failure::Unavailable,
            ),
            (
                "ERROR: [youtube] abc: This video is unavailable",
                Failure::Unavailable,
            ),
            (
                "ERROR: [youtube] abc: Video unavailable. This video has been removed by the uploader",
                Failure::Unavailable,
            ),
            (
                "ERROR: [youtube] abc: This live event will begin in 3 hours.",
                Failure::NotReady,
            ),
            (
                "ERROR: [youtube] abc: Requested format is not available",
                Failure::FormatUnavailable,
            ),
            (
                "ERROR: [youtube] abc: nsig extraction failed: Some formats may be missing",
                Failure::Outdated,
            ),
            (
                "ERROR: Postprocessing: Conversion failed!",
                Failure::MergeFailed,
            ),
            (
                "ERROR: unable to download video data: HTTP Error 403: Forbidden",
                Failure::Transient,
            ),
            ("something else entirely", Failure::Transient),
        ];
        for (errors, failure) in cases {
            assert_eq!(classify(errors), failure, "{errors}");
        }
        // Only `ERROR:` lines count when there are any.
        let errors = "WARNING: [youtube] Unable to extract yt initial data\n\
                      ERROR: [youtube] abc: Private video";
        assert_eq!(classify(errors), Failure::Unavailable);
        assert_eq!(last_error(errors), Some("[youtube] abc: Private video"));
        let errors = "WARNING: [youtube] abc: nsig extraction failed: Some formats may be missing\n\
                      ERROR: unable to download video data: HTTP Error 403: Forbidden";
        assert_eq!(classify(errors), Failure::Transient);
        let crash = "Traceback (most recent call last):\n  File \"yt_dlp\", line 1";
        assert_eq!(classify(crash), Failure::Outdated);
    }

    #[test]
    fn lines_end_at_carriage_returns_too() {
        let mut seen = Vec::new();
        lines(&b"one\rtwo\r\nthree\n\nfour"[..], |line| {
            seen.push(line);
            true
        });
        assert_eq!(seen, ["one", "two", "three", "four"]);
    }

    #[test]
    fn hls_is_avoided_only_for_an_equal_direct_format() {
        let info = |formats: &str| {
            format!(
                r#"{{"height": 1080, "protocol": "m3u8_native+https", "formats": [{formats}]}}"#
            )
        };
        let hls =
            r#"{"protocol": "m3u8_native", "vcodec": "vp9", "acodec": "none", "height": 1080}"#;
        let audio = r#"{"protocol": "https", "vcodec": "none", "acodec": "opus"}"#;
        let tall = r#"{"protocol": "https", "vcodec": "avc1", "acodec": "none", "height": 1080}"#;
        let short = r#"{"protocol": "https", "vcodec": "avc1", "acodec": "none", "height": 720}"#;
        assert!(can_avoid_hls(
            info(&[hls, audio, tall].join(",")).as_bytes()
        ));
        assert!(!can_avoid_hls(
            info(&[hls, audio, short].join(",")).as_bytes()
        ));
        assert!(!can_avoid_hls(info(&[hls, tall].join(",")).as_bytes()));
        assert!(!can_avoid_hls(b"not json"));
        let direct =
            info(&[hls, audio, tall].join(",")).replace("m3u8_native+https", "https+https");
        assert!(!can_avoid_hls(direct.as_bytes()));
    }
}
