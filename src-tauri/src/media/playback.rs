//! What the in-app player keeps across plays: where each item stopped, how loud each version is,
//! and screenshots of the picture.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use fermata_core::archive::{ItemId, VersionId};
use fermata_core::loudness;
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

/// What a position at `seconds` of an item `length` seconds long means for its next play.
#[derive(Debug, PartialEq)]
enum Stop {
    /// Too short to resume.
    Short,
    /// The next play starts from the start.
    Finished,
    /// The next play starts here.
    At(f64),
}

fn stop(seconds: f64, length: f64) -> Stop {
    if length.is_nan() || length < RESUMED || !seconds.is_finite() {
        Stop::Short
    } else if seconds >= length * FINISHED_PART || length - seconds <= FINISHED_LEFT {
        Stop::Finished
    } else {
        Stop::At(seconds.max(0.0))
    }
}

/// Seconds of an item in its clock: a live item's whole bar, else its representative's file.
fn item_length(library: &Library, item: ItemId) -> Result<Option<f64>, String> {
    let (record, folder) = {
        let archive = lock(&library.archive);
        let entry = archive
            .catalog()
            .items
            .get(&item)
            .ok_or("the item is not in the Archive")?;
        (entry.record.clone(), archive.root().join(&entry.folder))
    };
    if let Some(program) = crate::promotion::program(library, &record, &folder) {
        return Ok(Some(program.length));
    }
    Ok(record
        .representative()
        .and_then(|version| crate::promotion::length(library, &folder, version)))
}

/// Where the watch page starts an item, in the item's clock. `None` starts it from its start.
#[tauri::command]
#[specta::specta]
pub async fn resume_position(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<Option<f64>, String> {
    blocking(opened, move |library| {
        lock(&library.workspace)
            .position(item)
            .map_err(|error| error.to_string())
    })
    .await
}

/// Keeps where playback of an item is, in the item's clock, for its next play.
#[tauri::command]
#[specta::specta]
pub async fn save_position(
    item: ItemId,
    seconds: f64,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    blocking(opened, move |library| save(&library, item, seconds)).await
}

fn save(library: &Library, item: ItemId, seconds: f64) -> Result<(), String> {
    // A length that cannot be read now, as while the Archive is away, keeps what was saved.
    let Some(length) = item_length(library, item)? else {
        return Ok(());
    };
    let mut workspace = lock(&library.workspace);
    match stop(seconds, length) {
        Stop::Short | Stop::Finished => workspace.clear_position(item),
        Stop::At(seconds) => workspace.set_position(item, seconds, jiff::Timestamp::now()),
    }
    .map_err(|error| error.to_string())
}

/// The factor on the person's volume that turns a loud version down to the target loudness.
/// Measures the version the first time any run asks, which reads its whole sound.
#[tauri::command]
#[specta::specta]
pub async fn version_gain(
    item: ItemId,
    version: VersionId,
    opened: State<'_, Opened>,
) -> Result<f64, String> {
    blocking(opened, move |library| Ok(gain(&library, item, version))).await
}

/// Versions being measured, so two asks for one version measure it once.
#[derive(Default)]
pub struct Measuring(Mutex<HashMap<VersionId, Arc<Mutex<()>>>>);

fn gain(library: &Library, item: ItemId, version: VersionId) -> f64 {
    let measured = || lock(&library.workspace).loudness(version).ok().flatten();
    if let Some(lufs) = measured() {
        return lufs.map_or(1.0, loudness::gain);
    }
    let turn = Arc::clone(lock(&library.measuring.0).entry(version).or_default());
    let _turn = lock(&turn);
    if let Some(lufs) = measured() {
        return lufs.map_or(1.0, loudness::gain);
    }
    let lufs = measure(library, item, version);
    lock(&library.measuring.0).remove(&version);
    lufs.flatten().map_or(1.0, loudness::gain)
}

/// Measures and keeps a version's loudness. `None` when it could not be read this time, which
/// keeps nothing, so a later play measures again.
fn measure(library: &Library, item: ItemId, version: VersionId) -> Option<Option<f64>> {
    let file = {
        let archive = lock(&library.archive);
        let entry = archive.catalog().items.get(&item)?;
        let found = (entry.record.versions().iter()).find(|found| found.id == version)?;
        archive.root().join(&entry.folder).join(found.file_name())
    };
    let tool = library.importer.as_ref().ok()?.tool();
    let lufs = tool.loudness(&file).ok()?;
    lock(&library.workspace).set_loudness(version, lufs).ok()?;
    Some(lufs)
}

/// Saves a PNG of the picture, given as base64, to `Pictures\Fermata`, named by the item's title
/// and the time in its clock. Returns the file's name.
#[tauri::command]
#[specta::specta]
pub async fn save_screenshot(
    title: String,
    seconds: f64,
    png: String,
    app: AppHandle,
) -> Result<String, String> {
    let pictures = app
        .path()
        .picture_dir()
        .map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = STANDARD.decode(png).map_err(|error| error.to_string())?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("the screenshot is not a PNG".to_owned());
        }
        let folder = pictures.join(SCREENSHOTS);
        fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        let path = write_new(&folder, &screenshot_name(&title, seconds), &bytes)?;
        Ok(path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default())
    })
    .await
    .map_err(|error| error.to_string())?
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
    fn a_position_is_kept_until_the_item_is_finished() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let (item, _, _) = tone(&library, 601, "0dB");
        let position = || lock(&library.workspace).position(item).unwrap();
        save(&library, item, 300.0).unwrap();
        assert_eq!(position(), Some(300.0));
        save(&library, item, 590.0).unwrap();
        assert_eq!(position(), None);
    }

    #[test]
    fn a_short_item_keeps_no_position() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let (item, _, _) = tone(&library, 30, "0dB");
        save(&library, item, 10.0).unwrap();
        assert_eq!(lock(&library.workspace).position(item).unwrap(), None);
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
    fn a_quiet_version_is_never_turned_up_and_a_missing_one_is_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let (item, version, file) = tone(&library, 4, "-30dB");
        let (_, missing, gone) = tone(&library, 4, "12dB");
        assert_eq!(gain(&library, item, version), 1.0);
        drop(file);
        fs::remove_file(gone).unwrap();
        assert_eq!(gain(&library, item, missing), 1.0);
        assert_eq!(lock(&library.workspace).loudness(missing).unwrap(), None);
    }

    #[test]
    fn only_items_of_ten_minutes_or_longer_resume() {
        assert_eq!(stop(300.0, 599.0), Stop::Short);
        assert_eq!(stop(300.0, 600.0), Stop::At(300.0));
        assert_eq!(stop(300.0, f64::NAN), Stop::Short);
    }

    #[test]
    fn an_item_is_finished_at_95_percent_or_two_minutes_before_its_end() {
        // 95% comes first on a long item.
        assert_eq!(stop(9_499.0, 10_000.0), Stop::At(9_499.0));
        assert_eq!(stop(9_500.0, 10_000.0), Stop::Finished);
        // Two minutes before the end come first on a short one.
        assert_eq!(stop(1_079.0, 1_200.0), Stop::At(1_079.0));
        assert_eq!(stop(1_080.0, 1_200.0), Stop::Finished);
        assert_eq!(stop(1_200.0, 1_200.0), Stop::Finished);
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
