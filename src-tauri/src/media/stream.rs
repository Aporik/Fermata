//! Serves one saved version's file to the app's own webview by version ID, in capped ranges.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use fermata_core::MediaKind;
use fermata_core::archive::{Archive, ChannelId, ItemId, Published, VersionId};
use serde::Serialize;
use specta::Type;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{Manager, State, UriSchemeContext, UriSchemeResponder, Wry};

use super::{Library, Opened, blocking, lock};

#[cfg_attr(test, expect(dead_code, reason = "only registered by the app"))]
pub const SCHEME: &str = "media";
/// Most bytes one reply carries, so a seek never waits on a whole file.
const CAP: u64 = 4 * 1024 * 1024;

#[cfg_attr(test, expect(dead_code, reason = "only registered by the app"))]
pub fn handle(
    ctx: UriSchemeContext<'_, Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    if !served(ctx.webview_label()) {
        responder.respond(empty(StatusCode::FORBIDDEN));
        return;
    }
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let response = match app.try_state::<Opened>() {
            Some(opened) => match opened.as_deref() {
                Ok(library) => serve(library, &request),
                Err(_) => empty(StatusCode::SERVICE_UNAVAILABLE),
            },
            None => empty(StatusCode::SERVICE_UNAVAILABLE),
        };
        responder.respond(response);
    });
}

/// What the in-app player plays for an item, and what the watch page shows beside it.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Playable {
    title: String,
    /// The representative version, served under [`SCHEME`].
    version: VersionId,
    video: bool,
    /// The player can seek the file exactly. Otherwise it opens in the default player.
    seekable: bool,
    channel: Option<PlayableChannel>,
    published: Option<Published>,
    description: Option<String>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlayableChannel {
    id: ChannelId,
    name: String,
}

/// The representative version of an item, for the in-app player. Checks the file's timestamps
/// when this run first plays the version.
#[tauri::command]
#[specta::specta]
pub async fn playable_item(item: ItemId, opened: State<'_, Opened>) -> Result<Playable, String> {
    blocking(opened, move |library| playable(&library, item)).await
}

fn playable(library: &Library, item: ItemId) -> Result<Playable, String> {
    let (mut playable, file) = {
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = catalog
            .items
            .get(&item)
            .ok_or("the item is not in the Archive")?;
        let record = &entry.record;
        let version = record.representative().ok_or("the item has no media")?;
        let channel = catalog
            .channels
            .get(&entry.owner)
            .map(|channel| PlayableChannel {
                id: entry.owner,
                name: channel.record.name.clone(),
            });
        let file = archive.root().join(&entry.folder).join(version.file_name());
        let playable = Playable {
            title: record.title.clone(),
            version: version.id,
            video: version.kind == MediaKind::Video,
            // Checked below, once the Archive is unlocked.
            seekable: false,
            channel,
            published: record.published.clone(),
            description: record.description.clone(),
        };
        (playable, file)
    };
    playable.seekable = seekable(library, playable.version, &file);
    Ok(playable)
}

/// Whether the in-app player can seek a version's file, checked once per run. A file that
/// cannot be checked, as while ffprobe is missing or the Archive is away, is tried in the app.
fn seekable(library: &Library, version: VersionId, file: &Path) -> bool {
    if let Some(&known) = lock(&library.seekable).get(&version) {
        return known;
    }
    let Ok(importer) = &library.importer else {
        return true;
    };
    match importer.tool().timestamps(file) {
        Ok(defect) => {
            let seekable = defect.is_none();
            lock(&library.seekable).insert(version, seekable);
            seekable
        }
        Err(_) => true,
    }
}

/// Only the main window loads Fermata's own pages. The sign-in window loads YouTube's.
fn served(webview: &str) -> bool {
    webview == "main"
}

fn serve(library: &Library, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let Some((item, version)) = request
        .uri()
        .path()
        .strip_prefix('/')
        .and_then(|path| path.split_once('/'))
        .and_then(|(item, version)| Some((item.parse().ok()?, version.parse().ok()?)))
    else {
        return empty(StatusCode::NOT_FOUND);
    };
    if !library.connected() {
        return empty(StatusCode::SERVICE_UNAVAILABLE);
    }
    let found = {
        let archive = lock(&library.archive);
        locate(&archive, item, version).map(|(path, kind)| (archive.root().to_owned(), path, kind))
    };
    let Some((root, path, kind)) = found else {
        return empty(StatusCode::NOT_FOUND);
    };
    if !inside(&root, &path) {
        return empty(StatusCode::NOT_FOUND);
    }
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    match open(&path) {
        Some((file, length)) => reply(file, length, range, mime(kind)),
        None => empty(StatusCode::NOT_FOUND),
    }
}

/// The file of version `id` of `item` and its kind, through the Archive's records only.
fn locate(archive: &Archive, item: ItemId, id: VersionId) -> Option<(PathBuf, MediaKind)> {
    let entry = archive.catalog().items.get(&item)?;
    let version = entry
        .record
        .versions()
        .iter()
        .find(|version| version.id == id)?;
    let path = archive.root().join(&entry.folder).join(version.file_name());
    Some((path, version.kind))
}

/// Opens `path` only if it is a regular file, not a link, that resolves inside its Archive.
fn open(path: &Path) -> Option<(File, u64)> {
    if !path.symlink_metadata().ok()?.file_type().is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    metadata.is_file().then_some((file, metadata.len()))
}

/// Checks that `path` resolves inside `root`.
fn inside(root: &Path, path: &Path) -> bool {
    match (root.canonicalize(), path.canonicalize()) {
        (Ok(root), Ok(path)) => path.starts_with(root),
        _ => false,
    }
}

fn mime(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Video => "video/x-matroska",
        MediaKind::Audio => "audio/x-matroska",
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Wanted {
    /// No usable Range header.
    Whole,
    /// First and last byte, inclusive, already clamped to the file.
    Bytes(u64, u64),
    Unsatisfiable,
}

/// Reads one `bytes=` range. A malformed or multiple range counts as none, which RFC 9110 allows.
fn wanted(header: Option<&str>, length: u64) -> Wanted {
    let Some(spec) = header.and_then(|value| value.trim().strip_prefix("bytes=")) else {
        return Wanted::Whole;
    };
    if spec.contains(',') {
        return Wanted::Whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else {
        return Wanted::Whole;
    };
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        let Ok(suffix) = last.parse::<u64>() else {
            return Wanted::Whole;
        };
        if suffix == 0 || length == 0 {
            return Wanted::Unsatisfiable;
        }
        return Wanted::Bytes(length.saturating_sub(suffix), length - 1);
    }
    let Ok(first) = first.parse::<u64>() else {
        return Wanted::Whole;
    };
    let last = if last.is_empty() {
        u64::MAX
    } else {
        match last.parse::<u64>() {
            Ok(last) if last >= first => last,
            _ => return Wanted::Whole,
        }
    };
    if first >= length {
        return Wanted::Unsatisfiable;
    }
    Wanted::Bytes(first, last.min(length - 1))
}

fn reply<F: Read + Seek>(
    mut file: F,
    length: u64,
    range: Option<&str>,
    mime: &str,
) -> Response<Vec<u8>> {
    let (first, last, partial) = match wanted(range, length) {
        Wanted::Unsatisfiable => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{length}"))
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Vec::new())
                .expect("valid range reply");
        }
        Wanted::Whole if length == 0 => {
            return Response::builder()
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Vec::new())
                .expect("valid empty reply");
        }
        Wanted::Whole => (0, length - 1, length > CAP),
        Wanted::Bytes(first, last) => (first, last, true),
    };
    let last = last.min(first + CAP - 1);
    let mut body = Vec::new();
    let read = file
        .seek(SeekFrom::Start(first))
        .and_then(|_| file.by_ref().take(last - first + 1).read_to_end(&mut body));
    if read.is_err() || body.len() as u64 != last - first + 1 {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    }
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store");
    let builder = if partial {
        builder.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!("bytes {first}-{last}/{length}"),
        )
    } else {
        builder.status(StatusCode::OK)
    };
    builder.body(body).expect("valid media reply")
}

fn empty(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .body(Vec::new())
        .expect("valid empty reply")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use fermata_core::archive::{Item, Origin};

    use super::*;
    use crate::channels::tests::{open as open_library, registered};

    const MIME: &str = "video/x-matroska";

    fn bytes(length: usize) -> Vec<u8> {
        (0..length).map(|at| (at % 251) as u8).collect()
    }

    fn range(response: &Response<Vec<u8>>) -> Option<&str> {
        response
            .headers()
            .get(header::CONTENT_RANGE)
            .map(|value| value.to_str().unwrap())
    }

    #[test]
    fn a_small_file_without_range_comes_whole() {
        let data = bytes(1000);
        let response = reply(Cursor::new(&data), 1000, None, MIME);
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.body(), &data);
        assert_eq!(range(&response), None);
    }

    #[test]
    fn a_large_file_without_range_is_capped() {
        let length = CAP as usize + 10;
        let response = reply(Cursor::new(bytes(length)), length as u64, None, MIME);
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body().len() as u64, CAP);
        assert_eq!(
            range(&response),
            Some(format!("bytes 0-{}/{length}", CAP - 1).as_str())
        );
    }

    #[test]
    fn open_ended_and_closed_ranges() {
        let data = bytes(1000);
        let response = reply(Cursor::new(&data), 1000, Some("bytes=990-"), MIME);
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body(), &data[990..]);
        assert_eq!(range(&response), Some("bytes 990-999/1000"));

        let response = reply(Cursor::new(&data), 1000, Some("bytes=10-19"), MIME);
        assert_eq!(response.body(), &data[10..20]);
        assert_eq!(range(&response), Some("bytes 10-19/1000"));

        let response = reply(Cursor::new(&data), 1000, Some("bytes=10-5000"), MIME);
        assert_eq!(range(&response), Some("bytes 10-999/1000"));
    }

    #[test]
    fn suffix_ranges() {
        let data = bytes(1000);
        let response = reply(Cursor::new(&data), 1000, Some("bytes=-100"), MIME);
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body(), &data[900..]);
        assert_eq!(range(&response), Some("bytes 900-999/1000"));

        let response = reply(Cursor::new(&data), 1000, Some("bytes=-5000"), MIME);
        assert_eq!(range(&response), Some("bytes 0-999/1000"));

        let response = reply(Cursor::new(&data), 1000, Some("bytes=-0"), MIME);
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    }

    #[test]
    fn a_range_past_the_end_is_unsatisfiable() {
        let response = reply(Cursor::new(bytes(1000)), 1000, Some("bytes=1000-"), MIME);
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(range(&response), Some("bytes */1000"));
        assert!(response.body().is_empty());
    }

    #[test]
    fn a_malformed_or_multiple_range_counts_as_none() {
        for header in ["bytes=a-b", "items=0-1", "bytes=5-1", "bytes=0-1,4-5"] {
            assert_eq!(wanted(Some(header), 1000), Wanted::Whole, "{header}");
        }
    }

    #[test]
    fn a_sparse_file_past_four_gib_streams_its_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sparse.mkv");
        let length = 5 * 1024 * 1024 * 1024_u64;
        let file = File::create(&path).unwrap();
        file.set_len(length).unwrap();
        drop(file);
        let (file, found) = open(&path).unwrap();
        assert_eq!(found, length);
        let response = reply(file, length, Some("bytes=4294967296-"), MIME);
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body().len() as u64, CAP);
        assert_eq!(
            range(&response),
            Some(format!("bytes 4294967296-{}/{length}", 4294967296 + CAP - 1).as_str())
        );
    }

    fn request(id: &str) -> Request<Vec<u8>> {
        Request::builder()
            .uri(format!("http://media.localhost/{id}"))
            .body(Vec::new())
            .unwrap()
    }

    /// An Archive with one saved video, and that version's ID and file.
    fn saved(dir: &tempfile::TempDir) -> (std::sync::Arc<Library>, String, PathBuf) {
        saved_with(dir, |path| fs::write(path, bytes(1000)).unwrap())
    }

    /// An Archive with one video that `write` saved, and that version's ID and file.
    fn saved_with(
        dir: &tempfile::TempDir,
        write: impl FnOnce(&Path),
    ) -> (std::sync::Arc<Library>, String, PathBuf) {
        let library = open_library(dir);
        let channel = registered(&library);
        let item = Item::new("Video", None);
        let mut archive = lock(&library.archive);
        let media = archive
            .stage_media(MediaKind::Video, Origin::Import)
            .unwrap();
        write(media.path());
        let id = media.version().id;
        let _saved = archive
            .create_item(
                channel.id,
                &item,
                Some(&media),
                &[],
                &mut lock(&library.workspace),
            )
            .unwrap();
        let (path, _) = locate(&archive, item.id(), id).unwrap();
        drop(archive);
        (library, format!("{}/{id}", item.id()), path)
    }

    #[test]
    fn a_saved_version_is_served_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, _) = saved(&dir);
        let response = serve(&library, &request(&id));
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.body(), &bytes(1000));
        assert_eq!(
            response.headers()[header::CONTENT_TYPE].to_str().unwrap(),
            MIME
        );
    }

    #[test]
    fn an_unknown_version_or_a_path_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let (library, saved_id, _) = saved(&dir);
        let (item, version) = saved_id.split_once('/').unwrap();
        let mut unknown = version.to_owned();
        let last = if unknown.ends_with('0') { "1" } else { "0" };
        unknown.replace_range(unknown.len() - 1.., last);
        assert!(unknown.parse::<VersionId>().is_ok());
        for id in [
            format!("{item}/{unknown}"),
            format!("{unknown}/{version}"),
            version.to_owned(),
            "..%2F..%2Fsecret".into(),
            "C:/Windows/win.ini".into(),
        ] {
            let response = serve(&library, &request(&id));
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{id}");
            assert!(response.body().is_empty());
        }
    }

    /// Two seconds of generated video with sound that starts `start` seconds into its clock.
    fn clip(path: &Path, start: u32) {
        let ffmpeg =
            crate::tools::bundled_folder().join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
        let status = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=duration=2:size=64x48:rate=10")
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=duration=2",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .args(["-output_ts_offset", &start.to_string(), "-f", "matroska"])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    fn item_of(id: &str) -> ItemId {
        id.split_once('/').unwrap().0.parse().unwrap()
    }

    #[test]
    fn a_version_that_starts_at_zero_plays_in_the_app_with_its_channel() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, _) = saved_with(&dir, |path| clip(path, 0));
        let found = playable(&library, item_of(&id)).unwrap();
        assert!(found.seekable);
        assert!(found.video);
        assert_eq!(found.title, "Video");
        assert!(found.channel.is_some());
    }

    #[test]
    fn a_version_that_starts_late_opens_elsewhere_and_is_checked_once() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, path) = saved_with(&dir, |path| clip(path, 100));
        let item = item_of(&id);
        assert!(!playable(&library, item).unwrap().seekable);
        // The answer holds for the run, since a version's file never changes.
        fs::remove_file(&path).unwrap();
        assert!(!playable(&library, item).unwrap().seekable);
    }

    #[test]
    fn a_file_that_cannot_be_checked_is_tried_in_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, _) = saved(&dir);
        assert!(playable(&library, item_of(&id)).unwrap().seekable);
        assert!(lock(&library.seekable).is_empty());
    }

    #[test]
    fn only_the_main_webview_is_served() {
        assert!(served("main"));
        for other in ["", "youtube-sign-in", "youtube-spike-watch", "Main"] {
            assert!(!served(other), "{other}");
        }
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, path) = saved(&dir);
        fs::remove_file(path).unwrap();
        let response = serve(&library, &request(&id));
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn a_folder_in_place_of_the_file_is_not_served() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, path) = saved(&dir);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let response = serve(&library, &request(&id));
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn a_disconnected_archive_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, _) = saved(&dir);
        let (root, archive) = {
            let archive = lock(&library.archive);
            (archive.root().to_owned(), archive.id())
        };
        drop(library);
        fs::rename(&root, dir.path().join("away")).unwrap();
        let library = Library::disconnected(&root, archive, &dir.path().join("workspaces"))
            .unwrap()
            .unwrap();
        let response = serve(&library, &request(&id));
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
