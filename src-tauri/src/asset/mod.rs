//! Signed release transport. The caller checks the kind, name and schema before staging.
//! [`hub`] holds the transport of unsigned files that the app pins itself.
pub(crate) mod hub;
pub(crate) mod package;
pub(crate) mod runtime;
use fermata_core::diagnostics::{Event, MusicAsset, MusicDownload};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use rsa::sha2::{Digest, Sha256};
use serde::Deserialize;
use ureq::Agent;
use ureq::config::ConfigBuilder;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::typestate::AgentScope;

pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const ROOT: &str = "https://github.com/Aporik/Fermata/releases/download";

pub(crate) fn agent() -> ConfigBuilder<AgentScope> {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
}

pub(super) fn github(
    release: &'static str,
    body_timeout: Duration,
) -> impl Fn(&str) -> Result<Box<dyn Read>> {
    let agent: Agent = agent()
        .https_only(true)
        .timeout_recv_body(Some(body_timeout))
        .build()
        .into();
    move |name| {
        let response = agent.get(format!("{ROOT}/{release}/{name}")).call()?;
        check_status(&response, SystemTime::now())?;
        Ok(Box::new(response.into_body().into_reader()))
    }
}

fn check_status<T>(response: &ureq::http::Response<T>, now: SystemTime) -> Result<()> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    if status == 429
        && let Some(value) = response.headers().get("retry-after")
        && let Ok(text) = value.to_str()
        && let Some(delay) = retry_after(text, now)
    {
        return Err(RateLimit(delay).into());
    }
    Err(ureq::Error::StatusCode(status.as_u16()).into())
}

pub(super) fn pinned_key() -> VerifyingKey {
    let bytes = STANDARD
        .decode(include_str!("../music/public.key").trim())
        .expect("base64 music key");
    VerifyingKey::try_from(bytes.as_slice()).expect("Ed25519 music key")
}

#[derive(Deserialize)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
pub(super) struct Content {
    pub size: u64,
    pub sha256: String,
}

pub(super) const LIMIT: u64 = 16 * 1024;

pub(super) fn verify<T: serde::de::DeserializeOwned>(
    input: impl Read,
    key: &VerifyingKey,
) -> Result<T> {
    let mut bytes = Vec::new();
    input
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(ureq::Error::Io)?;
    if bytes.len() as u64 > LIMIT {
        return Err("oversize release manifest".into());
    }
    let envelope: Envelope = serde_json::from_slice(&bytes)?;
    let signature = Signature::from_slice(&STANDARD.decode(envelope.signature)?)?;
    key.verify_strict(envelope.payload.as_bytes(), &signature)?;
    Ok(serde_json::from_str(&envelope.payload)?)
}

fn copy(source: impl Read, path: &Path, expected: &Content) -> Result<()> {
    let mut file = File::create(path)?;
    checked_copy(source, &mut file, expected)?;
    file.sync_all()?;
    Ok(())
}

pub(super) fn checked_copy(
    mut source: impl Read,
    mut file: impl Write,
    expected: &Content,
) -> Result<()> {
    let mut digest = Sha256::new();
    let mut left = expected.size;
    let mut buffer = vec![0; 64 * 1024];
    while left > 0 {
        let limit = left.min(buffer.len() as u64) as usize;
        let n = source.read(&mut buffer[..limit]).map_err(ureq::Error::Io)?;
        if n == 0 {
            return Err("truncated release asset".into());
        }
        digest.update(&buffer[..n]);
        file.write_all(&buffer[..n])?;
        left -= n as u64;
    }
    if source.read(&mut [0]).map_err(ureq::Error::Io)? != 0
        || hex(&digest.finalize()) != expected.sha256
    {
        return Err("wrong release asset size or digest".into());
    }
    Ok(())
}

/// Whether an error of [`package::Spec::verify`] says that a file is there and could not be read,
/// which tells nothing about its content. [`verify`] and [`checked_copy`] wrap what a read fails
/// with as the transport does.
pub(super) fn is_unread(error: &(dyn std::error::Error + 'static)) -> bool {
    match error.downcast_ref::<io::Error>() {
        Some(error) => error.kind() != io::ErrorKind::NotFound,
        None => matches!(error.downcast_ref(), Some(ureq::Error::Io(_))),
    }
}

/// Authenticate the compressed bytes before passing them to the decoder.
pub(super) fn stage(
    input: impl Read,
    compressed: &Content,
    expanded: &Content,
    path: &Path,
) -> Result<()> {
    let archive = path.with_added_extension("zst");
    let result = (|| {
        copy(input, &archive, compressed)?;
        let reader = zstd::Decoder::new(File::open(&archive)?)?;
        copy(reader, path, expanded)
    })();
    let _ = fs::remove_file(archive);
    result
}

/// The only commit point. Readers can keep the old SQLite file or DLL open on Windows.
pub(super) fn activate(folder: &Path, version: i64) -> io::Result<()> {
    replace(&folder.join("active"), &version.to_string())
}

/// A crash leaves the previous text or the new one.
pub(super) fn replace(path: &Path, text: &str) -> io::Result<()> {
    let next = path.with_added_extension("tmp");
    let mut file = File::create(&next)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(next, path)
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn writer(folder: &Path) -> Result<File> {
    let lock = writer_lock(folder)?;
    lock.try_lock()?;
    Ok(lock)
}

/// Waits for the lock. Windows can keep that of a killed process for some seconds.
pub(super) fn next_writer(folder: &Path) -> Result<File> {
    let lock = writer_lock(folder)?;
    lock.lock()?;
    Ok(lock)
}

fn writer_lock(folder: &Path) -> io::Result<File> {
    fs::create_dir_all(folder)?;
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("writer.lock"))
}

const MAX_WAIT: Duration = Duration::from_secs(6 * 3600);

/// The wait after the `failures`-th failure in a row: 1, 5, 30, 120, then 360 minutes.
pub(crate) fn backoff(failures: u32) -> Duration {
    match failures {
        0 | 1 => RETRY,
        2 => Duration::from_secs(300),
        3 => Duration::from_secs(1800),
        4 => Duration::from_secs(7200),
        _ => MAX_WAIT,
    }
}

#[derive(Debug, thiserror::Error)]
#[error("HTTP 429")]
pub(super) struct RateLimit(Duration);

fn retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    Some(delay(value, now)?.clamp(RETRY, MAX_WAIT))
}

/// Reads a `Retry-After` header.
pub(crate) fn delay(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    Some(
        if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
            Duration::from_secs(value.parse().unwrap_or(u64::MAX))
        } else {
            httpdate::parse_http_date(value)
                .ok()?
                .duration_since(now)
                .unwrap_or_default()
        },
    )
}

#[derive(serde::Serialize, Deserialize, Default)]
struct Check {
    failures: u32,
    delay: Duration,
}

impl Check {
    /// No wait, but the failures still count.
    fn stopped(self) -> Self {
        Self {
            delay: Duration::ZERO,
            ..self
        }
    }

    fn load(folder: &Path) -> Self {
        fs::read(folder.join("checked"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn failed(mut self, error: &(dyn std::error::Error + 'static)) -> Self {
        // Local staging or activation failures keep the previous fixed cooldown.
        if error.is::<io::Error>() {
            self.delay = MAX_WAIT;
            return self;
        }
        if matches!(error.downcast_ref::<ureq::Error>(), Some(e) if !matches!(e, ureq::Error::StatusCode(_)))
        {
            self.delay = RETRY;
            return self;
        }
        self.failures = self.failures.saturating_add(1);
        self.delay = match error.downcast_ref::<RateLimit>() {
            Some(limit) => limit.0,
            None => backoff(self.failures),
        };
        self
    }
}

pub(super) fn wait(folder: &Path, installed: bool) -> Option<Duration> {
    let age = fs::metadata(folder.join("checked"))
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()?;
    let delay = if installed {
        DAY
    } else {
        Check::load(folder).delay.min(MAX_WAIT)
    };
    (age < delay).then(|| delay - age)
}

/// Lets the next [`attempt`] start at once. The failure count stays.
pub(super) fn skip_wait(folder: &Path) -> io::Result<()> {
    let state = Check::load(folder).stopped();
    match fs::exists(folder.join("checked"))? {
        true => fs::write(folder.join("checked"), serde_json::to_vec(&state)?),
        false => Ok(()),
    }
}

pub(super) fn attempt(
    folder: &Path,
    asset: MusicAsset,
    old_version: Option<i64>,
    run: impl FnOnce() -> Result<Option<(i64, u64)>>,
) -> Result<Duration> {
    let installed = old_version.is_some();
    if let Some(left) = wait(folder, installed) {
        return Ok(left);
    }
    let start = std::time::Instant::now();
    let result = run();
    let state = match &result {
        Err(error) if !installed => Check::load(folder).failed(error.as_ref()),
        // Nothing is installed, so the download stopped before its end.
        Ok(None) if !installed => Check::load(folder).stopped(),
        _ => Check::default(),
    };
    let saved = fs::write(folder.join("checked"), serde_json::to_vec(&state)?);
    if let Some((new_version, compressed_bytes)) = result? {
        crate::diagnostics::emit(Event::MusicDownload(MusicDownload::Installed {
            asset,
            old_version,
            new_version,
            compressed_bytes,
            duration_ms: start.elapsed().as_millis() as u64,
        }));
        // A failed schedule write cannot undo activation. Keep the daily wait in memory.
    } else {
        saved?;
    }
    Ok(DAY)
}

fn retry_delay(
    folder: &Path,
    installed: bool,
    error: &(dyn std::error::Error + 'static),
) -> Duration {
    wait(folder, installed).unwrap_or_else(|| {
        if error.is::<fs::TryLockError>() {
            RETRY
        } else if installed {
            DAY
        } else {
            Check::load(folder).failed(error).delay
        }
    })
}

pub(crate) const DAY: Duration = Duration::from_secs(86400);
pub(crate) const RETRY: Duration = Duration::from_secs(60);
pub(crate) fn failed_download(
    asset: MusicAsset,
    folder: &Path,
    installed: bool,
    error: &(dyn std::error::Error + 'static),
) -> Duration {
    let wait = retry_delay(folder, installed, error);
    crate::diagnostics::emit(Event::MusicDownload(MusicDownload::Failed {
        asset,
        failure: failure_kind(error).into(),
        wait_seconds: wait.as_secs_f64().ceil() as u64,
    }));
    wait
}

pub(crate) fn sleep_until_retry(wait: Duration, active: impl Fn() -> bool) {
    // Recheck the wall clock after resume, even on systems whose timers pause.
    let due = std::time::SystemTime::now() + wait;
    while let Ok(left) = due.duration_since(std::time::SystemTime::now()) {
        if !active() || left > wait {
            break;
        }
        std::thread::park_timeout(left.min(RETRY));
    }
}

// Errors may include a local path or a signed download URL. Log only the category.
fn failure_kind(error: &(dyn std::error::Error + 'static)) -> &'static str {
    if error.is::<ureq::Error>() || error.is::<RateLimit>() {
        "network"
    } else if error.is::<ed25519_dalek::SignatureError>() {
        "signature"
    } else if error.is::<io::Error>() || error.is::<fs::TryLockError>() {
        "io"
    } else if error.is::<rusqlite::Error>() {
        "sqlite"
    } else {
        "invalid_asset"
    }
}

pub(crate) fn active(folder: &Path) -> Result<Option<i64>> {
    match fs::read_to_string(folder.join("active")) {
        Ok(text) => Ok(text.trim().parse().ok()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_schedule_write_does_not_hide_activation() {
        let dir = tempfile::tempdir().unwrap();
        let events = crate::diagnostics::capture(|| {
            let delay = attempt(dir.path(), MusicAsset::Detector, None, || {
                fs::create_dir(dir.path().join("checked"))?;
                Ok(Some((3, 123)))
            })
            .unwrap();
            assert_eq!(delay, DAY);
        });
        assert!(matches!(
            events.as_slice(),
            [Event::MusicDownload(MusicDownload::Installed {
                asset: MusicAsset::Detector,
                old_version: None,
                new_version: 3,
                compressed_bytes: 123,
                ..
            })]
        ));
    }

    #[test]
    fn rate_limit_overrides_one_step_and_caps_both_formats() {
        let now = SystemTime::UNIX_EPOCH;
        for (header, seconds) in [
            ("12", 60),
            ("0", 60),
            ("90", 90),
            ("99999", 21600),
            ("Thu, 01 Jan 1970 00:02:00 GMT", 120),
            ("Fri, 02 Jan 1970 00:00:00 GMT", 21600),
        ] {
            let response = ureq::http::Response::builder()
                .status(429)
                .header("Retry-After", header)
                .body(())
                .unwrap();
            let limit = check_status(&response, now).unwrap_err();
            let state = Check::default().failed(limit.as_ref());
            assert_eq!(state.delay, Duration::from_secs(seconds));
            assert_eq!(
                state.failed(&ureq::Error::StatusCode(503)).delay,
                Duration::from_secs(300)
            );
        }
        assert_eq!(retry_after("invalid", now), None);
    }
}
