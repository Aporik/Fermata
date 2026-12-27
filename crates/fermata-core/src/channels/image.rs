use std::sync::LazyLock;
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::Agent;

use crate::youtube::chat::playback::picture::HOSTS;
use crate::youtube::http::config;

static IMAGES: LazyLock<Agent> = LazyLock::new(|| {
    config(Duration::from_secs(15))
        .max_redirects(0)
        .build()
        .into()
});

/// An image's bytes and MIME type.
pub type FetchedImage = (Vec<u8>, &'static str);

/// Fetches a thumbnail or a channel's avatar.
pub fn fetch_youtube_image(url: &str) -> Result<FetchedImage, String> {
    fetch(
        url,
        &[
            "https://i.ytimg.com/",
            "https://yt3.ggpht.com/",
            "https://yt3.googleusercontent.com/",
        ],
    )
}

/// Fetches a profile photo that the account switcher lists.
pub fn fetch_account_photo(url: &str) -> Result<FetchedImage, String> {
    fetch(url, &HOSTS)
}

fn fetch(url: &str, hosts: &[&str]) -> Result<FetchedImage, String> {
    if !hosts.iter().any(|host| url.starts_with(host)) {
        return Err("Unsupported image URL".into());
    }
    let response = IMAGES.get(url).call().map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(response.status().to_string());
    }
    let bytes = response
        .into_body()
        .with_config()
        .limit(5 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    let mime = detect_image_mime(&bytes).ok_or("Unsupported image format")?;
    Ok((bytes, mime))
}

pub fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

pub fn url_cache_key(url: &str) -> String {
    format!("{:x}", Sha256::digest(url))
}
