//! What the in-app player keeps across plays: where each item stopped, how loud each version is,
//! and screenshots of the picture.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use fermata_core::archive::{ItemId, VersionId};
use fermata_core::loudness::Loudness;
use tauri::{AppHandle, Manager, State};

use super::{Library, Opened, blocking, lock};

/// Items shorter than this, in seconds, always start from their start.
const RESUMED: f64 = 600.0;
/// An item counts as finished from this part of it on, or within [`FINISHED_LEFT`] of its end.
const FINISHED_PART: f64 = 0.95;
const FINISHED_LEFT: f64 = 120.0;
/// The folder under the person's Pictures that screenshots go to.
const SCREENSHOTS: &str = "Fermata";
/// Most characters of an item's title in a screenshot's name.
const MOST_TITLE: usize = 80;

/// Where the next play of an item `length` seconds long starts, given where the last one was.
/// `None` starts it from its start: a short item, a finished one, or no position.
pub(super) fn resume_at(seconds: Option<f64>, length: Option<f64>) -> Option<f64> {
    let (seconds, length) = (seconds?, length?);
    let unfinished = seconds < length * FINISHED_PART && length - seconds > FINISHED_LEFT;
    (length >= RESUMED && seconds > 0.0 && unfinished).then_some(seconds)
}

/// Keeps where playback of an item is, in the item's clock, for its next play.
#[tauri::command]
#[specta::specta]
pub async fn save_position(
    item: ItemId,
    seconds: f64,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err("a position is seconds from the start".to_owned());
    }
    blocking(opened, move |library| {
        lock(&library.workspace)
            .set_position(item, seconds)
            .map_err(|error| error.to_string())
    })
    .await
}

/// The factor on the person's volume that turns a loud version down to the target loudness.
/// Measures the version the first time any run asks, one version at a time, which reads its
/// whole sound.
#[tauri::command]
#[specta::specta]
pub async fn version_gain(
    item: ItemId,
    version: VersionId,
    opened: State<'_, Opened>,
) -> Result<f64, String> {
    blocking(opened, move |library| Ok(gain(&library, item, version))).await
}

fn gain(library: &Library, item: ItemId, version: VersionId) -> f64 {
    let measured = || lock(&library.workspace).loudness(version).ok().flatten();
    let loudness = measured().or_else(|| {
        let _one = lock(&library.measuring);
        measured().or_else(|| measure(library, item, version))
    });
    loudness.map_or(1.0, Loudness::gain)
}

/// Measures and keeps a version's loudness. `None` when it could not be read this time, which
/// keeps nothing, so a later play measures again.
fn measure(library: &Library, item: ItemId, version: VersionId) -> Option<Loudness> {
    let (file, _) = super::stream::locate(&lock(&library.archive), item, version)?;
    let tool = library.importer.as_ref().ok()?.tool();
    let loudness = tool.loudness(&file).ok()?;
    lock(&library.workspace)
        .set_loudness(version, loudness)
        .ok()?;
    Some(loudness)
}

/// Saves a PNG of the picture, given as base64, to `Pictures\Fermata`, named by the item's title
/// and `seconds` in its clock.
#[tauri::command]
#[specta::specta]
pub async fn save_screenshot(
    item: ItemId,
    seconds: f64,
    png: String,
    opened: State<'_, Opened>,
    app: AppHandle,
) -> Result<(), String> {
    let pictures = app
        .path()
        .picture_dir()
        .map_err(|error| error.to_string())?;
    blocking(opened, move |library| {
        let title = (lock(&library.archive).catalog().items.get(&item))
            .map(|entry| entry.record.title.clone())
            .unwrap_or_default();
        let bytes = STANDARD.decode(png).map_err(|error| error.to_string())?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("the screenshot is not a PNG".to_owned());
        }
        let folder = pictures.join(SCREENSHOTS);
        fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        write_new(&folder, &screenshot_name(&title, seconds), &bytes).map(drop)
    })
    .await
}

/// `<title> <h-mm-ss>`, with what Windows refuses in a file name taken out.
fn screenshot_name(title: &str, seconds: f64) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let mut title: String = words.join(" ").chars().take(MOST_TITLE).collect();
    title = title.trim_end_matches(['.', ' ']).to_owned();
    if title.is_empty() {
        title = "Fermata".to_owned();
    }
    let whole = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    let (hours, minutes, rest) = (whole / 3600, whole / 60 % 60, whole % 60);
    format!("{title} {hours}-{minutes:02}-{rest:02}")
}

/// Writes `bytes` to `<name>.png` in `folder`, or `<name> (2).png` and on when that exists.
/// Never replaces a file.
fn write_new(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    for n in 1..1000 {
        let path = match n {
            1 => folder.join(format!("{name}.png")),
            n => folder.join(format!("{name} ({n}).png")),
        };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(error.to_string());
                }
                return Ok(path);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("too many screenshots share this name".to_owned())
}

#[cfg(test)]
mod tests {
    use fermata_core::MediaKind;
    use fermata_core::archive::{Item, Origin};

    use super::*;
    use crate::channels::tests::{open, registered};

    /// An item whose one version is `seconds` of a tone at `volume`, with the version and file.
    fn tone(library: &Library, seconds: u32, volume: &str) -> (ItemId, VersionId, PathBuf) {
        let known = lock(&library.archive)
            .catalog()
            .channels
            .keys()
            .next()
            .copied();
        let channel = known.unwrap_or_else(|| registered(library).id);
        let item = Item::new("Tone", None);
        let mut archive = lock(&library.archive);
        let media = archive
            .stage_media(MediaKind::Audio, Origin::Import)
            .unwrap();
        let ffmpeg =
            crate::tools::bundled_folder().join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
        let status = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("sine=duration={seconds}:frequency=440"))
            .args([
                "-af",
                &format!("volume={volume}"),
                "-c:a",
                "libopus",
                "-b:a",
                "16k",
            ])
            .args(["-f", "matroska"])
            .arg(media.path())
            .status()
            .unwrap();
        assert!(status.success());
        let version = media.version().id;
        let _saved = archive
            .create_item(
                channel,
                &item,
                Some(&media),
                &[],
                &mut lock(&library.workspace),
            )
            .unwrap();
        let entry = &archive.catalog().items[&item.id()];
        let file = archive
            .root()
            .join(&entry.folder)
            .join(entry.record.versions()[0].file_name());
        (item.id(), version, file)
    }

    #[test]
    fn a_loud_version_is_measured_once_and_turned_down() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let (item, version, file) = tone(&library, 4, "12dB");
        let first = gain(&library, item, version);
        assert!(first < 1.0, "{first}");
        // Kept in the Workspace, so the file is not read again.
        fs::remove_file(file).unwrap();
        assert_eq!(gain(&library, item, version), first);
    }

    #[test]
    fn a_quiet_version_is_never_turned_up() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let (item, version, _) = tone(&library, 4, "-30dB");
        assert_eq!(gain(&library, item, version), 1.0);
    }

    #[test]
    fn a_version_that_cannot_be_read_is_measured_again_later() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let (item, version, file) = tone(&library, 4, "12dB");
        let moved = file.with_extension("away");
        fs::rename(&file, &moved).unwrap();
        assert_eq!(gain(&library, item, version), 1.0);
        assert_eq!(lock(&library.workspace).loudness(version).unwrap(), None);
        fs::rename(&moved, &file).unwrap();
        assert!(gain(&library, item, version) < 1.0);
    }

    #[test]
    fn only_unfinished_items_of_ten_minutes_or_longer_resume() {
        assert_eq!(resume_at(Some(300.0), Some(599.0)), None);
        assert_eq!(resume_at(Some(300.0), Some(600.0)), Some(300.0));
        assert_eq!(resume_at(Some(300.0), Some(f64::NAN)), None);
        assert_eq!(resume_at(Some(300.0), None), None);
        assert_eq!(resume_at(None, Some(600.0)), None);
    }

    #[test]
    fn an_item_is_finished_at_95_percent_or_two_minutes_before_its_end() {
        // 95% comes first on a long item.
        assert_eq!(resume_at(Some(9_499.0), Some(10_000.0)), Some(9_499.0));
        assert_eq!(resume_at(Some(9_500.0), Some(10_000.0)), None);
        // Two minutes before the end come first on a short one.
        assert_eq!(resume_at(Some(1_079.0), Some(1_200.0)), Some(1_079.0));
        assert_eq!(resume_at(Some(1_080.0), Some(1_200.0)), None);
    }

    #[test]
    fn a_screenshot_is_named_by_title_and_time() {
        assert_eq!(
            screenshot_name("Song: \"Live\"?", 3723.9),
            "Song Live 1-02-03"
        );
        assert_eq!(screenshot_name(" ... ", 59.0), "Fermata 0-00-59");
        assert_eq!(screenshot_name("a\u{0}b/c", f64::NAN), "a b c 0-00-00");
        let long = "가".repeat(200);
        assert_eq!(screenshot_name(&long, 0.0).chars().count(), MOST_TITLE + 8);
    }

    #[test]
    fn a_screenshot_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let first = write_new(dir.path(), "Shot", b"one").unwrap();
        let second = write_new(dir.path(), "Shot", b"two").unwrap();
        assert_eq!(first.file_name().unwrap(), "Shot.png");
        assert_eq!(second.file_name().unwrap(), "Shot (2).png");
        assert_eq!(fs::read(first).unwrap(), b"one");
    }
}
