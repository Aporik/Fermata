//! Keeps each channel's `avatar.<ext>` at the image that its first source shows on YouTube.

use fermata_core::archive::{self, ChannelId, SourceId};
use fermata_core::channels::url_cache_key;

use super::thumbnail;
use crate::media::{Library, lock};

/// Saves the image at `url`, which a page of `source` named, and says whether it is a new one.
/// Only the first source counts, so a channel that links several keeps one face. An image is
/// fetched once, into the Workspace's cache, and one that cannot be fetched waits for the next
/// page.
pub(super) fn save(
    library: &Library,
    channel: ChannelId,
    source: &SourceId,
    url: &str,
) -> archive::Result<bool> {
    let first = {
        let archive = lock(&library.archive);
        (archive.catalog().channels.get(&channel))
            .is_some_and(|entry| entry.record.sources().first() == Some(source))
    };
    if !first {
        return Ok(false);
    }
    let Some((bytes, _)) = thumbnail::cached(library, &url_cache_key(image(url)), url) else {
        return Ok(false);
    };
    lock(&library.archive).save_avatar(channel, &bytes)
}

/// The part of an avatar's `url` that names the image. YouTube serves one image from several
/// hosts and with its size after `=`.
fn image(url: &str) -> &str {
    let path = url
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map_or(url, |(_, path)| path);
    path.split('=').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::channels::tests::{open, registered};

    #[test]
    fn an_avatar_is_saved_once_and_only_from_the_first_source() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        // The cache stands in for YouTube, under a key without host or size.
        let cache = library.cache_dir.join("thumbnails");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join(url_cache_key("ytc/first")), b"\xff\xd8\xfffirst").unwrap();
        let url = "https://yt3.googleusercontent.com/ytc/first=s900-c-k-c0x00ffffff-no-rj";
        let save = |source: &SourceId, url| save(&library, summary.id, source, url).unwrap();
        assert!(!save(&SourceId::youtube("UC0123456789abcdefghij_2"), url));
        assert!(save(&summary.sources[0], url));
        assert!(!save(&summary.sources[0], url));
        assert!(!save(
            &summary.sources[0],
            "https://yt3.ggpht.com/ytc/first=s88"
        ));
        let archive = lock(&library.archive);
        assert!(archive.catalog().channels[&summary.id].avatar.is_some());
    }
}
