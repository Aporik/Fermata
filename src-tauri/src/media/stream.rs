//! Serves one saved version's file to the app's own webview by version ID, in capped ranges.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use fermata_core::MediaKind;
use fermata_core::archive::{Archive, ChannelId, ItemId, Published, VersionId};
use fermata_core::channels::is_broadcast;
use fermata_core::index::resume_at;
use fermata_core::library::MediaState;
use fermata_core::timestamps;
use serde::Serialize;
use specta::Type;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{Manager, State, UriSchemeContext, UriSchemeResponder, Wry};

use super::{Library, Opened, blocking, lock};
use crate::promotion::ProgramDto;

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
    /// The representative version, served under [`SCHEME`]. `None` plays the item online.
    version: Option<VersionId>,
    /// The state of the representative version's file.
    media: MediaState,
    video: bool,
    /// The player can seek the file exactly. Otherwise it opens in the default player.
    seekable: bool,
    channel: Option<PlayableChannel>,
    published: Option<Published>,
    description: Option<String>,
    /// The item's clock across its versions, as a live item's bar of broadcast time, played
    /// version by version. Without one, `version` plays alone on its own clock.
    program: Option<ProgramDto>,
    /// Where playback starts, in the item's clock, from where the last play was. `None` starts it
    /// from its start.
    resume: Option<f64>,
    /// The YouTube video the item came from, which an embed plays.
    youtube: Option<String>,
    /// Seconds the online video lists, until an embed reports its own.
    duration: Option<f64>,
    /// The item is or was a live broadcast, which can have a chat replay.
    broadcast: bool,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlayableChannel {
    id: ChannelId,
    name: String,
}

/// The representative version of an item, or its clock across versions, for the in-app player.
/// Checks the timestamps of each file it plays when this run first plays it.
#[tauri::command]
#[specta::specta]
pub async fn playable_item(item: ItemId, opened: State<'_, Opened>) -> Result<Playable, String> {
    blocking(opened, move |library| playable(&library, item)).await
}

fn playable(library: &Library, item: ItemId) -> Result<Playable, String> {
    let (mut playable, record, folder) = {
        let archive = lock(&library.archive);
        let dates = lock(&library.workspace)
            .dates_of(&[item])
            .map_err(|e| e.to_string())?;
        let catalog = archive.catalog();
        let entry = catalog
            .items
            .get(&item)
            .ok_or("the item is not in the Archive")?;
        let record = &entry.record;
        let youtube = (record.youtube_source()).map(|source| source.id.clone());
        let representative = record.representative();
        if representative.is_none() && youtube.is_none() {
            return Err("the item has nothing to play".into());
        }
        let owner = catalog.channels.get(&entry.owner);
        let channel = owner.map(|channel| PlayableChannel {
            id: entry.owner,
            name: channel.record.name.clone(),
        });
        let playable = Playable {
            title: record.title.clone(),
            version: representative.map(|version| version.id),
            media: MediaState::of(entry),
            video: representative.is_none_or(|version| version.kind == MediaKind::Video),
            // Checked below, once the Archive is unlocked. An embed always seeks.
            seekable: representative.is_none(),
            channel,
            published: dates.of(record),
            description: record.description.clone(),
            program: None,
            resume: None,
            youtube,
            duration: record.duration.map(f64::from),
            broadcast: owner.is_some_and(|channel| is_broadcast(&channel.record, record)),
        };
        (playable, record.clone(), archive.root().join(&entry.folder))
    };
    let Some(representative) = playable.version else {
        return Ok(playable);
    };
    playable.program = crate::promotion::program(library, &record, &folder);
    let pieces = playable.program.iter().flat_map(|program| &program.pieces);
    let played: Vec<VersionId> = (pieces.flat_map(|piece| {
        [
            Some(piece.version),
            piece.sound.as_ref().map(|sound| sound.version),
        ]
    }))
    .flatten()
    .chain([representative])
    .collect();
    playable.seekable = (record.versions().iter())
        .filter(|version| played.contains(&version.id))
        .all(|version| seekable(library, version.id, &folder.join(version.file_name())));
    let length = match &playable.program {
        Some(program) => Some(program.length),
        None => (record.representative())
            .and_then(|version| crate::promotion::length(library, &folder, version)),
    };
    let position = lock(&library.workspace).position(item).ok().flatten();
    playable.resume = resume_at(position, length);
    Ok(playable)
}

/// Whether the in-app player can seek a version's file. A file that cannot be checked, as while
/// ffprobe is missing or the Archive is away, is tried in the app.
pub(crate) fn seekable(library: &Library, version: VersionId, file: &Path) -> bool {
    match library.last_facts(version, file) {
        Some(facts) => facts.seekable,
        // The container alone can show that a file ffprobe cannot read is broken.
        None => library.importer.is_err() || !matches!(timestamps::container(file), Ok(Some(_))),
    }
}

/// Only the main window loads Fermata's own pages. The sign-in window loads YouTube's.
fn served(webview: &str) -> bool {
    webview == "main"
}

fn serve(library: &Library, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let mut response = answer(library, request);
    // The player reads frames for screenshots, so every reply must be readable, an error or a
    // range past the end included. Only the main window is served at all.
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        header::HeaderValue::from_static("*"),
    );
    response
}

fn answer(library: &Library, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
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
pub(crate) fn locate(
    archive: &Archive,
    item: ItemId,
    id: VersionId,
) -> Option<(PathBuf, MediaKind)> {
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
    fermata_core::files::inside(path, root).unwrap_or(false)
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

    use fermata_core::archive::{DefectKind, Item, Live, Origin, Span};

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
        generated(path, 2, true, start);
    }

    /// Generated media of `seconds` starting `start` seconds into its clock: video with sound,
    /// or sound alone.
    fn generated(path: &Path, seconds: u32, video: bool, start: u32) {
        let ffmpeg =
            crate::tools::bundled_folder().join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
        let mut command = std::process::Command::new(ffmpeg);
        command.args(["-v", "error", "-y"]);
        if video {
            command.args(["-f", "lavfi", "-i"]);
            command.arg(format!("testsrc=duration={seconds}:size=64x48:rate=10"));
        }
        command.args(["-f", "lavfi", "-i"]);
        command.arg(format!("sine=duration={seconds}"));
        if video {
            command.args(["-c:v", "mpeg4"]);
        }
        let status = command
            .args(["-c:a", "aac", "-output_ts_offset", &start.to_string()])
            .args(["-f", "matroska"])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// Adds a generated version of `seconds` placed at broadcast `placed` to `item`, creating it.
    fn add_version(
        library: &Library,
        channel: ChannelId,
        item: &Item,
        version: (Origin, MediaKind, u32),
        placed: Option<(f64, Option<DefectKind>)>,
    ) -> VersionId {
        let (origin, kind, seconds) = version;
        let mut archive = lock(&library.archive);
        let mut media = archive.stage_media(kind, origin).unwrap();
        generated(media.path(), seconds, kind == MediaKind::Video, 0);
        if let Some((broadcast, defect)) = placed {
            media.set_map(vec![Span {
                at: 0.0,
                broadcast,
                length: f64::from(seconds),
                estimated: false,
            }]);
            if let Some(defect) = defect {
                media.set_defect(defect);
            }
        }
        let workspace = &mut lock(&library.workspace);
        let _saved = if archive.catalog().items.contains_key(&item.id()) {
            archive.update_item(item.id(), Some(&media), &[], workspace, |_| {})
        } else {
            archive.create_item(channel, item, Some(&media), &[], workspace)
        }
        .unwrap();
        media.version().id
    }

    #[test]
    fn a_redownload_placed_on_the_clock_plays_the_old_file_where_it_lacks_the_start() {
        use fermata_core::archive::{Download, Placement};

        let dir = tempfile::tempdir().unwrap();
        let library = open_library(&dir);
        let channel = registered(&library).id;
        let item = Item::new("Uploaded", None);
        let first = add_version(
            &library,
            channel,
            &item,
            (Origin::Download, MediaKind::Video, 20),
            None,
        );
        // Unplaced before anything is placed, then left out of the clock's program.
        let _unplaced = add_version(
            &library,
            channel,
            &item,
            (Origin::Download, MediaKind::Video, 5),
            None,
        );
        assert!(playable(&library, item.id()).unwrap().program.is_none());

        let later = {
            let mut archive = lock(&library.archive);
            let media = archive
                .stage_media(MediaKind::Video, Origin::Download)
                .unwrap();
            generated(media.path(), 18, true, 0);
            let download = Download {
                version: media.version().id,
                formats: "18".into(),
                size: 1,
                sha256: "0".repeat(64),
                at: jiff::Timestamp::UNIX_EPOCH,
            };
            // The redownload lacks the first 2 seconds, and its last 2 matched no sound.
            let placement = Placement {
                against: first,
                length: 20.0,
                map: vec![
                    Span {
                        at: 0.0,
                        broadcast: 2.0,
                        length: 16.0,
                        estimated: false,
                    },
                    Span {
                        at: 16.0,
                        broadcast: 18.0,
                        length: 2.0,
                        estimated: true,
                    },
                ],
                equivalent: true,
            };
            let workspace = &mut lock(&library.workspace);
            let _saved = archive
                .add_download(
                    item.id(),
                    &media,
                    &download,
                    Some(&placement),
                    &[],
                    workspace,
                    |_| {},
                )
                .unwrap();
            media.version().id
        };

        let found = playable(&library, item.id()).unwrap();
        assert_eq!(found.version, Some(later));
        let program = found.program.unwrap();
        let shown: Vec<_> = (program.pieces.iter())
            .map(|piece| (piece.start, piece.end, piece.version, piece.at))
            .collect();
        // Nothing plays twice after the clock's end.
        assert_eq!(
            shown,
            [
                (0.0, 2.0, first, 0.0),
                (2.0, 18.0, later, 0.0),
                (18.0, 20.0, first, 18.0)
            ]
        );
        assert_eq!(program.length, 20.0);
    }

    #[test]
    fn an_import_plays_in_place_of_a_recording_whose_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let library = open_library(&dir);
        let channel = registered(&library).id;
        let mut item = Item::new("Live", None);
        item.live = Some(Live::Settled);
        let version = (Origin::Recording, MediaKind::Video, 5);
        let recording = add_version(&library, channel, &item, version, Some((10.0, None)));
        let imported = {
            let mut archive = lock(&library.archive);
            let folder = archive.item_folder(item.id()).unwrap();
            let entry = &archive.catalog().items[&item.id()];
            let file = folder.join(entry.record.versions()[0].file_name());
            fs::rename(&file, folder.join("Mine.mkv")).unwrap();
            let media = (archive.stage_media(MediaKind::Video, Origin::Import)).unwrap();
            fs::copy(folder.join("Mine.mkv"), media.path()).unwrap();
            let workspace = &mut lock(&library.workspace);
            let _saved = archive
                .add_import(item.id(), &media, Some(5.0), &[], workspace, |_| {})
                .unwrap();
            media.version().id
        };
        assert_ne!(recording, imported);
        let found = playable(&library, item.id()).unwrap();
        assert_eq!(found.version, Some(imported));
        let program = found.program.unwrap();
        let pieces: Vec<_> = (program.pieces.iter())
            .map(|piece| (piece.version, piece.start, piece.at, piece.broadcast))
            .collect();
        assert_eq!(pieces, [(imported, 0.0, 0.0, 10.0)]);
    }

    #[test]
    fn a_live_bar_across_a_recording_excerpts_and_a_vod_plays_each_file() {
        let dir = tempfile::tempdir().unwrap();
        let library = open_library(&dir);
        let channel = registered(&library).id;
        let mut item = Item::new("Live", None);
        item.live = Some(Live::Provisional);
        let add = |version, placed| add_version(&library, channel, &item, version, placed);
        // The recording started 10 seconds into the broadcast, which the VOD's excerpt fills.
        let recording = add(
            (Origin::Recording, MediaKind::Video, 50),
            Some((10.0, None)),
        );
        let start = add((Origin::Excerpt, MediaKind::Video, 12), Some((0.0, None)));
        let silence = add(
            (Origin::Excerpt, MediaKind::Audio, 6),
            Some((30.0, Some(DefectKind::Silence))),
        );
        // No comparison placed the VOD, so it follows the broadcast's end.
        let vod = add((Origin::Vod, MediaKind::Video, 20), None);

        let found = playable(&library, item.id()).unwrap();
        assert!(found.seekable);
        assert_eq!(found.version, Some(recording));
        let program = found.program.unwrap();
        let shown: Vec<_> = (program.pieces.iter())
            .map(|piece| {
                let sound = piece.sound.as_ref().map(|sound| (sound.version, sound.at));
                (piece.start, piece.end, piece.version, piece.at, sound)
            })
            .collect();
        assert_eq!(
            shown[..4],
            [
                (0.0, 12.0, start, 0.0, None),
                (12.0, 30.0, recording, 2.0, None),
                (30.0, 36.0, recording, 20.0, Some((silence, 0.0))),
                (36.0, 60.0, recording, 26.0, None),
            ]
        );
        // The VOD's length is the file's, as ffprobe reads it.
        let (from, end, version, at, sound) = shown[4];
        assert_eq!((from, version, at, sound), (60.0, vod, 0.0, None));
        assert!((end - 80.0).abs() < 0.1, "{end}");
        assert_eq!(shown.len(), 5);
        assert_eq!(program.length, end);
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
    fn playback_resumes_where_it_was_until_the_item_is_finished() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, _) = saved_with(&dir, |path| clip(path, 0));
        let (item, version) = id.split_once('/').unwrap();
        let item: ItemId = item.parse().unwrap();
        playable(&library, item).unwrap();
        // Read as twenty minutes long, without encoding them.
        let version: VersionId = version.parse().unwrap();
        (lock(&library.probed).get_mut(&version).unwrap())
            .facts
            .length = Some(1200.0);
        let resume = |seconds| {
            lock(&library.workspace)
                .set_position(item, seconds)
                .unwrap();
            playable(&library, item).unwrap().resume
        };
        assert_eq!(playable(&library, item).unwrap().resume, None);
        assert_eq!(resume(300.0), Some(300.0));
        assert_eq!(resume(1100.0), None);
    }

    #[test]
    fn a_version_that_starts_late_opens_elsewhere_also_once_its_file_is_away() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, path) = saved_with(&dir, |path| clip(path, 100));
        let item = item_of(&id);
        assert!(!playable(&library, item).unwrap().seekable);
        fs::remove_file(&path).unwrap();
        assert!(!playable(&library, item).unwrap().seekable);
    }

    #[test]
    fn a_broken_file_that_ffprobe_cannot_read_opens_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        // Matroska cut inside its header.
        let cut = [0x1A, 0x45, 0xDF, 0xA3, 0x9F];
        let (library, id, _) = saved_with(&dir, |path| fs::write(path, cut).unwrap());
        assert!(!playable(&library, item_of(&id)).unwrap().seekable);
        assert!(lock(&library.probed).is_empty());
    }

    #[test]
    fn one_probe_answers_the_player_and_the_jobs_until_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, path) = saved_with(&dir, |path| generated(path, 2, true, 0));
        let (item, version) = id.split_once('/').unwrap();
        let version: VersionId = version.parse().unwrap();
        assert!(playable(&library, item.parse().unwrap()).unwrap().seekable);
        // A length no file has shows that the later callers do not read the file.
        (lock(&library.probed).get_mut(&version).unwrap())
            .facts
            .length = Some(1200.0);
        let known = library.facts(version, &path).unwrap();
        assert_eq!((known.length, known.sound), (Some(1200.0), true));

        generated(&path, 5, true, 100);
        let changed = library.facts(version, &path).unwrap();
        assert!(!changed.seekable);
        assert!(changed.length.unwrap() < 200.0, "{changed:?}");
        assert!(!playable(&library, item.parse().unwrap()).unwrap().seekable);

        // An away file has no facts now, but keeps the last answer for the player.
        fs::remove_file(&path).unwrap();
        assert_eq!(library.facts(version, &path), None);
        assert_eq!(library.last_facts(version, &path), Some(changed));
    }

    #[test]
    fn a_file_that_cannot_be_checked_is_tried_in_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, _) = saved(&dir);
        assert!(playable(&library, item_of(&id)).unwrap().seekable);
        assert!(lock(&library.probed).is_empty());
    }

    #[test]
    fn only_the_main_webview_is_served() {
        assert!(served("main"));
        for other in ["", "youtube-sign-in", "youtube-player", "Main"] {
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
    fn the_player_may_read_every_reply() {
        let dir = tempfile::tempdir().unwrap();
        let (library, id, path) = saved(&dir);
        let allowed = |response: Response<Vec<u8>>| {
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN] == "*"
        };
        assert!(allowed(serve(&library, &request(&id))));
        fs::remove_file(path).unwrap();
        assert!(allowed(serve(&library, &request(&id))));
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
