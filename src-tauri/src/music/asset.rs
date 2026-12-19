//! Signed release transport. The caller checks the kind, name and schema before staging.
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use rsa::sha2::{Digest, Sha256};
use serde::Deserialize;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const ROOT: &str = "https://github.com/Aporik/Fermata/releases/download/music-v1";

pub(super) fn github() -> impl Fn(&str) -> Result<Box<dyn Read>> {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: Agent = Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(2 * 60 * 60)))
        .build()
        .into();
    move |name| {
        let response = agent.get(format!("{ROOT}/{name}")).call()?;
        Ok(Box::new(response.into_body().into_reader()))
    }
}

pub(super) fn pinned_key() -> VerifyingKey {
    let bytes = STANDARD
        .decode(include_str!("public.key").trim())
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
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("oversize music manifest".into());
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
        let n = source.read(&mut buffer[..limit])?;
        if n == 0 {
            return Err("truncated music asset".into());
        }
        digest.update(&buffer[..n]);
        file.write_all(&buffer[..n])?;
        left -= n as u64;
    }
    if source.read(&mut [0])? != 0 || hex(&digest.finalize()) != expected.sha256 {
        return Err("wrong music asset size or digest".into());
    }
    Ok(())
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
    let next = folder.join("active.tmp");
    let mut file = File::create(&next)?;
    write!(file, "{version}")?;
    file.sync_all()?;
    drop(file);
    fs::rename(next, folder.join("active"))
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn writer(folder: &Path) -> Result<File> {
    fs::create_dir_all(folder)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("writer.lock"))?;
    lock.try_lock()?;
    Ok(lock)
}

pub(super) fn wait(folder: &Path, installed: bool) -> Option<Duration> {
    let marker = folder.join("checked");
    let elapsed = fs::metadata(&marker)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|checked| checked.elapsed().ok());
    let interval = if installed {
        super::DAY
    } else {
        super::BACKOFF
    };
    if let Some(age) = elapsed
        && age < interval
    {
        return Some(interval - age);
    }
    None
}

pub(super) fn request(
    folder: &Path,
    installed: bool,
    response: Result<Box<dyn Read>>,
) -> Result<Box<dyn Read>> {
    // Retry offline startup promptly. Once the server responds, throttle even a failed
    // first install across restarts, before spending bandwidth on the payload.
    if installed
        || response.is_ok()
        || response.as_ref().is_err_and(|e| {
            matches!(
                e.downcast_ref::<ureq::Error>(),
                Some(ureq::Error::StatusCode(_))
            )
        })
    {
        fs::write(folder.join("checked"), b"checked")?;
    }
    response
}
