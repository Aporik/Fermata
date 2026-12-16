use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use fermata_core::channels::{
    detect_image_mime, fetch_youtube_image, local_thumbnail_file, parse_item_id,
    preferred_thumbnail, url_cache_key,
};
use tauri::http::{Request, Response};
use tauri::{Manager, UriSchemeContext, UriSchemeResponder, Wry};

use crate::media::{Library, Opened, lock};

#[cfg_attr(test, expect(dead_code, reason = "only registered by the app"))]
pub fn handle(
    ctx: UriSchemeContext<'_, Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let opened = app.state::<Opened>();
        let image = opened
            .as_deref()
            .ok()
            .and_then(|library| resolve(library, request.uri().path()));
        let response = match image {
            Some((bytes, mime)) => Response::builder()
                .header("Content-Type", mime)
                .header("Cache-Control", "public, max-age=86400")
                .body(bytes),
            None => Response::builder().status(404).body(Vec::new()),
        };
        responder.respond(response.expect("valid thumbnail response"));
    });
}

fn read_image(path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let bytes = fs::read(path).ok()?;
    let mime = detect_image_mime(&bytes)?;
    Some((bytes, mime))
}

fn resolve(library: &Library, path: &str) -> Option<(Vec<u8>, &'static str)> {
    let id = parse_item_id(
        path.strip_prefix("/item/")
            .or_else(|| path.strip_prefix("/item%2F"))
            .or_else(|| path.strip_prefix('/'))?,
    )?;
    let (local, url) = {
        let archive = lock(&library.archive);
        let entry = archive.catalog().items.get(&id)?;
        let local = local_thumbnail_file(&entry.record)
            .map(|file| archive.root().join(&entry.folder).join(file));
        (local, preferred_thumbnail(&entry.record).map(str::to_owned))
    };
    if let Some(image) = local.as_deref().and_then(read_image) {
        return Some(image);
    }
    let url = url?;
    let cache = library
        .cache_dir
        .join("thumbnails")
        .join(url_cache_key(&url));
    if let Some(image) = read_image(&cache) {
        return Some(image);
    }
    let image = fetch_youtube_image(&url).ok()?;
    let _ = cache_image(&cache, &image.0);
    Some(image)
}

fn cache_image(path: &Path, bytes: &[u8]) -> io::Result<()> {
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
        let path = format!("/item/{}", item.id());
        let file = {
            let mut archive = lock(&library.archive);
            let attachment = archive
                .stage_attachment(Attachment {
                    file: "thumbnail.png".into(),
                    kind: AttachmentKind::Thumbnail,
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
        cache_image(&cache, b"\xff\xd8\xffcached").unwrap();
        let id = item.id();
        for valid in [path.clone(), format!("/{id}"), format!("/item%2F{id}")] {
            assert_eq!(
                resolve(&library, &valid),
                Some((b"\x89PNGlocal".to_vec(), "image/png"))
            );
        }
        for invalid in [
            format!("/other/{id}"),
            format!("/{id}/more"),
            format!("{path}/more"),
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
