//! The model's download, cancellation and deletion against a fake release.

use std::io::Cursor;
use std::sync::mpsc;
use std::time::Instant;

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use rsa::sha2::{Digest, Sha256};
use serde_json::{Value, json};

use super::*;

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
    Version,
    Disk,
    Runtime,
}

const CONFIG: &str = r#"{"format":1,"model":"Haas-ja-v1.5","precision":"int8","language":"ja"}"#;

/// The fake content of a file of the package.
fn content(name: &str) -> &str {
    match name {
        "config.json" => CONFIG,
        name => name,
    }
}

fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[74; 32])
}

/// The manifest and the package as the release serves them.
fn release(fault: Fault) -> (Vec<u8>, Vec<u8>) {
    let hash = |data: &[u8]| asset::hex(&Sha256::digest(data));
    let mut files: Vec<_> = (FILES.iter())
        .map(|name| {
            let content = content(name);
            json!({"name": name, "size": content.len(), "sha256": hash(content.as_bytes())})
        })
        .collect();
    if fault == Fault::Member {
        files[1]["sha256"] = json!(hash(b"bad"));
    }
    let raw: String = FILES.iter().map(|name| content(name)).collect();
    let mut bytes = zstd::encode_all(raw.as_bytes(), 1).unwrap();
    let version = if fault == Fault::Version { 2 } else { 1 };
    let payload = json!({
        "kind": "speech", "model": "Haas-ja-v1.5", "version": version,
        "schema": if fault == Fault::Schema { 2 } else { 1 },
        "name": format!("speech-{version}.bin.zst"), "files": files,
        "compressed": {"size": bytes.len(), "sha256": hash(&bytes)},
        "expanded": {"size": raw.len(), "sha256": hash(raw.as_bytes())},
    })
    .to_string();
    let mut signature = signing_key().sign(payload.as_bytes()).to_bytes();
    match fault {
        Fault::Signature => signature[0] ^= 1,
        Fault::Truncated => {
            bytes.pop();
        }
        Fault::Hash => bytes[0] ^= 1,
        _ => {}
    }
    let envelope = json!({"payload": payload, "signature": STANDARD.encode(signature)});
    (envelope.to_string().into_bytes(), bytes)
}

struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::ConnectionReset.into())
    }
}

/// Serves `fault` until it changes.
fn source(fault: &Arc<Mutex<Fault>>) -> Source {
    let served = fault.clone();
    let fetch = move |name: &str| -> Result<Box<dyn Read>> {
        let fault = *lock(&served);
        if fault == Fault::Offline {
            return Err(ureq::Error::Io(io::ErrorKind::NotConnected.into()).into());
        }
        let (manifest, package) = release(fault);
        Ok(match (name, fault) {
            ("speech.json", _) => Box::new(Cursor::new(manifest)),
            (_, Fault::Interrupted) => Box::new(Cursor::new(package[..4].to_vec()).chain(Broken)),
            _ => Box::new(Cursor::new(package)),
        })
    };
    let mut spec = spec();
    if *lock(fault) == Fault::Disk {
        spec.check_space = |_, required| {
            let expanded: usize = FILES.iter().map(|name| content(name).len()).sum();
            assert_eq!(required, expanded as u64 * 2);
            Err(io::ErrorKind::StorageFull.into())
        };
    }
    Source {
        spec,
        key: signing_key().verifying_key(),
        fetch: Box::new(fetch),
        validate: match *lock(fault) {
            Fault::Runtime => |_, manifest| manifest.check_runtime(),
            _ => |_, _| Ok(()),
        },
    }
}

fn served(fault: Fault) -> Source {
    source(&Arc::new(Mutex::new(fault)))
}

#[expect(
    clippy::disallowed_methods,
    reason = "the worker reports only when read"
)]
pub(crate) fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waiting for {what}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn installed(speech: &Speech) -> bool {
    speech.presence() == Presence::Installed
}

fn retries(speech: &Speech) -> bool {
    matches!(speech.presence(), Presence::Downloading(download) if download.retrying)
}

/// The worker has nothing left to do or to delete.
fn rests(speech: &Speech) -> bool {
    !lock(&speech.shared.state).working
}

/// Downloads the model into `folder`.
pub(crate) fn install(folder: &Path) -> Speech {
    let speech = Speech::with(folder.to_owned(), served(Fault::None));
    speech.download().unwrap();
    until("the install", || installed(&speech) && rests(&speech));
    speech
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = (fs::read_dir(folder).into_iter().flatten().flatten())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn nothing_is_downloaded_unasked() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let speech = Speech::start(folder.clone());
    assert_eq!(speech.presence(), Presence::Absent);
    assert!(speech.open().is_err());
    assert!(rests(&speech));
    assert!(!folder.exists());
}

#[test]
fn a_download_installs_the_package_and_opens_it_in_later_launches() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let speech = install(&folder);
    let path = speech.verify().unwrap();
    assert!(FILES.iter().all(|name| path.join(name).is_file()));
    assert!(names(&folder).iter().all(|name| !name.contains(".part-")));
    drop(speech);
    let speech = Speech::with(folder, served(Fault::Offline));
    assert!(installed(&speech));
    assert_eq!(speech.verify().unwrap(), path);
    // Hashed once in a launch.
    fs::write(path.join("encoder.onnx"), b"changed").unwrap();
    assert_eq!(speech.verify().unwrap(), path);
    // An installed model is not downloaded again.
    speech.download().unwrap();
    assert!(rests(&speech));
}

#[test]
fn a_failed_download_leaves_no_files_and_a_press_tries_again() {
    for fault in [
        Fault::Offline,
        Fault::Interrupted,
        Fault::Signature,
        Fault::Truncated,
        Fault::Hash,
        Fault::Member,
        Fault::Schema,
        Fault::Version,
        Fault::Disk,
        Fault::Runtime,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("speech");
        let serving = Arc::new(Mutex::new(fault));
        let speech = Speech::with(folder.clone(), source(&serving));
        speech.download().unwrap();
        until("the failure", || retries(&speech));
        assert_eq!(names(&folder), ["checked", "writer.lock"], "{fault:?}");
        let left = asset::wait(&folder, false).unwrap().as_secs();
        let wait = if fault == Fault::Disk { 21_600 } else { 60 };
        assert!((wait - 30..=wait).contains(&left), "{fault:?}: {left}");
        let checked: Value =
            serde_json::from_slice(&fs::read(folder.join("checked")).unwrap()).unwrap();
        let counted = !matches!(fault, Fault::Disk | Fault::Offline | Fault::Interrupted);
        assert_eq!(checked["failures"], u32::from(counted), "{fault:?}");

        // What the source itself refuses stays refused.
        if !matches!(fault, Fault::Disk | Fault::Runtime) {
            *lock(&serving) = Fault::None;
            speech.download().unwrap();
            until("the install", || installed(&speech));
        }
    }
}

#[test]
fn a_cancelled_download_leaves_nothing_and_can_start_again() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let (go, gate) = mpsc::channel::<()>();
    /// Gives a byte each time the test lets it.
    struct Slow(Cursor<Vec<u8>>, Arc<Mutex<mpsc::Receiver<()>>>);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let _ = lock(&self.1).recv();
            self.0.read(&mut buf[..1])
        }
    }
    let gate = Arc::new(Mutex::new(gate));
    let mut source = served(Fault::None);
    source.fetch = Box::new(move |name| {
        let (manifest, package) = release(Fault::None);
        Ok(match name {
            "speech.json" => Box::new(Cursor::new(manifest)),
            _ => Box::new(Slow(Cursor::new(package), gate.clone())),
        })
    });
    let speech = Speech::with(folder.clone(), source);
    speech.download().unwrap();
    let transfers = |speech: &Speech| matches!(speech.presence(), Presence::Downloading(download) if download.percent.is_some());
    until("the transfer", || transfers(&speech));
    speech.cancel();
    // At once, though the transfer still waits for its bytes.
    assert_eq!(speech.presence(), Presence::Absent);
    go.send(()).unwrap();
    until("the end", || rests(&speech));
    assert!(!folder.exists());

    speech.download().unwrap();
    until("the transfer", || transfers(&speech));
    // Asked for again while the cancelled attempt still ends.
    speech.cancel();
    speech.download().unwrap();
    // Every read goes on from here.
    drop(go);
    until("the install", || installed(&speech) && rests(&speech));
}

#[test]
fn a_cancelled_wait_for_a_retry_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let speech = Speech::with(folder.clone(), served(Fault::Offline));
    speech.download().unwrap();
    until("the failure", || retries(&speech));
    speech.cancel();
    assert_eq!(speech.presence(), Presence::Absent);
    until("the end", || rests(&speech));
    assert!(!folder.exists());
}

#[test]
fn a_launch_deletes_an_unfinished_download() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    for name in ["speech.part-a", "package-1"] {
        fs::create_dir_all(folder.join(name)).unwrap();
        fs::write(folder.join(name).join("encoder.onnx"), b"part").unwrap();
    }
    let speech = Speech::with(folder.clone(), served(Fault::None));
    assert_eq!(speech.presence(), Presence::Absent);
    assert!(!folder.exists());
}

#[test]
fn a_deleted_model_is_gone_and_can_be_downloaded_again() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let speech = install(&folder);
    speech.verify().unwrap();
    speech.remove().unwrap();
    assert_eq!(speech.presence(), Presence::Absent);
    assert!(speech.verify().is_err());
    assert!(!folder.exists());
    speech.download().unwrap();
    until("the install", || installed(&speech));
    speech.verify().unwrap();
}

#[test]
fn a_download_right_after_a_delete_or_a_cancel_starts_at_once_and_stays() {
    let acts: [fn(&Speech); 2] = [|speech| speech.remove().unwrap(), Speech::cancel];
    for act in acts {
        let dir = tempfile::tempdir().unwrap();
        let serving = Arc::new(Mutex::new(Fault::Offline));
        let speech = Speech::with(dir.path().join("speech"), source(&serving));
        // The worker's turns, taken here so that it cannot end between the two presses.
        let shared = &speech.shared;
        let turn = || {
            let cancel = shared.next().unwrap();
            let result = shared.attempt(&cancel);
            shared.settle(&cancel, result)
        };
        {
            let mut state = lock(&shared.state);
            (state.wanted, state.working) = (true, true);
        }
        assert!(turn().is_some());
        act(&speech);
        *lock(&serving) = Fault::None;
        speech.download().unwrap();
        assert_eq!(turn(), None);
        assert!(installed(&speech));
        assert!(shared.next().is_none());
    }
}

#[cfg(windows)]
#[test]
fn a_model_deleted_in_use_frees_its_weights_and_goes_at_the_next_launch() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let speech = install(&folder);
    let path = speech.verify().unwrap();
    // Without the right to delete, as for a DLL that a process maps.
    let mapped = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(path.join("onnxruntime.dll"))
        .unwrap();
    speech.remove().unwrap();
    assert_eq!(speech.presence(), Presence::Absent);
    assert!(speech.verify().is_err());
    assert_eq!(names(&path), ["onnxruntime.dll", "speech.json"]);

    // A new install does not need the old folder.
    speech.download().unwrap();
    until("the install", || installed(&speech) && rests(&speech));
    assert_ne!(speech.verify().unwrap(), path);
    drop(mapped);
    drop(speech);
    let speech = Speech::with(folder, served(Fault::Offline));
    assert!(installed(&speech) && !path.exists());
}

#[cfg(windows)]
#[test]
fn a_file_that_cannot_be_read_now_keeps_the_model() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let speech = install(&dir.path().join("speech"));
    let path = speech.shared.installed().unwrap();
    let open = |share| {
        (fs::File::options().read(true).share_mode(share))
            .open(path.join("encoder.onnx"))
            .unwrap()
    };
    // Another program lets nobody open it.
    let held = open(0);
    assert!(speech.verify().is_err());
    assert!(installed(&speech));
    drop(held);
    // It opens, and reading it fails.
    let held = open(7);
    held.lock().unwrap();
    assert!(speech.verify().is_err());
    assert!(installed(&speech));
    drop(held);
    assert_eq!(speech.verify().unwrap(), path);
}

#[test]
fn a_damaged_model_counts_as_absent_once_it_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("speech");
    let path = install(&folder).verify().unwrap();
    fs::write(path.join("encoder.onnx"), b"damaged").unwrap();
    let speech = Speech::with(folder.clone(), served(Fault::None));
    assert!(installed(&speech));
    assert!(speech.verify().is_err());
    assert_eq!(speech.presence(), Presence::Absent);
    assert!(!folder.exists());
}
