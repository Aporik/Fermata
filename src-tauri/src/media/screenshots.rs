//! Screenshots of the picture: PNGs in the person's Pictures, each linked in the Workspace to the
//! moment it shows.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use fermata_core::archive::{ItemId, VersionId};
use fermata_core::files;
use fermata_core::index::Moment;
use tauri::{AppHandle, Manager, State};

use super::{Library, Opened, blocking, lock};

/// The folder under the person's Pictures that screenshots go to.
const FOLDER: &str = "Fermata";
/// Most characters of an item's title in a screenshot's name.
const MOST_TITLE: usize = 80;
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
    let file = lock(&library.workspace).screenshot_file(id).ok()??;
    let bytes = fs::read(folder.join(file)).ok()?;
    (bytes.starts_with(SIGNATURE)).then_some((bytes, "image/png"))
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
