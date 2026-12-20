use super::{MusicAsset, asset, model::Detector};
use asset::{Result, package::Spec};
use std::path::Path;
use std::time::Duration;

const FILES: [&str; 6] = [
    "onnxruntime.dll",
    "ced-mini-encoder.onnx",
    "b-mini2.onnx",
    "onnxruntime-LICENSE",
    "onnxruntime-ThirdPartyNotices.txt",
    "CED-Mini-NOTICE.txt",
];

static DETECTOR: Spec = Spec {
    kind: "detector",
    asset: MusicAsset::Detector,
    first_version: 2,
    files: &FILES,
    limit: 96_000_000,
    member_limit: 64_000_000,
    check_space: |_, _| Ok(()),
    readers: std::sync::Mutex::new(()),
};

// A verified install keeps its daily schedule even if this app cannot load its runtime.
pub(super) fn availability(folder: &Path) -> Option<bool> {
    DETECTOR
        .installed(folder, &asset::pinned_key())
        .ok()
        .map(|(_, m)| m.check_runtime().is_ok())
}

pub(super) fn open(folder: &Path) -> Result<(Detector, u32)> {
    let _reader = crate::media::lock(&DETECTOR.readers);
    let (path, m) = DETECTOR.installed(folder, &asset::pinned_key())?;
    m.check_runtime()?;
    Ok((Detector::load(&path)?, m.version))
}

pub(super) fn refresh(folder: &Path, transfer: &asset::package::Transfer) -> Result<Duration> {
    DETECTOR.update_with_status(
        folder,
        &asset::pinned_key(),
        super::github(),
        |path, m| {
            m.check_runtime()?;
            Detector::validate(path)
        },
        transfer,
        |_| {},
    )
}

#[cfg(test)]
pub(crate) fn stage_detector(
    source: &Path,
    folder: &Path,
) -> Result<ort::environment::Environment> {
    let key = asset::pinned_key();
    DETECTOR.update(
        folder,
        &key,
        |name| Ok(Box::new(std::fs::File::open(source.join(name))?)),
        |path, m| {
            m.check_runtime()?;
            Detector::validate(path)
        },
    )?;
    let (path, _) = DETECTOR.installed(folder, &key)?;
    asset::runtime::environment(&path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    const MANIFEST: &str = "detector.json";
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
            DETECTOR.update(
                folder,
                &key,
                |_| Err(ureq::Error::StatusCode(503).into()),
                |_, _| -> Result<()> { unreachable!() },
            )
        };
        assert!(fail().is_err());
        assert!(asset::wait(folder, false).unwrap() <= super::super::RETRY);
        DETECTOR
            .update(
                folder,
                &key,
                |_| panic!("retried early"),
                |_, _| -> Result<()> { unreachable!() },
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
            DETECTOR.update(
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
        assert!(DETECTOR.installed(folder, &public).is_err());
        install(2, false, true).unwrap();
        let first = DETECTOR.installed(folder, &public).unwrap().0;
        assert!(install(3, false, false).is_err());
        assert!(install(3, true, true).is_err());
        assert_eq!(DETECTOR.installed(folder, &public).unwrap().1.version, 2);
        install(3, false, true).unwrap();
        assert!(!first.exists());
        let (path, m) = DETECTOR.installed(folder, &public).unwrap();
        assert_eq!(m.version, 3);
        assert!(m.check_runtime().is_err());
        fs::write(path.join(FILES[1]), b"bad").unwrap();
        assert!(DETECTOR.installed(folder, &public).is_err());
        install(3, false, true).unwrap();
        let (repaired, m) = DETECTOR.installed(folder, &public).unwrap();
        assert_ne!(path, repaired);
        assert_eq!(m.version, 3);
    }
}
