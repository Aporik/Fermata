//! Fetches post images at original size (`=s0`).

use ureq::Agent;

use crate::youtube::catalog::Transport;
use crate::youtube::http::no_redirect_agent;

/// Maximum size of one post image (32 MiB).
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

const ALLOWED_PREFIXES: [&str; 4] = [
    "https://yt3.ggpht.com/",
    "https://yt3.googleusercontent.com/",
    "https://i.ytimg.com/",
    "https://lh3.googleusercontent.com/",
];

/// Why fetching a post image failed, classified for the `Retries` row.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    /// HTTP 429 or 403. Backs off the anonymous context and spends no attempt.
    #[error("YouTube limited image requests (HTTP {0})")]
    Limited(u16),
    /// HTTP 404 or 410. Retries at 1, 24, and 72 hours from the first failure.
    #[error("post image is unavailable (HTTP {0})")]
    Unavailable(u16),
    /// Network, server, or truncated response error. Retries on the `Other` schedule.
    #[error("post image fetch failed: {0}")]
    Transient(String),
    /// Unsupported URL host or scheme. Ends at once.
    #[error("unsupported post image URL: {0}")]
    Unsupported(String),
}

/// Fetches raw image bytes from a URL.
pub trait ImageFetcher {
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>, ImageError>;
}

/// Fetches post images over HTTP with no redirects and an allowed host prefix list.
pub struct HttpImages {
    agent: Agent,
    allowed: Vec<String>,
}

impl Default for HttpImages {
    fn default() -> Self {
        Self::with_allowed_prefixes(ALLOWED_PREFIXES.iter().map(|p| (*p).to_owned()).collect())
    }
}

impl HttpImages {
    pub fn with_allowed_prefixes(allowed: Vec<String>) -> Self {
        Self {
            agent: no_redirect_agent(),
            allowed,
        }
    }

    pub fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, ImageError> {
        if !self.allowed.iter().any(|prefix| url.starts_with(prefix)) {
            return Err(ImageError::Unsupported(url.to_owned()));
        }
        let response = match self.agent.get(url).call() {
            Ok(response) => response,
            Err(ureq::Error::StatusCode(code @ (403 | 429))) => {
                return Err(ImageError::Limited(code));
            }
            Err(ureq::Error::StatusCode(code @ (404 | 410))) => {
                return Err(ImageError::Unavailable(code));
            }
            Err(error) => return Err(ImageError::Transient(error.to_string())),
        };
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(ImageError::Transient(format!("HTTP {status}")));
        }
        let bytes = response
            .into_body()
            .with_config()
            .limit(MAX_IMAGE_BYTES)
            .read_to_vec()
            .map_err(|error| ImageError::Transient(error.to_string()))?;
        if bytes.is_empty() {
            return Err(ImageError::Transient("empty image response".into()));
        }
        Ok(bytes)
    }
}

impl<T: Transport + ?Sized> ImageFetcher for T {
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>, ImageError> {
        self.fetch_image(url)
    }
}

impl ImageFetcher for HttpImages {
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>, ImageError> {
        self.fetch_bytes(url)
    }
}
