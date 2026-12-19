//! Detector v1 is a zstd stream of six concatenated files in fixed order.
//! No paths from the network are used for extraction.
use super::{MusicAsset, active, asset, model::Detector};
use asset::{Content, Result};
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

const FILES: [&str; 6] = [
    "onnxruntime.dll",
    "ced-mini-encoder.onnx",
    "b-mini2.onnx",
    "onnxruntime-LICENSE",
    "onnxruntime-ThirdPartyNotices.txt",
    "CED-Mini-NOTICE.txt",
];
const MANIFEST: &str = "detector.json";
const RUNTIME: &str = "0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c";

#[derive(Deserialize)]
struct Manifest {
    kind: String,
    schema: u32,
    version: u32,
    name: String,
    compressed: Content,
    expanded: Content,
    files: [Member; 6],
}
#[derive(Deserialize)]
struct Member {
    name: String,
    #[serde(flatten)]
    content: Content,
}

fn manifest(input: impl Read, key: &VerifyingKey) -> Result<Manifest> {
    let m: Manifest = asset::verify(input, key)?;
    if m.kind != "detector"
        || m.schema != 1
        || m.version < 2
        || m.name != format!("detector-{}.bin.zst", m.version)
        || !(1..=96_000_000).contains(&m.compressed.size)
        || m.files
            .iter()
            .zip(FILES)
            .any(|(f, name)| f.name != name || !(1..=64_000_000).contains(&f.content.size))
        || m.expanded.size != m.files.iter().map(|f| f.content.size).sum::<u64>()
        || m.expanded.size > 96_000_000
    {
        return Err("unsupported detector manifest".into());
    }
    Ok(m)
}

fn installed(folder: &Path, key: &VerifyingKey) -> Result<(PathBuf, Manifest)> {
    let slot = active(folder)?.ok_or("no active detector")?;
    let path = folder.join(format!("package-{slot}"));
    let m = manifest(File::open(path.join(MANIFEST))?, key)?;

    for member in &m.files {
        asset::checked_copy(
            File::open(path.join(&member.name))?,
            io::sink(),
            &member.content,
        )?;
    }
    Ok((path, m))
}

// A verified install keeps its daily schedule even if this app cannot load its runtime.
pub(super) fn availability(folder: &Path) -> Option<bool> {
    installed(folder, &asset::pinned_key())
        .ok()
        .map(|(_, m)| check_runtime(&m).is_ok())
}

pub(super) fn open(folder: &Path) -> Result<(Detector, u32)> {
    let _reader = crate::media::lock(&READERS);
    let (path, m) = installed(folder, &asset::pinned_key())?;
    check_runtime(&m)?;
    Ok((Detector::load(&std::path::absolute(path)?)?, m.version))
}

fn check_runtime(m: &Manifest) -> Result<()> {
    if m.files[0].content.sha256 != RUNTIME {
        return Err("unsupported runtime".into());
    }
    Ok(())
}

pub(super) fn refresh(folder: &Path) -> Result<Duration> {
    update(folder, &asset::pinned_key(), asset::github(), |path, m| {
        check_runtime(m)?;
        Detector::validate(path)
    })
}

// Serialize cleanup with opening sessions, never with inference or the network.
static READERS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn discard(path: &Path) {
    // Keep a mapped copy complete and retry cleanup on the next launch.
    let dll = path.join(FILES[0]);
    if !dll.exists() || fs::remove_file(dll).is_ok() {
        let _ = fs::remove_dir_all(path);
    }
}

fn collect(folder: &Path, keep: Option<i64>) -> Result<()> {
    let _guard = crate::media::lock(&READERS);
    let _ = fs::remove_file(folder.join("active.tmp"));
    for entry in fs::read_dir(folder)?.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with("detector.part-") {
            let _ = fs::remove_dir_all(entry.path());
        } else if let Some(slot) = name
            .strip_prefix("package-")
            .and_then(|n| n.parse::<i64>().ok())
            && Some(slot) != keep
        {
            discard(&entry.path());
        }
    }
    Ok(())
}

fn update(
    folder: &Path,
    key: &VerifyingKey,
    fetch: impl Fn(&str) -> Result<Box<dyn Read>>,
    validate: impl Fn(&Path, &Manifest) -> Result<()>,
) -> Result<Duration> {
    let _lock = asset::writer(folder)?;
    let active = active(folder)?;
    collect(folder, active)?;
    let current = installed(folder, key).ok().map(|(_, m)| m.version);
    asset::attempt(folder, MusicAsset::Detector, current.map(i64::from), || {
        let mut envelope = Vec::new();
        fetch(MANIFEST)?
            .take(asset::LIMIT + 1)
            .read_to_end(&mut envelope)
            .map_err(ureq::Error::Io)?;
        let m = manifest(envelope.as_slice(), key)?;
        if current.is_some_and(|v| v >= m.version) {
            return Ok(None);
        }

        let staging = tempfile::Builder::new()
            .prefix("detector.part-")
            .tempdir_in(folder)?;
        let bundle = staging.path().join("bundle");
        asset::stage(fetch(&m.name)?, &m.compressed, &m.expanded, &bundle)?;
        let mut payload = File::open(&bundle)?;
        for member in &m.files {
            let mut dest = File::create(staging.path().join(&member.name))?;
            asset::checked_copy(
                (&mut payload).take(member.content.size),
                &mut dest,
                &member.content,
            )?;
            dest.sync_all()?;
        }
        drop(payload);
        fs::remove_file(bundle)?;
        fs::write(staging.path().join(MANIFEST), envelope)?;
        // The pointer names an installation, not a model. Even a same-version repair needs
        // a fresh directory because Windows can keep the previous DLL mapped until exit.
        let mut slot = active.unwrap_or_default();
        let target = loop {
            slot = slot.checked_add(1).ok_or("invalid detector slot")?;
            let path = folder.join(format!("package-{slot}"));
            if !path.try_exists()? {
                break std::path::absolute(path)?;
            }
        };
        fs::rename(staging.path(), &target)?;
        if let Err(error) = validate(&target, &m).and_then(|()| Ok(asset::activate(folder, slot)?))
        {
            discard(&target);
            return Err(error);
        }
        // Activation has committed. A later refresh retries cleanup.
        let _ = collect(folder, Some(slot));
        Ok(Some((i64::from(m.version), m.compressed.size)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ed25519_dalek::{Signer, SigningKey};
    use rsa::sha2::{Digest, Sha256};
    use serde_json::json;
    use std::io::Cursor;

    #[test]
    fn detector_retries_http_errors_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let key = asset::pinned_key();
        let fail = || {
            update(
                folder,
                &key,
                |_| Err(ureq::Error::StatusCode(503).into()),
                |_, _| unreachable!(),
            )
        };
        assert!(fail().is_err());
        assert!(asset::wait(folder, false).unwrap() <= super::super::RETRY);
        update(
            folder,
            &key,
            |_| panic!("retried early"),
            |_, _| unreachable!(),
        )
        .unwrap();
        super::super::tests::due(folder);
        assert!(fail().is_err());
        assert!((295..=300).contains(&asset::wait(folder, false).unwrap().as_secs()));
    }

    #[test]
    fn tampering_and_failed_replacement_never_select_unverified_files() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let key = SigningKey::from_bytes(&[67; 32]);
        let public = key.verifying_key();
        let install = |version: u32, corrupt: bool, valid: bool| {
            let hash = |data: &[u8]| asset::hex(&Sha256::digest(data));
            let files = FILES
                .map(|name| json!({"name":name,"size":name.len(),"sha256":hash(name.as_bytes())}));
            let raw = FILES.concat();
            let mut bytes = zstd::encode_all(raw.as_bytes(), 1).unwrap();
            let payload = json!({
                "kind":"detector", "schema":1, "version":version,
                "name":format!("detector-{version}.bin.zst"), "files":files,
                "compressed":{"size":bytes.len(),"sha256":hash(&bytes)},
                "expanded":{"size":raw.len(),"sha256":hash(raw.as_bytes())}
            })
            .to_string();
            let signature = STANDARD.encode(key.sign(payload.as_bytes()).to_bytes());
            let envelope = json!({"payload":payload,"signature":signature}).to_string();
            if corrupt {
                bytes.pop();
            }
            let _ = fs::remove_file(folder.join("checked"));
            update(
                folder,
                &public,
                |name| {
                    Ok(Box::new(Cursor::new(if name == MANIFEST {
                        envelope.as_bytes().to_vec()
                    } else {
                        bytes.clone()
                    })))
                },
                |_, _| {
                    if valid {
                        Ok(())
                    } else {
                        Err("bad model".into())
                    }
                },
            )
        };
        assert!(install(1, false, true).is_err());
        assert!(install(2, true, true).is_err());
        assert!(installed(folder, &public).is_err());
        install(2, false, true).unwrap();
        let first = installed(folder, &public).unwrap().0;
        assert!(install(3, false, false).is_err());
        assert!(install(3, true, true).is_err());
        assert_eq!(installed(folder, &public).unwrap().1.version, 2);
        install(3, false, true).unwrap();
        assert!(!first.exists());
        let (path, m) = installed(folder, &public).unwrap();
        assert_eq!(m.version, 3);
        assert!(check_runtime(&m).is_err());
        fs::write(path.join(FILES[1]), b"bad").unwrap();
        assert!(installed(folder, &public).is_err());
        install(3, false, true).unwrap();
        let (repaired, m) = installed(folder, &public).unwrap();
        assert_ne!(path, repaired);
        assert_eq!(m.version, 3);
    }
}
