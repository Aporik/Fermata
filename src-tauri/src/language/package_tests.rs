use super::*;
use crate::asset::demand::lease;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use rsa::sha2::{Digest, Sha256};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::io::Cursor;
use std::thread;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    Offline,
    Interrupted,
    Signature,
    Schema,
    Model,
    /// The manifest lists the parts out of order.
    Reordered,
    /// The manifest omits the last part.
    Omitted,
    /// The release lacks the second part.
    Missing,
    /// The release serves the second part under the first part's name.
    Swapped,
    Truncated,
    Hash,
    /// The parts match, but an assembled file does not.
    File,
    NotGguf,
    Disk,
}

const FAULTS: [Fault; 14] = [
    Fault::Offline,
    Fault::Interrupted,
    Fault::Signature,
    Fault::Schema,
    Fault::Model,
    Fault::Reordered,
    Fault::Omitted,
    Fault::Missing,
    Fault::Swapped,
    Fault::Truncated,
    Fault::Hash,
    Fault::File,
    Fault::NotGguf,
    Fault::Disk,
];

fn key() -> SigningKey {
    SigningKey::from_bytes(&[74; 32])
}

fn hash(data: &[u8]) -> String {
    asset::hex(&Sha256::digest(data))
}

fn contents(version: u32, fault: Fault) -> [Vec<u8>; 3] {
    let magic: &[u8] = if fault == Fault::NotGguf {
        b"GGUG"
    } else {
        b"GGUF"
    };
    [
        [magic, format!(" weights {version}").as_bytes()].concat(),
        b"Apache".to_vec(),
        b"Gemma notice".to_vec(),
    ]
}

struct Release {
    envelope: Vec<u8>,
    parts: Vec<(String, Vec<u8>)>,
}

/// Seven-byte parts, so the files straddle part boundaries.
fn release(version: u32, fault: Fault) -> Release {
    let files = contents(version, fault);
    let bundle = files.concat();
    let parts: Vec<_> = bundle
        .chunks(7)
        .enumerate()
        .map(|(i, bytes)| {
            (
                format!("summary-{version}.gguf.part-{}", i + 1),
                bytes.to_vec(),
            )
        })
        .collect();
    let mut listed: Vec<Value> = parts
        .iter()
        .map(|(name, bytes)| json!({"name":name,"size":bytes.len(),"sha256":hash(bytes)}))
        .collect();
    match fault {
        Fault::Reordered => listed.swap(0, 1),
        Fault::Omitted => drop(listed.pop()),
        _ => {}
    }
    let mut described: Vec<Value> = FILES
        .iter()
        .zip(&files)
        .map(|(name, bytes)| json!({"name":name,"size":bytes.len(),"sha256":hash(bytes)}))
        .collect();
    if fault == Fault::File {
        described[0]["sha256"] = json!(hash(b"other"));
    }
    let payload = json!({
        "kind":"summary",
        "schema": if fault == Fault::Schema { 2 } else { 1 },
        "version":version,
        "model": if fault == Fault::Model { "gemma-4-E4B-it-qat-q4_0" } else { MODEL },
        "parts":listed,
        "files":described,
    })
    .to_string();
    let mut signature = key().sign(payload.as_bytes()).to_bytes();
    if fault == Fault::Signature {
        signature[0] ^= 1;
    }
    let envelope = json!({"payload":payload,"signature":STANDARD.encode(signature)});
    Release {
        envelope: envelope.to_string().into_bytes(),
        parts,
    }
}

struct Interrupted;
impl Read for Interrupted {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::ConnectionReset.into())
    }
}

fn serve(release: &Release, fault: Fault, name: &str) -> Result<Box<dyn Read>> {
    if fault == Fault::Offline {
        return Err(ureq::Error::Io(io::ErrorKind::NotConnected.into()).into());
    }
    if name == MANIFEST {
        return Ok(Box::new(Cursor::new(release.envelope.clone())));
    }
    let index = release
        .parts
        .iter()
        .position(|(part, _)| part == name)
        .expect("listed part");
    let mut bytes = release.parts[index].1.clone();
    match (fault, index) {
        (Fault::Missing, 1) => return Err(ureq::Error::StatusCode(404).into()),
        (Fault::Swapped, 0) => bytes = release.parts[1].1.clone(),
        (Fault::Truncated, 1) => drop(bytes.pop()),
        (Fault::Hash, 0) => bytes[0] ^= 1,
        (Fault::Interrupted, 1) => {
            return Ok(Box::new(
                Cursor::new(bytes[..3].to_vec()).chain(Interrupted),
            ));
        }
        _ => {}
    }
    Ok(Box::new(Cursor::new(bytes)))
}

fn install_with(
    folder: &Path,
    version: u32,
    fault: Fault,
    fetched: &RefCell<Vec<String>>,
    staged: impl FnOnce(),
) -> Result<Duration> {
    let release = release(version, fault);
    let space: fn(&Path, u64) -> io::Result<()> = if fault == Fault::Disk {
        |_: &Path, _| Err(io::ErrorKind::StorageFull.into())
    } else {
        |_: &Path, _| Ok(())
    };
    update(
        folder,
        &key().verifying_key(),
        &|name| {
            fetched.borrow_mut().push(name.into());
            serve(&release, fault, name)
        },
        &Transfer::default(),
        space,
        || {
            staged();
            exclusive(folder)
        },
        |_| {},
    )
}

fn install(folder: &Path, version: u32, fault: Fault, staged: impl FnOnce()) -> Result<Duration> {
    install_with(folder, version, fault, &RefCell::default(), staged)
}

fn due(folder: &Path) {
    File::options()
        .write(true)
        .open(folder.join("checked"))
        .unwrap()
        .set_modified(SystemTime::now() - asset::DAY)
        .unwrap();
}

fn version(folder: &Path) -> Option<u32> {
    installed(folder, &key().verifying_key())
        .ok()
        .map(|(_, m)| m.version)
}

fn leftovers(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("summary.part-") || name == "package-2")
        .collect()
}

#[test]
fn a_verified_install_holds_the_assembled_files_and_the_signed_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let events = crate::diagnostics::capture(|| {
        assert_eq!(install(folder, 1, Fault::None, || {}).unwrap(), asset::DAY);
    });
    let (path, m) = installed(folder, &key().verifying_key()).unwrap();
    assert!(path.is_absolute());
    let files = contents(1, Fault::None);
    for (name, bytes) in FILES.iter().zip(&files) {
        assert_eq!(&fs::read(path.join(name)).unwrap(), bytes);
    }
    assert_eq!(m.model, MODEL);
    assert_eq!(m.gguf().sha256, hash(&files[0]));
    assert_eq!(m.bytes(), files.concat().len() as u64);
    assert!(
        matches!(&events[..], [fermata_core::diagnostics::Event::MusicDownload(
        fermata_core::diagnostics::MusicDownload::Installed {asset: MusicAsset::Summary,
        old_version: None, new_version: 1, compressed_bytes, ..}
    )] if *compressed_bytes == m.bytes())
    );
    assert!(!folder.join(PARTS).exists());
    // Same-size corruption fails on open.
    fs::write(path.join("NOTICE.txt"), b"Gemma NOTICE").unwrap();
    assert!(installed(folder, &key().verifying_key()).is_err());
}

#[test]
fn cancellation_interrupts_hashing_without_invalidating_the_install() {
    let dir = tempfile::tempdir().unwrap();
    let model = SummaryModel::start(dir.path().join("summary"));
    install(&model.folder, 1, Fault::None, || {}).unwrap();
    model.ready.store(true, Ordering::Release);
    let cancel = Cancel::default();
    cancel.cancel();
    assert!(check_install(&model.folder, &key().verifying_key(), &cancel).is_err());
    assert!(model.open(&cancel).unwrap().is_none());
    assert!(model.ready());
    assert!(installed(&model.folder, &key().verifying_key()).is_ok());
}

#[test]
fn failures_leave_the_active_version_and_retry_schedule_intact() {
    for fault in FAULTS {
        for installed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path();
            if installed {
                install(folder, 1, Fault::None, || {}).unwrap();
                due(folder);
            }
            assert!(install(folder, 2, fault, || panic!("validated {fault:?}")).is_err());
            assert_eq!(asset::active(folder).unwrap(), installed.then_some(1));
            assert_eq!(version(folder), installed.then_some(1));
            let wait = if installed {
                86400
            } else if fault == Fault::Disk {
                21600
            } else {
                60
            };
            let left = asset::wait(folder, installed).unwrap().as_secs();
            assert!((wait - 5..=wait).contains(&left), "{fault:?}: {left}");
            let checked: Value =
                serde_json::from_slice(&fs::read(folder.join("checked")).unwrap()).unwrap();
            let counted =
                !installed && !matches!(fault, Fault::Disk | Fault::Offline | Fault::Interrupted);
            assert_eq!(checked["failures"], u32::from(counted), "{fault:?}");
            assert_eq!(leftovers(folder), Vec::<String>::new(), "{fault:?}");
        }
    }
}

#[test]
fn reconnecting_resumes_after_the_last_verified_part() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let fetched = RefCell::default();
    assert!(install_with(folder, 1, Fault::Offline, &fetched, || {}).is_err());
    assert!(asset::wait(folder, false).unwrap() <= asset::RETRY);
    due(folder);
    assert!(install_with(folder, 1, Fault::Interrupted, &fetched, || {}).is_err());
    let parts = folder.join(PARTS);
    let names = |dir: &Path| -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    // The partial second part is dropped.
    assert_eq!(names(&parts), ["summary-1.gguf.part-1"]);
    // A part damaged on disk downloads again.
    fs::write(parts.join("summary-1.gguf.part-1"), b"GGUF wx").unwrap();
    due(folder);
    fetched.borrow_mut().clear();
    assert!(install_with(folder, 1, Fault::Interrupted, &fetched, || {}).is_err());
    assert_eq!(
        fetched.borrow()[..3],
        [MANIFEST, "summary-1.gguf.part-1", "summary-1.gguf.part-2"]
    );
    due(folder);
    fetched.borrow_mut().clear();
    assert_eq!(
        install_with(folder, 1, Fault::None, &fetched, || {}).unwrap(),
        asset::DAY
    );
    let fetched = fetched.into_inner();
    assert_eq!(fetched[..2], [MANIFEST, "summary-1.gguf.part-2"]);
    assert!(!fetched.iter().any(|name| name == "summary-1.gguf.part-1"));
    assert_eq!(version(folder), Some(1));
    assert!(!parts.exists());
}

#[test]
fn a_newer_manifest_drops_parts_of_an_unfinished_version() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    assert!(install(folder, 1, Fault::Interrupted, || {}).is_err());
    fs::write(folder.join(PARTS).join("stray"), b"x").unwrap();
    due(folder);
    install(folder, 2, Fault::None, || {}).unwrap();
    assert_eq!(version(folder), Some(2));
    assert!(!folder.join(PARTS).exists());
    // An install that is already current leaves nothing staged.
    due(folder);
    fs::create_dir(folder.join(PARTS)).unwrap();
    assert_eq!(
        install(folder, 2, Fault::None, || panic!()).unwrap(),
        asset::DAY
    );
    assert!(!folder.join(PARTS).exists());
}

#[test]
fn progress_spans_every_part_and_counts_reused_ones() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let transfer = Transfer::default();
    let release = release(1, Fault::None);
    let total: usize = release.parts.iter().map(|(_, b)| b.len()).sum();
    let seen = RefCell::new(Vec::new());
    let m = Manifest::read(release.envelope.as_slice(), &key().verifying_key()).unwrap();
    let (first, bytes) = &release.parts[0];
    fs::create_dir(folder.join(PARTS)).unwrap();
    fs::write(folder.join(PARTS).join(first), bytes).unwrap();
    download(
        folder,
        &m,
        &|name| {
            seen.borrow_mut().push(transfer.percent());
            serve(&release, Fault::None, name)
        },
        &transfer,
        |_, required| {
            assert_eq!(required, 32 - 7 + 32);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(total, 32);
    assert_eq!(transfer.percent(), None);
    assert_eq!(seen.into_inner(), [Some(21), Some(43), Some(65), Some(87)]);
}

#[test]
fn an_update_stages_during_a_run_and_activates_after_the_last_lease() {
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
        assert_eq!(asset::active(folder).unwrap(), Some(1));
        assert!(folder.join("package-1/model.gguf").exists());
        assert!(folder.join("package-2/model.gguf").exists());
        drop(second);
        task.join().unwrap();
    });
    assert_eq!(version(folder), Some(2));
    assert!(!folder.join("package-1").exists());
}

#[test]
fn request_is_lazy_and_a_failed_open_clears_readiness() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("summary");
    let model = SummaryModel::start(folder.clone());
    assert!(!model.started());
    assert!(model.open(&Cancel::default()).is_err());
    assert!(!model.ready() && !folder.exists());
    // An offline first use leaves nothing usable.
    let (wait, available) = refresh(
        &folder,
        &asset::pinned_key(),
        &|_| Err(ureq::Error::Io(io::ErrorKind::NotConnected.into()).into()),
        &model.ready,
        &model.transfer,
    );
    assert!(!available && !model.ready());
    assert!(wait <= asset::RETRY);
    // A relaunch resumes the first download.
    assert!(folder.join("writer.lock").exists());
    // An install that breaks after it was ready fails to open and is no longer ready.
    model.ready.store(true, Ordering::Release);
    assert!(model.open(&Cancel::default()).is_err());
    assert!(!model.ready());
}

#[test]
fn a_failed_gate_keeps_the_active_version_and_the_staged_parts() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    install(folder, 1, Fault::None, || {}).unwrap();
    due(folder);
    let release = release(2, Fault::None);
    let fetched = RefCell::new(Vec::new());
    let result = update(
        folder,
        &key().verifying_key(),
        &|name| {
            fetched.borrow_mut().push(name.to_owned());
            serve(&release, Fault::None, name)
        },
        &Transfer::default(),
        |_, _| Ok(()),
        || -> Result<File> { Err("gate".into()) },
        |_| {},
    );
    assert!(result.is_err());
    assert_eq!(version(folder), Some(1));
    assert!(!folder.join("package-2").exists());
    assert_eq!(fs::read_dir(folder.join(PARTS)).unwrap().count(), 5);
    // The retry reassembles from the staged parts.
    due(folder);
    fetched.borrow_mut().clear();
    install_with(folder, 2, Fault::None, &fetched, || {}).unwrap();
    assert_eq!(fetched.into_inner(), [MANIFEST]);
    assert_eq!(version(folder), Some(2));
}

/// Installs a locally built release and runs one short generation with it. Set
/// `FERMATA_SUMMARY_PACKAGE` to the folder holding `summary.json` and its parts.
#[test]
fn signed_package_loads_in_the_bundled_runtime() {
    use fermata_core::import::Cancel;
    use fermata_core::language::{Model, Request};
    use std::time::Instant;

    let Some(source) = std::env::var_os("FERMATA_SUMMARY_PACKAGE") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let model = SummaryModel::start(dir.path().join("summary"));
    let start = Instant::now();
    let (delay, available) = refresh(
        &model.folder,
        &asset::pinned_key(),
        &|name| Ok(Box::new(File::open(Path::new(&source).join(name))?)),
        &model.ready,
        &model.transfer,
    );
    assert_eq!(delay, asset::DAY);
    assert!(available && model.ready());
    let installed = start.elapsed();
    let start = Instant::now();
    let opened = model.open(&Cancel::default()).unwrap().unwrap();
    println!("install {installed:?}, open {:?}", start.elapsed());
    assert_eq!((opened.version, opened.model.as_str()), (1, MODEL));
    // The upstream file at the revision `tools/summary/build.py` pins.
    assert_eq!(
        opened.sha256,
        "fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634"
    );
    let schema = json!({
        "type":"object",
        "properties":{"text":{"type":"string","maxLength":60}},
        "required":["text"],
    });
    let prompt = "<|turn>user\nReply in JSON. Put one short Korean sentence about the weather in \
                  `text`.<turn|>\n<|turn>model\n";
    let start = Instant::now();
    let done = crate::language::Runtime::bundled()
        .unwrap()
        .run(&opened.gguf, 4096, &Cancel::default(), |session, _| {
            let tokens = session.tokens(prompt)?;
            let reply = session.generate(&Request {
                prompt,
                json_schema: &schema,
                temperature: 0.,
                top_k: 1,
                top_p: 1.,
                seed: 42,
                output_tokens: 128,
            })?;
            Ok((tokens, reply))
        })
        .unwrap();
    let generated = start.elapsed();
    assert!(done.value.1["text"].as_str().is_some_and(|t| !t.is_empty()));
    println!(
        "{:?} run {generated:?} with fallback {:?}, prompt tokens {}",
        done.device, done.fallback, done.value.0
    );
    drop(opened);
}
