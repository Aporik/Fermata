//! Screenshots of the picture: PNGs in the person's Pictures, each linked in the Workspace to the
//! moment it shows.

use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use fermata_core::archive::{ItemId, VersionId};
use fermata_core::files;
use fermata_core::index::{Moment, Screenshot};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager, State, Window};
use windows::Win32::Foundation::HWND;

use super::{Library, Opened, blocking, cache, lock, shell};
use crate::recycle_bin::recycle;

/// The folder under the person's Pictures that screenshots go to.
const FOLDER: &str = "Fermata";
/// Most characters of an item's title in a screenshot's name.
const MOST_TITLE: usize = 80;
/// Pixels a small picture is tall at most, so the tallest row of `내 기록` is sharp at 150% scaling.
const SMALL: u32 = 600;
/// Starts the key of a small picture in the cache, before the screenshot's ID.
const SMALL_KEY: &str = "screenshot-";
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// How long after the page asks a drag of screenshots may start.
const LATE: Duration = Duration::from_millis(500);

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
    let key = format!("{SMALL_KEY}{id}-{changed}-{SMALL}");
    cache::made(library, &key, |tool| tool.small(&png, SMALL))
}

fn file(library: &Library, folder: &Path, id: &str) -> Option<PathBuf> {
    let file = lock(&library.workspace).screenshot_file(id).ok()??;
    Some(folder.join(file))
}

/// Shows the PNG of the screenshot `id` in the file manager.
#[tauri::command]
#[specta::specta]
pub async fn reveal_screenshot(
    id: String,
    opened: State<'_, Opened>,
    app: AppHandle,
) -> Result<(), String> {
    let folder = folder(&app)?;
    blocking(opened, move |library| {
        let file = (file(&library, &folder, &id).filter(|file| file.is_file()))
            .ok_or("the screenshot is no longer in the folder")?;
        tauri_plugin_opener::reveal_item_in_dir(file).map_err(|error| error.to_string())
    })
    .await
}

/// Lets the pointer carry copies of the PNGs of the screenshots `ids` to other programs while the
/// button that began the drag on the page stays down. Those no longer in the folder stay behind.
/// A drag that comes after [`LATE`] is dropped, since the button may be down for another press.
#[tauri::command]
#[specta::specta]
pub async fn drag_screenshots(
    ids: Vec<String>,
    opened: State<'_, Opened>,
    window: Window,
    app: AppHandle,
) -> Result<(), String> {
    let asked = Instant::now();
    let folder = folder(&app)?;
    let files = blocking(opened, move |library| {
        let there = ids.iter().filter_map(|id| file(&library, &folder, id));
        Ok(there.filter(|file| file.is_file()).collect::<Vec<_>>())
    })
    .await?;
    if files.is_empty() {
        return Err("the screenshots are no longer in the folder".to_owned());
    }
    let handle = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    let drag = move || {
        if asked.elapsed() > LATE {
            return;
        }
        if let Err(error) = shell::drag_files(HWND(handle as *mut _), &files) {
            eprintln!("screenshots: {error}");
        }
    };
    window
        .run_on_main_thread(drag)
        .map_err(|error| error.to_string())
}

/// Moves the PNGs of the screenshots `ids` to the Recycle Bin and forgets the screenshots. Returns
/// those that stay because their PNG could not be moved. One without its PNG is forgotten too.
#[tauri::command]
#[specta::specta]
pub async fn delete_screenshots(
    ids: Vec<String>,
    opened: State<'_, Opened>,
    app: AppHandle,
) -> Result<Vec<String>, String> {
    let folder = folder(&app)?;
    blocking(opened, move |library| {
        delete(&library, &folder, ids, recycle)
    })
    .await
}

pub(crate) fn delete(
    library: &Library,
    folder: &Path,
    ids: Vec<String>,
    recycle: impl Fn(&Path) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let shots = (lock(&library.workspace).screenshots()).map_err(|error| error.to_string())?;
    let owned: HashMap<_, _> = owners(&shots).collect();
    let clear = |id: &str| -> Result<(), String> {
        let Some(file) = owned.get(id).map(|file| folder.join(file)) else {
            return Ok(());
        };
        match size(&file) {
            Ok(Some(_)) => recycle(&file),
            Ok(None) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    };
    let (gone, kept): (Vec<_>, Vec<_>) = ids.into_iter().partition(|id| {
        let cleared = clear(id);
        if let Err(error) = &cleared {
            eprintln!("screenshots: {error}");
        }
        cleared.is_ok()
    });
    (lock(&library.workspace).remove_screenshots(&gone)).map_err(|error| error.to_string())?;
    cache::forget(library, |key| {
        (key.strip_prefix(SMALL_KEY)).is_some_and(|rest| gone.iter().any(|id| rest.starts_with(id)))
    });
    Ok(kept)
}

/// The ID and the file of each of `shots`, newest first, that its file belongs to. A name that the
/// person freed can name a later PNG, which then shows only its own moment.
fn owners(shots: &[Screenshot]) -> impl Iterator<Item = (&str, &str)> {
    let mut names = HashSet::new();
    (shots.iter())
        .filter(move |shot| names.insert(shot.file.to_lowercase()))
        .map(|shot| (shot.id.as_str(), shot.file.as_str()))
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

/// The PNGs that `folder` holds of `shots`, newest first, by the ID each belongs to. Only a PNG that
/// is new or changed is opened, since the Workspace's cache keeps the sizes of the others.
pub(crate) fn pictures(
    library: &Library,
    folder: &Path,
    shots: &[Screenshot],
) -> HashMap<String, Picture> {
    let held: HashMap<String, Metadata> = (fs::read_dir(folder).into_iter().flatten())
        .flatten()
        .filter_map(|entry| {
            let about = entry.metadata().ok().filter(Metadata::is_file)?;
            Some((entry.file_name().to_string_lossy().to_lowercase(), about))
        })
        .collect();
    let sizes = library.cache_dir.join("screenshots.json");
    let known: HashMap<String, Measured> = (fs::read(&sizes).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();

    let mut there = Vec::new();
    let mut unread = Vec::new();
    for (id, file) in owners(shots) {
        let Some((taken, changed)) = held.get(&file.to_lowercase()).and_then(times) else {
            continue;
        };
        match known.get(id).filter(|known| known.changed == changed) {
            Some(&measured) => there.push((id, measured, taken)),
            None => unread.push((id, folder.join(file), taken, changed)),
        }
    }
    let fresh = !unread.is_empty();
    let share = unread.len().div_ceil(READERS).max(1);
    thread::scope(|scope| {
        let readers: Vec<_> = (unread.chunks(share))
            .map(|share| {
                scope.spawn(move || {
                    let measured = share.iter().filter_map(|&(id, ref file, taken, changed)| {
                        let size = size(file).ok()??;
                        Some((id, Measured { changed, size }, taken))
                    });
                    measured.collect::<Vec<_>>()
                })
            })
            .collect();
        for reader in readers {
            there.extend(reader.join().unwrap_or_default());
        }
    });
    if fresh {
        let measured: HashMap<_, _> = there.iter().map(|&(id, known, _)| (id, known)).collect();
        if let Ok(bytes) = serde_json::to_vec(&measured) {
            let _ = cache::write(&sizes, &bytes);
        }
    }
    let picture =
        |(id, Measured { size, .. }, taken): (&str, _, _)| (id.to_owned(), Picture { size, taken });
    there.into_iter().map(picture).collect()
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
fn size(file: &Path) -> io::Result<Option<Size>> {
    let mut head = [0; 24];
    match fs::File::open(file)?.read_exact(&mut head) {
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        read => read?,
    }
    let number =
        |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (width, height) = (number(16), number(20));
    let png = head.starts_with(SIGNATURE) && &head[12..16] == b"IHDR" && width > 0 && height > 0;
    Ok(png.then_some(Size { width, height }))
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
            ("1920x1080", (1066, 600)),
            ("1080x1920", (338, 600)),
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
            let listed = [shot.clone()];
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
    fn deleting_moves_the_png_and_forgets_the_screenshot_and_its_small_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let png = picture(dir.path(), "64x48");
        for seconds in 0..4 {
            save(&library, &folder, moment(f64::from(seconds)), &png).unwrap();
        }
        let shots = lock(&library.workspace).screenshots().unwrap();
        let [stuck, lost, moved, left] = &shots[..] else {
            panic!("{shots:?}");
        };
        let small_ones = || {
            fs::read_dir(library.cache_dir.join("thumbnails"))
                .unwrap()
                .count()
        };
        small(&library, &folder, &moved.id).unwrap();
        small(&library, &folder, &left.id).unwrap();
        assert_eq!(small_ones(), 2);
        fs::remove_file(folder.join(&lost.file)).unwrap();

        let ids = [stuck, lost, moved].map(|shot| shot.id.clone()).to_vec();
        let kept = delete(&library, &folder, ids.clone(), |file| {
            let name = file.file_name().unwrap();
            if name == stuck.file.as_str() {
                return Err("in use".to_owned());
            }
            fs::rename(file, bin.join(name)).map_err(|error| error.to_string())
        });
        assert_eq!(kept, Ok(vec![stuck.id.clone()]));
        assert_eq!(
            lock(&library.workspace).screenshots().unwrap(),
            [stuck.clone(), left.clone()]
        );
        assert!(folder.join(&stuck.file).exists() && folder.join(&left.file).exists());
        assert!(!folder.join(&moved.file).exists());
        assert_eq!(fs::read(bin.join(&moved.file)).unwrap(), png);
        assert_eq!(small_ones(), 1);

        // The next try finishes, and asks nothing of what is gone.
        let kept = delete(&library, &folder, ids, |file| {
            assert_eq!(file, folder.join(&stuck.file));
            fs::remove_file(file).map_err(|error| error.to_string())
        });
        assert_eq!(kept, Ok(vec![]));
        assert_eq!(
            lock(&library.workspace).screenshots().unwrap(),
            std::slice::from_ref(left)
        );
    }

    #[test]
    fn deleting_a_screenshot_leaves_a_later_png_and_a_strangers_file_of_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let png = picture(dir.path(), "64x48");
        save(&library, &folder, moment(1.0), &png).unwrap();
        fs::remove_file(folder.join("Fermata 0-00-01.png")).unwrap();
        save(&library, &folder, moment(1.5), &png).unwrap();
        save(&library, &folder, moment(2.0), &png).unwrap();
        fs::write(folder.join("Fermata 0-00-02.png"), b"not a picture").unwrap();
        let shots = lock(&library.workspace).screenshots().unwrap();
        let [strange, later, earlier] = &shots[..] else {
            panic!("{shots:?}");
        };
        assert_eq!(later.file, earlier.file);

        let ids = vec![strange.id.clone(), earlier.id.clone()];
        let kept = delete(&library, &folder, ids, |file| {
            panic!("{} has to stay", file.display())
        });
        assert_eq!(kept, Ok(vec![]));
        assert_eq!(
            lock(&library.workspace).screenshots().unwrap(),
            std::slice::from_ref(later)
        );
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
        let listed = [shot.clone()];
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
