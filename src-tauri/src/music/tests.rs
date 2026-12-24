use std::fs::File;
use std::io::Cursor;
use std::time::SystemTime;

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use rsa::sha2::{Digest, Sha256};
use serde_json::{Value, json};

use super::*;

const FIRST: i64 = 2026120100000001;
const NEXT: i64 = FIRST + 1;

fn content(bytes: &[u8]) -> Value {
    json!({"size": bytes.len(), "sha256": asset::hex(&Sha256::digest(bytes))})
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    None,
    Offline,
    Interrupted,
    Signature,
    Truncated,
    CompressedHash,
    ExpandedHash,
    CompressedSize,
    ExpandedSize,
    Schema,
    DatabaseSchema,
    MissingTable,
    InvalidSqlite,
    WrongKind,
    WrongVersion,
    UnsafeName,
    SwitchBlocked,
}

fn update(folder: &Path, version: i64, fault: Fault) -> Result<Duration> {
    let key = SigningKey::from_bytes(&[11; 32]);
    assert_ne!(key.verifying_key(), asset::pinned_key());
    let path = folder.join("fixture.sqlite");
    let db = Connection::open(&path)?;
    // Its bytes are read right after, so it needs no commit that survives a power loss.
    db.execute_batch("PRAGMA synchronous = OFF; BEGIN")?;
    db.execute_batch(include_str!("../../../tools/songdb/schema.sql"))?;
    db.execute("INSERT INTO meta VALUES (?, ?)", (version, version / 100))?;
    if fault == Fault::WrongVersion {
        db.execute_batch("UPDATE meta SET version = version + 1")?;
    }
    if fault == Fault::DatabaseSchema {
        db.execute_batch("PRAGMA user_version=2")?;
    }
    if fault == Fault::MissingTable {
        db.execute_batch("DROP TABLE title_key")?;
    }
    db.execute_batch("COMMIT")?;
    drop(db);
    let mut bytes = fs::read(&path)?;
    fs::remove_file(path)?;
    if fault == Fault::InvalidSqlite {
        bytes.fill(0);
    }
    let mut compressed = zstd::encode_all(&bytes[..], 1)?;
    let name = format!("songdb-{version}.sqlite.zst");
    let mut manifest = json!({
        "version": version, "dump": version / 100, "kind": "songdb", "schema": SCHEMA,
        "name": name, "expanded": content(&bytes), "compressed": content(&compressed),
    });
    match fault {
        Fault::CompressedHash => manifest["compressed"]["sha256"] = json!("0".repeat(64)),
        Fault::ExpandedHash => manifest["expanded"]["sha256"] = json!("0".repeat(64)),
        Fault::CompressedSize => manifest["compressed"]["size"] = json!(compressed.len() - 1),
        Fault::ExpandedSize => manifest["expanded"]["size"] = json!(bytes.len() - 1),
        Fault::Truncated => compressed.truncate(compressed.len() / 2),
        Fault::Schema => manifest["schema"] = json!(2),
        Fault::WrongKind => manifest["kind"] = json!("detector"),
        Fault::UnsafeName => manifest["name"] = json!("../other"),
        Fault::SwitchBlocked => fs::create_dir(folder.join("active.tmp"))?,
        _ => {}
    }
    let payload = manifest.to_string();
    let mut signature = key.sign(payload.as_bytes()).to_bytes();
    if fault == Fault::Signature {
        signature[0] ^= 1;
    }
    let envelope = json!({"payload": payload, "signature": STANDARD.encode(signature)});
    check(folder, &key.verifying_key(), &|url| {
        if fault == Fault::Offline {
            return Err(ureq::Error::Io(io::ErrorKind::NotConnected.into()).into());
        }
        if url == "songdb.json" {
            return Ok(Box::new(Cursor::new(envelope.to_string())));
        }
        assert_eq!(url, name);
        if fault == Fault::Interrupted {
            return Ok(Box::new(
                Cursor::new(compressed[..50].to_vec()).chain(Disconnect),
            ));
        }
        Ok(Box::new(Cursor::new(compressed.clone())))
    })
}

struct Disconnect;
impl Read for Disconnect {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::ConnectionReset.into())
    }
}

pub(super) fn due(folder: &Path) {
    File::options()
        .write(true)
        .open(folder.join("checked"))
        .unwrap()
        .set_modified(SystemTime::now() - DAY)
        .unwrap();
}

#[test]
fn first_install_and_update_fail_closed() {
    for fault in [
        Fault::Offline,
        Fault::Interrupted,
        Fault::Signature,
        Fault::Truncated,
        Fault::CompressedHash,
        Fault::ExpandedHash,
        Fault::CompressedSize,
        Fault::ExpandedSize,
        Fault::Schema,
        Fault::DatabaseSchema,
        Fault::MissingTable,
        Fault::InvalidSqlite,
        Fault::WrongKind,
        Fault::WrongVersion,
        Fault::UnsafeName,
        Fault::SwitchBlocked,
    ] {
        for installed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path();
            let old = database(folder, FIRST);
            let original = installed.then(|| {
                update(folder, FIRST, Fault::None).unwrap();
                due(folder);
                fs::read(&old).unwrap()
            });
            assert!(
                update(folder, NEXT, fault).is_err(),
                "{fault:?}, installed={installed}"
            );
            assert_eq!(active(folder).unwrap(), installed.then_some(FIRST));
            assert_eq!(fs::read(old).ok(), original);
            assert!(!database(folder, NEXT).exists());
            assert!(!folder.join("songdb.part").exists());
            assert!(!folder.join("songdb.part.zst").exists());
        }
    }
}

#[test]
fn first_install_reloads_the_streak_and_resets_it_on_success() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let remaining = || check(folder, &asset::pinned_key(), &|_| panic!("retried early")).unwrap();
    for (fault, seconds) in [
        (Fault::Signature, 60),
        (Fault::Offline, 60),
        (Fault::Interrupted, 60),
        (Fault::SwitchBlocked, 21600),
        (Fault::CompressedHash, 300),
        (Fault::CompressedSize, 1800),
        (Fault::Schema, 7200),
        (Fault::Signature, 21600),
        (Fault::Signature, 21600),
    ] {
        assert!(update(folder, FIRST, fault).is_err());
        assert!(
            (seconds - 5..=seconds).contains(&remaining().as_secs()),
            "{fault:?}"
        );
        if fault == Fault::SwitchBlocked {
            fs::remove_dir(folder.join("active.tmp")).unwrap();
        }
        due(folder);
    }
    update(folder, FIRST, Fault::None).unwrap();
    assert!(remaining() > DAY - RETRY);
    fs::remove_file(database(folder, FIRST)).unwrap();
    assert!(update(folder, FIRST, Fault::Signature).is_err());
    assert!(remaining() <= RETRY);
}

#[test]
fn installed_failure_still_waits_a_day() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    update(folder, FIRST, Fault::None).unwrap();
    due(folder);
    assert!(update(folder, NEXT, Fault::Offline).is_err());
    assert!(asset::wait(folder, true).unwrap() > DAY - RETRY);
}

#[test]
fn reconnect_daily_check_open_reader_and_no_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    assert!(update(folder, FIRST, Fault::Offline).is_err());
    due(folder);
    update(folder, FIRST, Fault::None).unwrap();
    check(folder, &asset::pinned_key(), &|_| {
        panic!("checked twice today")
    })
    .unwrap();
    let reader =
        Connection::open_with_flags(database(folder, FIRST), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    due(folder);
    update(folder, NEXT, Fault::None).unwrap();
    assert_eq!(active(folder).unwrap(), Some(NEXT));
    assert_eq!(
        reader
            .query_one("SELECT version FROM meta", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        FIRST
    );
    drop(reader);
    fs::write(folder.join("songdb.part"), b"crash").unwrap();
    check(folder, &asset::pinned_key(), &|_| {
        panic!("unexpected fetch")
    })
    .unwrap();
    assert!(!database(folder, FIRST).exists());
    assert!(!folder.join("songdb.part").exists());
    due(folder);
    update(folder, FIRST, Fault::None).unwrap();
    assert_eq!(active(folder).unwrap(), Some(NEXT));
}

#[test]
fn download_events_skip_unchanged_versions_and_keep_repeated_failures() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let events = crate::diagnostics::capture(|| {
        for _ in 0..2 {
            let error = update(folder, FIRST, Fault::Signature).unwrap_err();
            failed_download(MusicAsset::Songdb, folder, false, error.as_ref());
            due(folder);
        }
        for version in [FIRST, FIRST, NEXT] {
            update(folder, version, Fault::None).unwrap();
            due(folder);
        }
    });
    assert!(
        matches!(events.as_slice(), [
        Event::MusicDownload(MusicDownload::Failed {
            asset: MusicAsset::Songdb, failure: first, wait_seconds: 55..=60,
        }),
        Event::MusicDownload(MusicDownload::Failed {
            asset: MusicAsset::Songdb, failure: second, wait_seconds: 295..=300,
        }),
        Event::MusicDownload(MusicDownload::Installed {
            asset: MusicAsset::Songdb, old_version: None, new_version: FIRST, compressed_bytes: 1.., ..
        }),
        Event::MusicDownload(MusicDownload::Installed {
            asset: MusicAsset::Songdb, old_version: Some(FIRST), new_version: NEXT, compressed_bytes: 1.., ..
        }),
    ] if first == "signature" && second == first),
        "{events:?}"
    );
}
