//! yt-dlp's GitHub releases: the newest tag of a channel, and a `yt-dlp.exe` whose SHA-256 the
//! release's signed `SHA2-256SUMS` lists.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use rsa::sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};
use specta::Type;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use super::signature::Key;

const GITHUB: &str = "https://github.com";
pub const EXE: &str = "yt-dlp.exe";
/// Far above any real `SHA2-256SUMS` or signature, and far below anything that strains memory.
const SMALL: u64 = 1024 * 1024;
/// yt-dlp's Windows build is about 18 MB.
const LARGE: u64 = 512 * 1024 * 1024;

/// A release stream that Fermata can update from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Repo {
    Nightly,
    Stable,
}

impl Repo {
    fn path(self) -> &'static str {
        match self {
            Self::Nightly => "yt-dlp/yt-dlp-nightly-builds",
            Self::Stable => "yt-dlp/yt-dlp",
        }
    }
}

/// A release tag, such as `2026.12.14.235905`. Only digits and single dots, so it is safe as a
/// folder name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Tag(String);

impl TryFrom<String> for Tag {
    type Error = String;

    fn try_from(tag: String) -> Result<Self, String> {
        let valid = tag.len() <= 32
            && tag
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
        if valid {
            Ok(Self(tag))
        } else {
            Err(format!("not a yt-dlp release tag: {tag:?}"))
        }
    }
}

impl From<Tag> for String {
    fn from(tag: Tag) -> Self {
        tag.0
    }
}

impl Tag {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why a check or an update stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UpdateFailure {
    /// GitHub could not be reached, or a download broke off.
    Network,
    /// GitHub refused with 403 or 429. A later check may pass.
    Limited,
    /// `SHA2-256SUMS.sig` is not a valid signature by yt-dlp's key.
    Signature,
    /// `SHA2-256SUMS` lists no `yt-dlp.exe`, or the download does not match it.
    Checksum,
    /// The download does not run, or `--version` does not print the tag.
    Version,
    /// A file in Fermata's tools folder could not be written.
    Storage,
}

#[derive(Debug)]
pub struct Error {
    pub failure: UpdateFailure,
    pub detail: String,
}

impl Error {
    pub fn new(failure: UpdateFailure, detail: impl fmt::Display) -> Self {
        Self {
            failure,
            detail: detail.to_string(),
        }
    }
}

/// Maps a failed write under `path` to a storage failure.
pub fn storage(path: &Path) -> impl Fn(io::Error) -> Error + '_ {
    move |error| {
        Error::new(
            UpdateFailure::Storage,
            format!("{}: {error}", path.display()),
        )
    }
}

impl From<ureq::Error> for Error {
    fn from(error: ureq::Error) -> Self {
        let failure = match error {
            ureq::Error::StatusCode(403 | 429) => UpdateFailure::Limited,
            _ => UpdateFailure::Network,
        };
        Self::new(failure, error)
    }
}

/// Where releases come from, and the key their sums must be signed with.
pub struct Releases {
    base: String,
    key: Key,
    agent: Agent,
}

impl Releases {
    /// yt-dlp's releases on GitHub, signed by the pinned key.
    pub fn github() -> Self {
        Self::new(GITHUB, Key::yt_dlp())
    }

    pub fn new(base: &str, key: Key) -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_recv_body(Some(Duration::from_secs(10 * 60)))
            .build();
        Self {
            base: base.trim_end_matches('/').to_owned(),
            key,
            agent: config.into(),
        }
    }

    /// The release page of `tag`, which links its source and notices.
    pub fn page(&self, repo: Repo, tag: &Tag) -> String {
        format!("{}/{}/releases/tag/{tag}", self.base, repo.path())
    }

    /// The newest tag of `repo`, read from where `releases/latest` redirects. This is not an
    /// API call, so GitHub's API quota does not apply.
    pub fn latest(&self, repo: Repo) -> Result<Tag, Error> {
        let response = self
            .agent
            .get(format!("{}/{}/releases/latest", self.base, repo.path()))
            .config()
            .max_redirects(0)
            .build()
            .call()?;
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| {
                Error::new(
                    UpdateFailure::Network,
                    format!(
                        "releases/latest answered {} without a redirect",
                        response.status()
                    ),
                )
            })?;
        let (_, tag) = location.rsplit_once("/releases/tag/").ok_or_else(|| {
            Error::new(
                UpdateFailure::Network,
                format!("unexpected redirect to {location}"),
            )
        })?;
        Tag::try_from(tag.to_owned()).map_err(|error| Error::new(UpdateFailure::Network, error))
    }

    /// The SHA-256 of `yt-dlp.exe` in `tag`, from a `SHA2-256SUMS` that the pinned key signed.
    pub fn checksum(&self, repo: Repo, tag: &Tag) -> Result<[u8; 32], Error> {
        let sums = self.small(repo, tag, "SHA2-256SUMS")?;
        let signature = self.small(repo, tag, "SHA2-256SUMS.sig")?;
        self.key
            .verify(&sums, &signature)
            .map_err(|error| Error::new(UpdateFailure::Signature, error))?;
        checksum_of(&String::from_utf8_lossy(&sums), EXE).ok_or_else(|| {
            Error::new(
                UpdateFailure::Checksum,
                format!("SHA2-256SUMS lists no {EXE}"),
            )
        })
    }

    /// Downloads `yt-dlp.exe` of `tag` to `to`, and checks it against `expected`.
    pub fn download(
        &self,
        repo: Repo,
        tag: &Tag,
        expected: &[u8; 32],
        to: &Path,
    ) -> Result<(), Error> {
        let mut response = self.agent.get(self.asset(repo, tag, EXE)).call()?;
        let mut body = response.body_mut().with_config().limit(LARGE).reader();
        let storage = storage(to);
        let mut file = File::create(to).map_err(&storage)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = body
                .read(&mut buffer)
                .map_err(|error| Error::new(UpdateFailure::Network, error))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read]).map_err(&storage)?;
        }
        file.sync_all().map_err(&storage)?;
        if hasher.finalize().as_slice() == expected {
            Ok(())
        } else {
            Err(Error::new(
                UpdateFailure::Checksum,
                format!("{EXE} does not match SHA2-256SUMS"),
            ))
        }
    }

    fn asset(&self, repo: Repo, tag: &Tag, name: &str) -> String {
        format!(
            "{}/{}/releases/download/{tag}/{name}",
            self.base,
            repo.path()
        )
    }

    fn small(&self, repo: Repo, tag: &Tag, name: &str) -> Result<Vec<u8>, Error> {
        Ok(self
            .agent
            .get(self.asset(repo, tag, name))
            .call()?
            .body_mut()
            .with_config()
            .limit(SMALL)
            .read_to_vec()?)
    }
}

/// The SHA-256 that a GNU-style sums file lists for `name`, as `<hex>  <name>` or `<hex> *<name>`.
fn checksum_of(sums: &str, name: &str) -> Option<[u8; 32]> {
    sums.lines().find_map(|line| {
        let (hex, file) = line.trim_end().split_once(' ')?;
        let file = file.strip_prefix([' ', '*'])?;
        (file == name).then(|| parse_hex(hex)).flatten()
    })
}

fn parse_hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut bytes = [0; 32];
    for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

/// The SHA-256 of a file.
pub fn sha256(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize().into());
        }
        hasher.update(&buffer[..read]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_list_names_after_two_spaces_or_an_asterisk() {
        let hash = "c1ee9de814847ee82c9447aee50420a2dbad212d0013111c92198a69d8666d6a";
        let sums = format!("{}  yt-dlp_x86.exe\n{hash}  yt-dlp.exe\n", "0".repeat(64));
        assert_eq!(checksum_of(&sums, EXE).map(|bytes| bytes[0]), Some(0xc1));
        assert!(checksum_of(&format!("{hash} *yt-dlp.exe"), EXE).is_some());
        assert!(checksum_of(&format!("{hash}  yt-dlp.exe.old"), EXE).is_none());
        assert!(checksum_of(&format!("{}  yt-dlp.exe", &hash[1..]), EXE).is_none());
    }

    #[test]
    fn tags_are_digits_and_single_dots() {
        for tag in ["2026.12.14.235905", "2026.12.12"] {
            assert!(Tag::try_from(tag.to_owned()).is_ok(), "{tag}");
        }
        for tag in [
            "",
            "..",
            "2026..12",
            "2026.12.",
            "../2026",
            "2026.12.12/x",
            "nightly",
        ] {
            assert!(Tag::try_from(tag.to_owned()).is_err(), "{tag}");
        }
    }
}
