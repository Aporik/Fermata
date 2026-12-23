//! Screenshots of the picture: PNGs in the person's Pictures, each linked in the Workspace to the
//! moment it shows.

use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use fermata_core::archive::{ItemId, VersionId};
use fermata_core::files;
use fermata_core::index::Moment;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager, State};

use super::{Library, Opened, blocking, lock};
use crate::channels::thumbnail;

/// The folder under the person's Pictures that screenshots go to.
const FOLDER: &str = "Fermata";
/// Most characters of an item's title in a screenshot's name.
const MOST_TITLE: usize = 80;
/// Pixels a small picture is tall at most, twice what a row of `내 기록` shows.
const SMALL: u32 = 440;
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Where screenshots go.
pub(crate) fn folder(app: &AppHandle) -> Result<PathBuf, String> {
    let pictures = app.path().picture_dir();
    Ok(pictures.map_err(|error| error.to_string())?.join(FOLDER))
}

/// Saves a PNG of the picture, given as base64, to `Pictures\Fermata`, named by the item's title
/// and `seconds`. Those count on the item's clock, or in `version` where it played alone. Returns
/// whether the Workspace now links the file to that moment. The file stays either way.
#[tauri::command]
#[specta::specta]
pub async fn save_screenshot(
    item: ItemId,
    version: Option<VersionId>,
    seconds: f64,
    png: String,
    opened: State<'_, Opened>,
    app: AppHandle,
) -> Result<bool, String> {
    let folder = folder(&app)?;
    blocking(opened, move |library| {
        let bytes = STANDARD.decode(png).map_err(|error| error.to_string())?;
        let moment = Moment {
            item,
            version,
            seconds,
        };
        save(&library, &folder, moment, &bytes)
    })
    .await
}

pub(crate) fn save(
    library: &Library,
    folder: &Path,
    moment: Moment,
    bytes: &[u8],
) -> Result<bool, String> {
    if !bytes.starts_with(SIGNATURE) {
        return Err("the screenshot is not a PNG".to_owned());
    }
    let title = (lock(&library.archive).catalog().items.get(&moment.item))
        .map(|entry| entry.record.title.clone())
        .unwrap_or_default();
    let seconds = if moment.seconds.is_finite() {
        moment.seconds.max(0.0)
    } else {
        0.0
    };
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let path = write_new(folder, &file_name(&title, seconds), bytes)?;
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    let linked = lock(&library.workspace).add_screenshot(&file, Moment { seconds, ..moment });
    if let Err(error) = &linked {
        eprintln!("screenshots: {error}");
    }
    Ok(linked.is_ok())
}

/// The PNG of the screenshot `id`, as the Workspace links it.
pub(crate) fn image(library: &Library, folder: &Path, id: &str) -> Option<(Vec<u8>, &'static str)> {
    let bytes = fs::read(file(library, folder, id)?).ok()?;
    (bytes.starts_with(SIGNATURE)).then_some((bytes, "image/png"))
}

/// The same picture as a small JPEG, which the Workspace's cache keeps until the PNG changes.
pub(crate) fn small(library: &Library, folder: &Path, id: &str) -> Option<(Vec<u8>, &'static str)> {
    let png = file(library, folder, id)?;
    let (_, changed) = times(&fs::metadata(&png).ok()?)?;
    let key = format!("screenshot-{id}-{changed}");
    thumbnail::made(library, &key, |tool| tool.small(&png, SMALL))
}

fn file(library: &Library, folder: &Path, id: &str) -> Option<PathBuf> {
    let file = lock(&library.workspace).screenshot_file(id).ok()??;
    Some(folder.join(file))
}

/// Shows the PNGs of the screenshots `ids` in the file manager.
#[tauri::command]
#[specta::specta]
pub async fn reveal_screenshots(
    ids: Vec<String>,
    opened: State<'_, Opened>,
    app: AppHandle,
) -> Result<(), String> {
    let folder = folder(&app)?;
    blocking(opened, move |library| {
        let files: Vec<_> = (ids.iter())
            .filter_map(|id| file(&library, &folder, id))
            .filter(|file| file.is_file())
            .collect();
        if files.is_empty() {
            return Err("the screenshots are no longer in the folder".to_owned());
        }
        tauri_plugin_opener::reveal_items_in_dir(files).map_err(|error| error.to_string())
    })
    .await
}

/// Pixels of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// What the folder holds of a screenshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Picture {
    pub size: Size,
    /// When it was written.
    pub taken: Timestamp,
}

/// The size that a PNG had when it last changed, in milliseconds.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Measured {
    changed: i64,
    size: Size,
}

/// Threads that open PNGs. A virus scanner can hold each one for 10 ms the first time.
const READERS: usize = 8;

/// The PNGs that `folder` holds of `shots`, which are IDs with file names. Only a PNG that is new
/// or changed is opened, since the Workspace's cache keeps the sizes of the others.
pub(crate) fn pictures(
    library: &Library,
    folder: &Path,
    shots: &[(&str, &str)],
) -> HashMap<String, Picture> {
    let mut held: HashMap<String, Metadata> = (fs::read_dir(folder).into_iter().flatten())
        .flatten()
        .filter_map(|entry| {
            let about = entry.metadata().ok().filter(Metadata::is_file)?;
            Some((entry.file_name().to_string_lossy().to_lowercase(), about))
        })
        .collect();
    let cache = library.cache_dir.join("screenshots.json");
    let known: HashMap<String, Measured> = (fs::read(&cache).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();

    let mut found = HashMap::new();
    let mut sizes = HashMap::new();
    let mut unread = Vec::new();
    for &(id, file) in shots {
        let Some((taken, changed)) = held.remove(&file.to_lowercase()).as_ref().and_then(times)
        else {
            continue;
        };
        match known.get(id).filter(|known| known.changed == changed) {
            Some(&measured) => {
                sizes.insert(id.to_owned(), measured);
                found.insert(
                    id.to_owned(),
                    Picture {
                        size: measured.size,
                        taken,
                    },
                );
            }
            None => unread.push((id, folder.join(file), taken, changed)),
        }
    }
    if unread.is_empty() {
        return found;
    }
    let share = unread.len().div_ceil(READERS);
    let read: Vec<_> = thread::scope(|scope| {
        let readers: Vec<_> = (unread.chunks(share))
            .map(|share| {
                scope.spawn(move || {
                    (share.iter())
                        .filter_map(|(id, file, taken, changed)| {
                            Some((*id, size(file)?, *taken, *changed))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        (readers.into_iter())
            .flat_map(|reader| reader.join().unwrap_or_default())
            .collect()
    });
    for (id, size, taken, changed) in read {
        sizes.insert(id.to_owned(), Measured { changed, size });
        found.insert(id.to_owned(), Picture { size, taken });
    }
    if let Ok(bytes) = serde_json::to_vec(&sizes) {
        let _ = thumbnail::write(&cache, &bytes);
    }
    found
}

/// When a PNG was written, and when it last changed in milliseconds. A copy keeps the time of its
/// last change and an edited file the time it was made, so the earlier one tells.
fn times(about: &Metadata) -> Option<(Timestamp, i64)> {
    let changed = Timestamp::try_from(about.modified().ok()?).ok()?;
    let made = (about.created().ok()).and_then(|made| Timestamp::try_from(made).ok());
    let taken = made.map_or(changed, |made| made.min(changed));
    Some((taken, changed.as_millisecond()))
}

/// The size a PNG says at its start. `None` where `file` is not one.
fn size(file: &Path) -> Option<Size> {
    let mut head = [0; 24];
    fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
    let number =
        |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (width, height) = (number(16), number(20));
    (head.starts_with(SIGNATURE) && &head[12..16] == b"IHDR" && width > 0 && height > 0)
        .then_some(Size { width, height })
}

/// `<title> <h-mm-ss>`, with what Windows refuses in a file name taken out.
fn file_name(title: &str, seconds: f64) -> String {
    let title = files::stem(title, MOST_TITLE);
    let whole = seconds as u64;
    let (hours, minutes, rest) = (whole / 3600, whole / 60 % 60, whole % 60);
    format!("{title} {hours}-{minutes:02}-{rest:02}")
}

/// Writes `bytes` to `<name>.png` in `folder`, or `<name> (2).png` and on when that exists.
/// Never replaces a file.
fn write_new(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let (mut file, path) =
        files::claim_new(folder, name, "png").map_err(|error| error.to_string())?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error.to_string());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::channels::tests::open;

    /// A moment of an item the Archive does not hold, which names the PNG `Fermata`.
    fn moment(seconds: f64) -> Moment {
        Moment {
            item: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            version: None,
            seconds,
        }
    }

    #[test]
    fn a_screenshot_stays_when_its_link_fails() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let workspaces = dir.path().join("workspaces");
        let file = workspaces.join(format!("{}.sqlite", lock(&library.archive).id()));
        let db = rusqlite::Connection::open(file).unwrap();
        db.execute_batch("DROP TABLE screenshots").unwrap();
        assert_eq!(save(&library, &folder, moment(5.0), SIGNATURE), Ok(false));
        assert_eq!(
            fs::read(folder.join("Fermata 0-00-05.png")).unwrap(),
            SIGNATURE
        );
    }

    #[test]
    fn only_a_png_is_saved_and_an_unknown_time_counts_as_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        assert!(save(&library, &folder, moment(5.0), b"GIF89a").is_err());
        assert!(!folder.exists());
        for seconds in [f64::NAN, -3.0] {
            assert_eq!(
                save(&library, &folder, moment(seconds), SIGNATURE),
                Ok(true)
            );
        }
        let linked = lock(&library.workspace).screenshots().unwrap();
        let shown: Vec<_> = (linked.iter())
            .map(|one| (one.file.as_str(), one.moment.seconds))
            .collect();
        assert_eq!(
            shown,
            [
                ("Fermata 0-00-00 (2).png", 0.0),
                ("Fermata 0-00-00.png", 0.0)
            ]
        );
    }

    /// A PNG of one color, `size` as ffmpeg writes it.
    fn picture(folder: &Path, size: &str) -> Vec<u8> {
        let tools = crate::tools::bundled_folder();
        let ffmpeg = tools.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
        let file = folder.join("made.png");
        let status = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c=teal:s={size}"))
            .args(["-frames:v", "1"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(status.success());
        fs::read(file).unwrap()
    }

    /// Width and height in a JPEG's frame header.
    fn jpeg_size(jpeg: &[u8]) -> (u16, u16) {
        let at = (jpeg.windows(2).position(|two| two == [0xff, 0xc0])).unwrap();
        let number = |at: usize| u16::from_be_bytes([jpeg[at], jpeg[at + 1]]);
        (number(at + 7), number(at + 5))
    }

    #[test]
    fn a_small_picture_keeps_the_shape_and_is_never_larger() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        for (at, (shape, shown)) in [
            ("1920x1080", (782, 440)),
            ("1080x1920", (248, 440)),
            ("320x240", (320, 240)),
        ]
        .into_iter()
        .enumerate()
        {
            save(
                &library,
                &folder,
                moment(at as f64),
                &picture(dir.path(), shape),
            )
            .unwrap();
            let shot = lock(&library.workspace).screenshots().unwrap().remove(0);
            let (jpeg, mime) = small(&library, &folder, &shot.id).unwrap();
            assert_eq!((jpeg_size(&jpeg), mime), (shown, "image/jpeg"));
            let listed = [(shot.id.as_str(), shot.file.as_str())];
            // The second read answers from the cache.
            for _ in 0..2 {
                let Size { width, height } = pictures(&library, &folder, &listed)[&shot.id].size;
                assert_eq!(format!("{width}x{height}"), shape);
            }
            fs::remove_file(folder.join(&shot.file)).unwrap();
            assert!(small(&library, &folder, &shot.id).is_none());
        }
    }

    #[test]
    fn a_changed_picture_is_measured_again_and_a_file_that_is_no_png_is_not_one() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        save(
            &library,
            &folder,
            moment(1.0),
            &picture(dir.path(), "64x48"),
        )
        .unwrap();
        let shot = lock(&library.workspace).screenshots().unwrap().remove(0);
        let listed = [(shot.id.as_str(), shot.file.as_str())];
        let before = pictures(&library, &folder, &listed)[&shot.id];
        let replace = |bytes: &[u8], later: u64| {
            let path = folder.join(&shot.file);
            fs::write(&path, bytes).unwrap();
            let file = fs::File::options().write(true).open(path).unwrap();
            let changed = SystemTime::now() + Duration::from_secs(later);
            file.set_modified(changed).unwrap();
        };
        replace(&picture(dir.path(), "32x48"), 10);
        let after = pictures(&library, &folder, &listed)[&shot.id];
        assert_eq!((before.size.width, after.size.width), (64, 32));
        // An edit leaves it where it is in time.
        assert_eq!(before.taken, after.taken);
        replace(b"not a picture at all, only text", 20);
        assert!(pictures(&library, &folder, &listed).is_empty());
    }

    #[test]
    fn a_screenshot_is_named_by_title_and_time() {
        assert_eq!(file_name("Song: \"Live\"?", 3723.9), "Song Live 1-02-03");
        assert_eq!(file_name(" ... ", 59.0), "Fermata 0-00-59");
        assert_eq!(file_name("a\u{0}b/c", 0.0), "a b c 0-00-00");
        let long = "가".repeat(200);
        assert_eq!(file_name(&long, 0.0).chars().count(), MOST_TITLE + 8);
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
