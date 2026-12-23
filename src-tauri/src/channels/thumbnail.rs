use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fermata_core::archive::ItemId;
use fermata_core::channels::{
    detect_image_mime, fetch_youtube_image, local_thumbnail_file, preferred_thumbnail,
    url_cache_key,
};
use fermata_core::import::MediaTool;
use tauri::http::{Request, Response};
use tauri::{Manager, UriSchemeContext, UriSchemeResponder, Wry};

use crate::clips;
use crate::media::{Library, Opened, lock, screenshots};

#[cfg_attr(test, expect(dead_code, reason = "only registered by the app"))]
pub fn handle(
    ctx: UriSchemeContext<'_, Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let shot = request.uri().path().strip_prefix("/screenshot/");
        let image = app.try_state::<Opened>().and_then(|opened| {
            let library = opened.as_deref().ok()?;
            let Some(shot) = shot else {
                return resolve(library, request.uri().path());
            };
            let folder = screenshots::folder(&app).ok()?;
            match shot.strip_suffix("/small") {
                Some(id) => screenshots::small(library, &folder, id),
                None => screenshots::image(library, &folder, shot),
            }
        });
        let mut response = Response::builder();
        if shot.is_some() {
            // The page copies one to the clipboard through a canvas, which has to read it.
            response = response.header("Access-Control-Allow-Origin", "*");
        }
        let response = match image {
            Some((bytes, mime)) => response
                .header("Content-Type", mime)
                .header("Cache-Control", "public, max-age=86400")
                .body(bytes),
            None => response.status(404).body(Vec::new()),
        };
        responder.respond(response.expect("valid thumbnail response"));
    });
}

fn read_image(path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let bytes = fs::read(path).ok()?;
    let mime = detect_image_mime(&bytes)?;
    Some((bytes, mime))
}

/// A post image under `/post/`, a channel's avatar under `/channel/`, a picture of its chat under
/// `/chat/`, or a frame of a clip under `/clip/`. Else an item's own thumbnail, else its cached or
/// fetched YouTube one, else a frame of its representative video, which only the Workspace cache
/// keeps.
fn resolve(library: &Library, path: &str) -> Option<(Vec<u8>, &'static str)> {
    if let Some(post) = path.strip_prefix("/post/") {
        return super::posts::image(library, post);
    }
    if let Some(channel) = path.strip_prefix("/channel/") {
        let id = channel.parse().ok()?;
        let path = {
            let archive = lock(&library.archive);
            let entry = archive.catalog().channels.get(&id)?;
            let folder = archive.root().join(&entry.folder);
            folder.join(&entry.avatar.as_ref()?.file)
        };
        return read_image(&path);
    }
    if let Some(picture) = path.strip_prefix("/chat/") {
        let (channel, file) = picture.split_once('/')?;
        let path = lock(&library.archive).chat_picture_file(channel.parse().ok()?, file)?;
        return read_image(&path);
    }
    if let Some(clip) = path.strip_prefix("/clip/") {
        let (item, clip) = clip.split_once('/')?;
        return clips::still(library, item.parse().ok()?, clip.parse().ok()?);
    }
    let id = path.strip_prefix('/')?.parse::<ItemId>().ok()?;
    let (local, url, video) = {
        let archive = lock(&library.archive);
        let entry = archive.catalog().items.get(&id)?;
        let folder = archive.root().join(&entry.folder);
        let local = local_thumbnail_file(&entry.record).map(|file| folder.join(file));
        let video = (entry.record.representative())
            .filter(|version| !version.file_name().ends_with(".mka"))
            .map(|version| (version.id, folder.join(version.file_name())));
        (
            local,
            preferred_thumbnail(&entry.record).map(str::to_owned),
            video,
        )
    };
    if let Some(image) = local.as_deref().and_then(read_image) {
        return Some(image);
    }
    if let Some(image) = url.and_then(|url| cached(library, &url_cache_key(&url), &url)) {
        return Some(image);
    }
    let (version, file) = video?;
    made(library, &format!("frame-{version}"), |tool| {
        tool.still(&file)
    })
}

/// ffmpeg runs of [`made`] at a time. A screen asks for dozens at once.
const AT_ONCE: usize = 4;

/// The image under `key` in the Workspace's cache, or as `make` makes it, which the cache keeps.
pub(crate) fn made(
    library: &Library,
    key: &str,
    make: impl FnOnce(&MediaTool) -> Option<Vec<u8>>,
) -> Option<(Vec<u8>, &'static str)> {
    static RUNNING: Mutex<usize> = Mutex::new(0);
    static ENDED: Condvar = Condvar::new();
    let cache = library.cache_dir.join("thumbnails").join(key);
    if let Some(image) = read_image(&cache) {
        return Some(image);
    }
    let tool = library.importer.as_ref().ok()?.tool();
    let mut running = lock(&RUNNING);
    while *running >= AT_ONCE {
        running = ENDED.wait(running).unwrap_or_else(PoisonError::into_inner);
    }
    *running += 1;
    drop(running);
    let image = make(tool);
    *lock(&RUNNING) -= 1;
    ENDED.notify_one();
    let image = image?;
    let mime = detect_image_mime(&image)?;
    let _ = write(&cache, &image);
    Some((image, mime))
}

/// The image of `url` from the Workspace's cache under `key`, or fetched into it.
pub(super) fn cached(library: &Library, key: &str, url: &str) -> Option<(Vec<u8>, &'static str)> {
    let cache = library.cache_dir.join("thumbnails").join(key);
    if let Some(image) = read_image(&cache) {
        return Some(image);
    }
    let image = fetch(url)?;
    let _ = write(&cache, &image.0);
    Some(image)
}

/// Fetches `url`, unless a fetch failed without an answer in the last minute. Offline, each
/// fetch waits out its timeout, and the WebView queues every other thumbnail behind it.
fn fetch(url: &str) -> Option<(Vec<u8>, &'static str)> {
    static UNREACHABLE: Mutex<Option<Instant>> = Mutex::new(None);
    if lock(&UNREACHABLE).is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
        return None;
    }
    fetch_youtube_image(url)
        .inspect_err(|error| {
            // Only these reached no server. A status code, a refused URL, or an image too large
            // concerns that one image.
            let transport = ["io:", "timeout:", "host not found", "connection failed"];
            if transport.iter().any(|cause| error.starts_with(cause)) {
                *lock(&UNREACHABLE) = Some(Instant::now());
            }
        })
        .ok()
}

/// Puts `bytes` at `path` in the Workspace's cache whole or not at all.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    if let Err(err) = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path)) {
        let _ = fs::remove_file(temp);
        if err.kind() != io::ErrorKind::AlreadyExists {
            return Err(err);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::tests::{open, registered};
    use fermata_core::archive::{Attachment, AttachmentKind, Item};

    #[test]
    fn archive_thumbnail_precedes_the_offline_cache() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let channel = registered(&library);
        let mut item = Item::new("Video", None);
        let url = "https://offline.invalid/a";
        item.thumbnails.push(url.into());
        let path = format!("/{}", item.id());
        let file = {
            let mut archive = lock(&library.archive);
            let attachment = archive
                .stage_attachment(Attachment {
                    file: "thumbnail.png".into(),
                    kind: AttachmentKind::Thumbnail,
                    chat: None,
                })
                .unwrap();
            fs::write(attachment.path(), b"\x89PNGlocal").unwrap();
            let _saved = archive
                .create_item(
                    channel.id,
                    &item,
                    None,
                    &[attachment],
                    &mut lock(&library.workspace),
                )
                .unwrap();
            archive
                .root()
                .join(&archive.catalog().items[&item.id()].folder)
                .join("thumbnail.png")
        };
        let cache = library
            .cache_dir
            .join("thumbnails")
            .join(url_cache_key(url));
        write(&cache, b"\xff\xd8\xffcached").unwrap();
        let id = item.id();
        assert_eq!(
            resolve(&library, &path),
            Some((b"\x89PNGlocal".to_vec(), "image/png"))
        );
        for invalid in [
            format!("/item/{id}"),
            format!("/item%2F{id}"),
            format!("/other/{id}"),
            format!("/{id}/more"),
            "/../".into(),
            "/item/not-an-id".into(),
            "/item/../".into(),
        ] {
            assert!(resolve(&library, &invalid).is_none());
        }
        fs::remove_file(file).unwrap();
        assert_eq!(
            resolve(&library, &path),
            Some((b"\xff\xd8\xffcached".to_vec(), "image/jpeg"))
        );
        fs::write(cache, b"<html>").unwrap();
        assert!(resolve(&library, &path).is_none());
    }
}
