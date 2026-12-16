use std::sync::LazyLock;
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

static IMAGES: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .build()
        .into()
});

pub fn fetch_youtube_image(url: &str) -> Result<(Vec<u8>, &'static str), String> {
    if ![
        "https://i.ytimg.com/",
        "https://yt3.ggpht.com/",
        "https://yt3.googleusercontent.com/",
    ]
    .iter()
    .any(|prefix| url.starts_with(prefix))
    {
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
