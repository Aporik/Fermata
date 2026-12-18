//! Writes a clip to a new file in a folder the person picked, never inside the Archive.
//!
//! ffmpeg writes into a folder of the export's own beside the result, which every end of the
//! export removes, so a cancelled or failed export leaves no file. The result then takes a name
//! that no file in the folder has.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use uuid::Uuid;

use crate::import::{Cancel, MediaTool, Probe, Stream, StreamKind};
use crate::process::{Process, command};

/// How an export writes the clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Copies the picture and sound as they are into Matroska. Each file starts at the keyframe
    /// before its place, so the result may start a little early.
    Copy,
    /// Encodes the picture with the Windows H.264 encoder and the sound as AAC into MP4, cut at
    /// the frame.
    Exact,
    /// Copies the sound alone, or encodes it as AAC when the parts' sound differs.
    Sound,
}

/// Seconds into a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub file: PathBuf,
    pub at: f64,
}

/// `length` seconds of a clip from one place in each file.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub picture: Source,
    /// Sound that plays over the picture in place of its own.
    pub sound: Option<Source>,
    pub length: f64,
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("the export was cancelled")]
    Cancelled,
    #[error("the folder is inside the Archive")]
    InsideArchive,
    #[error("nothing of the clip is saved")]
    Empty,
    #[error("the clip has no picture")]
    NoPicture,
    #[error("the clip has no sound")]
    NoSound,
    #[error("the clip joins files of different formats, which only an exact export can join")]
    Mixed,
    #[error("ffprobe could not read {0}")]
    Unreadable(PathBuf),
    #[error("ffmpeg failed: {0}")]
    Ffmpeg(String),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// One export of a clip.
pub struct Export<'a> {
    pub tool: &'a MediaTool,
    pub mode: Mode,
    pub stretches: &'a [Stretch],
    /// The Archive's root, which never receives an export.
    pub archive: &'a Path,
    pub folder: &'a Path,
    /// The file name without its extension, as [`file_stem`] makes it.
    pub name: &'a str,
}

/// The bit rate of sound an export encodes.
const SOUND_RATE: &str = "256k";

/// Writes the clip and returns the file it made. `progress` hears the share written so far,
/// from 0 to 1.
pub fn export(
    export: &Export<'_>,
    cancel: &Cancel,
    mut progress: impl FnMut(f64),
) -> Result<PathBuf, ExportError> {
    let Export {
        tool,
        mode,
        stretches,
        archive,
        folder,
        name,
    } = *export;
    if stretches.is_empty() {
        return Err(ExportError::Empty);
    }
    if is_inside(folder, archive).map_err(|source| io_error(folder, source))? {
        return Err(ExportError::InsideArchive);
    }
    let parts = read(tool, stretches)?;
    let scratch = Scratch::new(folder)?;
    let total: f64 = parts.iter().map(|part| part.length).sum();
    let (file, extension) = match mode {
        Mode::Copy => copy(tool, &parts, &scratch, cancel, &mut progress)?,
        Mode::Exact => {
            let file = scratch.join("clip.mp4");
            let command = exact(tool, &parts, &file)?;
            run(command, cancel, |at| progress(at / total))?;
            (file, "mp4")
        }
        Mode::Sound => sound(tool, &parts, &scratch, cancel, &mut progress)?,
    };
    if cancel.is_cancelled() {
        return Err(ExportError::Cancelled);
    }
    publish(&file, folder, name, extension)
}

/// Whether `folder` resolves inside `root`.
pub fn is_inside(folder: &Path, root: &Path) -> io::Result<bool> {
    let folder = folder.canonicalize()?;
    // A disconnected root holds no folder.
    Ok(root
        .canonicalize()
        .is_ok_and(|root| folder.starts_with(root)))
}

/// `text` as a file name Windows takes: without the characters it refuses, at most `most`
/// characters, and `Fermata` when nothing is left.
pub fn file_stem(text: &str, most: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let stem: String = words.join(" ").chars().take(most).collect();
    let stem = stem.trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        "Fermata".to_owned()
    } else {
        stem.to_owned()
    }
}

/// A stretch with the streams ffprobe found in its files.
struct Part<'a> {
    stretch: &'a Stretch,
    video: Option<Stream>,
    /// The first audio stream, of the sound file when the stretch has one.
    audio: Option<Stream>,
    length: f64,
}

impl Part<'_> {
    /// The file and seconds the part's sound comes from.
    fn sound_source(&self) -> &Source {
        self.stretch.sound.as_ref().unwrap_or(&self.stretch.picture)
    }
}

fn read<'a>(tool: &MediaTool, stretches: &'a [Stretch]) -> Result<Vec<Part<'a>>, ExportError> {
    let mut probes: HashMap<&Path, Probe> = HashMap::new();
    let mut probe = |file: &'a Path| -> Result<Probe, ExportError> {
        if let Some(found) = probes.get(file) {
            return Ok(found.clone());
        }
        let found = (tool.probe(file)).map_err(|_| ExportError::Unreadable(file.to_owned()))?;
        probes.insert(file, found.clone());
        Ok(found)
    };
    let first = |probe: &Probe, kind| (probe.streams.iter()).find(|s| s.kind == kind).cloned();
    (stretches.iter())
        .map(|stretch| {
            let picture = probe(&stretch.picture.file)?;
            let audio = match &stretch.sound {
                Some(sound) => first(&probe(&sound.file)?, StreamKind::Audio),
                None => first(&picture, StreamKind::Audio),
            };
            Ok(Part {
                stretch,
                video: first(&picture, StreamKind::Video),
                audio,
                length: stretch.length,
            })
        })
        .collect()
}

/// The stream copy of every part into one Matroska file.
fn copy(
    tool: &MediaTool,
    parts: &[Part<'_>],
    scratch: &Scratch,
    cancel: &Cancel,
    progress: &mut impl FnMut(f64),
) -> Result<(PathBuf, &'static str), ExportError> {
    if parts.iter().all(|part| part.video.is_none()) {
        return Err(ExportError::NoPicture);
    }
    let format = |part: &Part<'_>| {
        let video = part.video.as_ref();
        (
            video.map(|v| (v.codec.clone(), v.width, v.height)),
            part.audio.as_ref().map(|a| a.codec.clone()),
        )
    };
    if parts.iter().any(|part| format(part) != format(&parts[0])) {
        return Err(ExportError::Mixed);
    }
    let file = scratch.join("clip.mkv");
    cut_each(tool, parts, scratch, cancel, progress, |part, command| {
        let picture = &part.stretch.picture;
        seek_input(command, &picture.file, picture.at, None);
        let sound = match (&part.stretch.sound, &part.audio) {
            (Some(sound), Some(_)) => {
                seek_input(command, &sound.file, sound.at, None);
                Some("1:a:0")
            }
            (None, Some(_)) => Some("0:a:0"),
            (_, None) => None,
        };
        command.args(["-map", "0:v:0"]);
        if let Some(sound) = sound {
            command.args(["-map", sound]);
        }
    })?;
    join(tool, scratch, parts.len(), &file, "matroska", cancel)?;
    Ok((file, "mkv"))
}

/// The sound of every part, copied when it is all one codec and encoded otherwise.
fn sound(
    tool: &MediaTool,
    parts: &[Part<'_>],
    scratch: &Scratch,
    cancel: &Cancel,
    progress: &mut impl FnMut(f64),
) -> Result<(PathBuf, &'static str), ExportError> {
    if parts.iter().all(|part| part.audio.is_none()) {
        return Err(ExportError::NoSound);
    }
    let codec = |part: &Part<'_>| part.audio.as_ref().map(|audio| audio.codec.clone());
    let shared = (parts.iter().all(|part| codec(part) == codec(&parts[0])))
        .then(|| codec(&parts[0]).flatten())
        .flatten();
    let Some(codec) = shared else {
        let total: f64 = parts.iter().map(|part| part.length).sum();
        let file = scratch.join("clip.m4a");
        let mut command = ffmpeg(tool);
        let mut filters = String::new();
        let mut labels = String::new();
        for (n, part) in parts.iter().enumerate() {
            let source = part.sound_source();
            let input = n;
            seek_input(&mut command, &source.file, source.at, Some(part.length));
            sound_filter(&mut filters, part, Some(input), n);
            let _ = write!(labels, "[a{n}]");
        }
        let _ = write!(filters, "{labels}concat=n={}:v=0:a=1[a]", parts.len());
        command
            .args(["-filter_complex", &filters, "-map", "[a]"])
            .args(["-c:a", "aac", "-b:a", SOUND_RATE])
            .args(["-movflags", "+faststart", "-f", "mp4"])
            .arg(&file);
        run(command, cancel, |at| progress(at / total))?;
        return Ok((file, "m4a"));
    };
    let (extension, format) = match codec.as_str() {
        "aac" => ("m4a", "mp4"),
        "opus" => ("opus", "opus"),
        "mp3" => ("mp3", "mp3"),
        "flac" => ("flac", "flac"),
        "vorbis" => ("ogg", "ogg"),
        _ => ("mka", "matroska"),
    };
    let file = scratch.join(format!("clip.{extension}"));
    cut_each(tool, parts, scratch, cancel, progress, |part, command| {
        let source = part.sound_source();
        seek_input(command, &source.file, source.at, None);
        command.args(["-map", "0:a:0", "-vn"]);
    })?;
    join(tool, scratch, parts.len(), &file, format, cancel)?;
    Ok((file, extension))
}

/// Copies each part into its own Matroska file in `scratch`. `inputs` adds the part's inputs
/// and maps.
fn cut_each(
    tool: &MediaTool,
    parts: &[Part<'_>],
    scratch: &Scratch,
    cancel: &Cancel,
    progress: &mut impl FnMut(f64),
    inputs: impl Fn(&Part<'_>, &mut Command),
) -> Result<(), ExportError> {
    let total: f64 = parts.iter().map(|part| part.length).sum();
    let mut done = 0.0;
    for (n, part) in parts.iter().enumerate() {
        let mut command = ffmpeg(tool);
        inputs(part, &mut command);
        command
            .args(["-t", &seconds(part.length), "-c", "copy"])
            .args(["-avoid_negative_ts", "make_zero"])
            .args([
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-f",
                "matroska",
            ])
            .arg(scratch.join(piece_name(n)));
        run(command, cancel, |at| {
            progress((done + at.min(part.length)) / total);
        })?;
        done += part.length;
    }
    Ok(())
}

/// Joins the files [`cut_each`] made, in order, into `file` in the container `format`.
fn join(
    tool: &MediaTool,
    scratch: &Scratch,
    count: usize,
    file: &Path,
    format: &str,
    cancel: &Cancel,
) -> Result<(), ExportError> {
    let list: String = (0..count)
        .map(|n| format!("file '{}'\n", piece_name(n)))
        .collect();
    let path = scratch.join("parts.txt");
    fs::write(&path, list).map_err(|source| io_error(&path, source))?;
    let mut command = ffmpeg(tool);
    command
        .args(["-f", "concat", "-safe", "0", "-i"])
        .arg(&path)
        .args(["-map", "0", "-c", "copy"]);
    if format == "mp4" {
        command.args(["-movflags", "+faststart"]);
    }
    command.args(["-f", format]).arg(file);
    run(command, cancel, |_| {})
}

fn piece_name(n: usize) -> String {
    format!("{n:03}.mkv")
}

/// One ffmpeg run that decodes every part, cut at the frame, and encodes the whole as H.264 and
/// AAC at the first picture's size and rate.
fn exact(tool: &MediaTool, parts: &[Part<'_>], file: &Path) -> Result<Command, ExportError> {
    let first =
        (parts.iter().find_map(|part| part.video.as_ref())).ok_or(ExportError::NoPicture)?;
    // H.264 takes only even sizes.
    let even = |pixels: Option<u32>, default: u32| (pixels.unwrap_or(default).max(2)) & !1;
    let (width, height) = (even(first.width, 1280), even(first.height, 720));
    let rate = frame_rate(first.rate.as_deref()).unwrap_or((30, 1));
    let mut command = ffmpeg(tool);
    let mut filters = String::new();
    let mut labels = String::new();
    let mut inputs = 0;
    for (n, part) in parts.iter().enumerate() {
        let picture = &part.stretch.picture;
        let video = part.video.is_some().then(|| {
            seek_input(&mut command, &picture.file, picture.at, Some(part.length));
            inputs += 1;
            inputs - 1
        });
        let audio = match (&part.stretch.sound, &part.audio, video) {
            (_, None, _) => None,
            (None, Some(_), Some(input)) => Some(input),
            (sound, Some(_), _) => {
                let source = sound.as_ref().unwrap_or(picture);
                seek_input(&mut command, &source.file, source.at, Some(part.length));
                inputs += 1;
                Some(inputs - 1)
            }
        };
        let (numerator, denominator) = rate;
        let _ = match video {
            Some(input) => write!(
                filters,
                "[{input}:v:0]setpts=PTS-STARTPTS,\
                 scale={width}:{height}:force_original_aspect_ratio=decrease,\
                 pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1,\
                 fps={numerator}/{denominator}[v{n}];"
            ),
            None => write!(
                filters,
                "color=c=black:s={width}x{height}:r={numerator}/{denominator}:d={}[v{n}];",
                seconds(part.length)
            ),
        };
        sound_filter(&mut filters, part, audio, n);
        let _ = write!(labels, "[v{n}][a{n}]");
    }
    let _ = write!(
        filters,
        "{labels}concat=n={}:v=1:a=1[joined][a];[joined]format=nv12[v]",
        parts.len()
    );
    // About a tenth of a bit per pixel, which keeps detail for the screen it was made for.
    let pixels = f64::from(width) * f64::from(height) * f64::from(rate.0) / f64::from(rate.1);
    let bits = (pixels * 0.1).clamp(2e6, 40e6).round();
    command
        .args(["-filter_complex", &filters, "-map", "[v]", "-map", "[a]"])
        .args(["-c:v", "h264_mf", "-b:v", &format!("{bits}")])
        .args(["-c:a", "aac", "-b:a", SOUND_RATE])
        .args(["-map_metadata", "-1", "-map_chapters", "-1"])
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(file);
    Ok(command)
}

/// The filter that makes part `n`'s sound `[a<n>]`, exactly its length, from `input`, or silence
/// without one.
fn sound_filter(filters: &mut String, part: &Part<'_>, input: Option<usize>, n: usize) {
    let length = seconds(part.length);
    let _ = match input.filter(|_| part.audio.is_some()) {
        Some(input) => write!(
            filters,
            "[{input}:a:0]asetpts=PTS-STARTPTS,aresample=48000,\
             aformat=sample_fmts=fltp:channel_layouts=stereo,\
             apad=whole_dur={length},atrim=duration={length}[a{n}];"
        ),
        None => write!(
            filters,
            "anullsrc=r=48000:cl=stereo,atrim=duration={length}[a{n}];"
        ),
    };
}

/// A frame rate as ffprobe writes it, such as `30000/1001`.
fn frame_rate(rate: Option<&str>) -> Option<(u32, u32)> {
    let (numerator, denominator) = rate?.split_once('/')?;
    let rate = (numerator.parse().ok()?, denominator.parse().ok()?);
    (rate.0 > 0 && rate.1 > 0).then_some(rate)
}

fn ffmpeg(tool: &MediaTool) -> Command {
    let mut command = command(&tool.ffmpeg);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-nostats"])
        .args(["-y", "-progress", "pipe:1", "-stats_period", "0.25"]);
    command
}

/// Adds `file` as an input read from `at` seconds, and for at most `length` seconds.
fn seek_input(command: &mut Command, file: &Path, at: f64, length: Option<f64>) {
    command.args(["-ss", &seconds(at)]);
    if let Some(length) = length {
        command.args(["-t", &seconds(length)]);
    }
    command.arg("-i").arg(file);
}

fn seconds(value: f64) -> String {
    format!("{:.6}", value.max(0.0))
}

/// Runs ffmpeg until it ends or `cancel` stops it. `moved` hears each second it has written.
fn run(
    mut command: Command,
    cancel: &Cancel,
    mut moved: impl FnMut(f64),
) -> Result<(), ExportError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut process =
        Process::spawn(command).map_err(|error| ExportError::Ffmpeg(error.to_string()))?;
    let stdout = process.stdout().expect("stdout is piped");
    let (send, positions) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let micros = (line.strip_prefix("out_time_us="))
                .and_then(|micros| micros.trim().parse::<i64>().ok());
            if let Some(micros) = micros
                && send.send(micros.max(0) as f64 / 1e6).is_err()
            {
                break;
            }
        }
    });
    let mut stderr = process.stderr().expect("stderr is piped");
    let errors = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    loop {
        if cancel.is_cancelled() {
            process.stop();
            return Err(ExportError::Cancelled);
        }
        match positions.recv_timeout(Duration::from_millis(100)) {
            Ok(at) => moved(at),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = (process.wait()).map_err(|error| ExportError::Ffmpeg(error.to_string()))?;
    let errors = errors.join().unwrap_or_default();
    if cancel.is_cancelled() {
        Err(ExportError::Cancelled)
    } else if status.success() {
        Ok(())
    } else {
        Err(ExportError::Ffmpeg(format!("{status}: {}", errors.trim())))
    }
}

/// A folder of the export's own beside the result, removed with everything in it at any end.
struct Scratch(PathBuf);

impl Scratch {
    fn new(folder: &Path) -> Result<Self, ExportError> {
        let path = folder.join(format!(".fermata-{}", Uuid::new_v4().simple()));
        fs::create_dir(&path).map_err(|source| io_error(&path, source))?;
        Ok(Self(path))
    }

    fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Moves `file` to `<name>.<extension>` in `folder`, or `<name> (2).<extension>` and on when
/// that exists. Never replaces a file: an empty file takes the name first.
fn publish(
    file: &Path,
    folder: &Path,
    name: &str,
    extension: &str,
) -> Result<PathBuf, ExportError> {
    for n in 1..1000 {
        let path = match n {
            1 => folder.join(format!("{name}.{extension}")),
            n => folder.join(format!("{name} ({n}).{extension}")),
        };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(taken) => {
                // Windows renames over a file only once it is closed.
                drop(taken);
                return match fs::rename(file, &path) {
                    Ok(()) => Ok(path),
                    Err(source) => {
                        let _ = fs::remove_file(&path);
                        Err(io_error(&path, source))
                    }
                };
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(source) => return Err(io_error(&path, source)),
        }
    }
    Err(io_error(
        folder,
        io::Error::other("too many exports share this name"),
    ))
}

fn io_error(path: &Path, source: io::Error) -> ExportError {
    ExportError::Io {
        path: path.to_owned(),
        source,
    }
}
