use super::*;
use crate::asset::demand::lease;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use ort::AsPointer;
use rsa::sha2::{Digest, Sha256};
use serde_json::json;
use std::fs;
use std::io::{Cursor, Read};
use std::time::{Duration, SystemTime};
use std::{io, thread};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    Offline,
    Interrupted,
    Signature,
    Truncated,
    Hash,
    Member,
    Schema,
    Disk,
    Runtime,
}

struct Interrupted;
impl Read for Interrupted {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::ConnectionReset.into())
    }
}

fn due(folder: &Path) {
    File::options()
        .write(true)
        .open(folder.join("checked"))
        .unwrap()
        .set_modified(SystemTime::now() - asset::DAY)
        .unwrap();
}

fn install(folder: &Path, version: u32, fault: Fault, staged: impl FnOnce()) -> Result<Duration> {
    let key = SigningKey::from_bytes(&[74; 32]);
    let hash = |data: &[u8]| asset::hex(&Sha256::digest(data));
    let mut files: Vec<_> = FILES
        .iter()
        .map(|name| {
            json!({
                "name":name,"size":name.len(),"sha256":hash(name.as_bytes())
            })
        })
        .collect();
    if fault == Fault::Member {
        files[1]["sha256"] = json!(hash(b"bad"));
    }
    let raw = FILES.concat();
    let mut bytes = zstd::encode_all(raw.as_bytes(), 1).unwrap();
    let payload = json!({
        "kind":"speech", "model":"Haas-ja-v1.5", "version":version, "schema": if fault == Fault::Schema { 2 } else { 1 },
        "name":format!("speech-{version}.bin.zst"), "files":files,
        "compressed":{"size":bytes.len(),"sha256":hash(&bytes)},
        "expanded":{"size":raw.len(),"sha256":hash(raw.as_bytes())},
    })
    .to_string();
    let mut signature = key.sign(payload.as_bytes()).to_bytes();
    match fault {
        Fault::Signature => signature[0] ^= 1,
        Fault::Truncated => {
            bytes.pop();
        }
        Fault::Hash => bytes[0] ^= 1,
        _ => {}
    }
    let envelope = json!({"payload":payload,"signature":STANDARD.encode(signature)}).to_string();
    let mut spec = spec();
    if fault == Fault::Disk {
        spec.check_space = |_, peak| {
            assert_eq!(peak, FILES.concat().len() as u64 * 2);
            Err(io::ErrorKind::StorageFull.into())
        };
    }
    spec.update(
        folder,
        &key.verifying_key(),
        |name| {
            if fault == Fault::Offline {
                return Err(ureq::Error::Io(io::ErrorKind::NotConnected.into()).into());
            }
            if name == "speech.json" {
                return Ok(Box::new(Cursor::new(envelope.as_bytes().to_vec())));
            }
            assert_eq!(name, format!("speech-{version}.bin.zst"));
            assert_ne!(fault, Fault::Disk);
            if fault == Fault::Interrupted {
                return Ok(Box::new(
                    Cursor::new(bytes[..4].to_vec()).chain(Interrupted),
                ));
            }
            Ok(Box::new(Cursor::new(bytes.clone())))
        },
        |_, manifest| {
            if fault == Fault::Runtime {
                manifest.check_runtime()?;
            }
            staged();
            exclusive(folder)
        },
    )
}

#[test]
fn failures_leave_the_active_version_and_retry_schedule_intact() {
    for fault in [
        Fault::Offline,
        Fault::Interrupted,
        Fault::Signature,
        Fault::Truncated,
        Fault::Hash,
        Fault::Member,
        Fault::Schema,
        Fault::Disk,
        Fault::Runtime,
    ] {
        for installed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path();
            if installed {
                install(folder, 1, Fault::None, || {}).unwrap();
                due(folder);
            }
            assert!(install(folder, 2, fault, || panic!("validated {fault:?}")).is_err());
            assert_eq!(asset::active(folder).unwrap(), installed.then_some(1));
            if installed {
                let key = SigningKey::from_bytes(&[74; 32]).verifying_key();
                assert_eq!(SPEECH.installed(folder, &key).unwrap().1.version, 1);
            }
            let wait = if installed {
                86400
            } else if fault == Fault::Disk {
                21600
            } else {
                60
            };
            let left = asset::wait(folder, installed).unwrap().as_secs();
            assert!((wait - 5..=wait).contains(&left), "{fault:?}: {left}");
            let checked: serde_json::Value =
                serde_json::from_slice(&fs::read(folder.join("checked")).unwrap()).unwrap();
            let counted =
                !installed && !matches!(fault, Fault::Disk | Fault::Offline | Fault::Interrupted);
            assert_eq!(checked["failures"], u32::from(counted));
            assert!(!folder.join("package-2").exists());
            assert!(
                fs::read_dir(folder)
                    .unwrap()
                    .flatten()
                    .all(|e| !e.file_name().to_string_lossy().starts_with("speech.part-"))
            );
        }
    }
}

#[test]
fn request_is_lazy_and_an_offline_restart_preserves_backoff() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let speech = Speech::start(folder.clone());
    assert!(!speech.started());
    assert!(speech.open().is_err());
    assert!(!speech.ready() && !folder.exists());
    assert!(install(&folder, 1, Fault::Offline, || {}).is_err());
    let key = asset::pinned_key();
    let (wait, available) = refresh(
        &folder,
        &key,
        &|_| panic!("early fetch"),
        &speech.ready,
        &speech.transfer,
    );
    assert!(!available && !speech.ready());
    assert!(wait <= asset::RETRY);
    due(&folder);
    assert!(install(&folder, 1, Fault::Signature, || {}).is_err());
    due(&folder);
    assert!(install(&folder, 1, Fault::Signature, || {}).is_err());
    assert!(asset::wait(&folder, false).unwrap() > Duration::from_secs(290));
    assert_eq!(asset::wait(&dir.path().join("music"), false), None);
    due(&folder);
    assert_eq!(install(&folder, 1, Fault::None, || {}).unwrap(), asset::DAY);
    assert!(asset::wait(&folder, true).unwrap() > asset::DAY - asset::RETRY);
}

#[test]
fn update_stages_during_a_run_and_activates_after_the_last_lease() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    install(folder, 1, Fault::None, || {}).unwrap();
    due(folder);
    let (send, recv) = std::sync::mpsc::channel();
    thread::scope(|scope| {
        let first = lease(folder).unwrap();
        let second = lease(folder).unwrap();
        let task = scope.spawn(|| {
            install(folder, 2, Fault::None, || send.send(()).unwrap()).unwrap();
        });
        recv.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(first);
        assert!(
            File::options()
                .write(true)
                .open(folder.join("runs.lock"))
                .unwrap()
                .try_lock()
                .is_err()
        );
        assert_eq!(asset::active(folder).unwrap(), Some(1));
        assert!(folder.join("package-1/encoder.onnx").exists());
        drop(second);
        task.join().unwrap();
    });
    assert_eq!(asset::active(folder).unwrap(), Some(2));
    assert!(!folder.join("package-1").exists());
}

// Load both real signed releases in each order. The parent owns the disposable
// directories because the first DLL stays mapped until the child exits.
#[test]
fn signed_packages_share_one_environment() {
    let Some(source) = std::env::var_os("FERMATA_SPEECH_PACKAGE") else {
        return;
    };
    let detector = std::env::var_os("FERMATA_DETECTOR_PACKAGE").map(PathBuf::from);
    let Some(root) = std::env::var_os("FERMATA_TEST_MODEL_ROOT") else {
        for first in ["speech", "detector"] {
            if first == "detector" && detector.is_none() {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "speech::tests::signed_packages_share_one_environment",
                    "--nocapture",
                ])
                .env("FERMATA_TEST_MODEL_ROOT", dir.path())
                .env("FERMATA_TEST_FIRST", first)
                .status()
                .unwrap();
            assert!(status.success(), "{first} first");
            dir.close().unwrap();
        }
        return;
    };
    let root = PathBuf::from(root);
    let speech = Speech::start(root.join("speech"));
    assert!(!speech.ready());
    assert!(speech.open().is_err());
    let install = || {
        let (delay, available) = refresh(
            &speech.folder,
            &asset::pinned_key(),
            &|name| Ok(Box::new(File::open(Path::new(&source).join(name))?)),
            &speech.ready,
            &speech.transfer,
        );
        assert_eq!(delay, asset::DAY);
        assert!(available && speech.ready());
        speech.open().unwrap()
    };
    let Some(detector) = detector else {
        goldens::verify(&install());
        return;
    };
    let detector = || crate::music::stage_detector(&detector, &root.join("detector")).unwrap();
    let (opened, env) = if std::env::var("FERMATA_TEST_FIRST").unwrap() == "speech" {
        let opened = install();
        goldens::verify(&opened);
        (opened, detector())
    } else {
        let env = detector();
        (install(), env)
    };
    assert_eq!(opened.environment.ptr(), env.ptr());
    assert_eq!(opened.version, 1);
    assert_eq!(opened.model, "Haas-ja-v1.5");
    assert_eq!(opened.timestamp_lag, 0.24);
    fs::write(opened.path.join("encoder.onnx"), b"broken").unwrap();
    assert!(speech.open().is_err());
    assert!(!speech.ready());
    assert_eq!(detector().ptr(), env.ptr());
}
