//! App-wide catalog. No Workspace, Archive or automation setting is needed.
mod asset;
pub mod setlists;
#[cfg(test)]
mod tests;

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ed25519_dalek::VerifyingKey;
use fermata_core::diagnostics::{Event, Tool, ToolOutcome};
use rusqlite::{Connection, OpenFlags};

use asset::{Content, Result};
use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    kind: String,
    name: String,
    version: i64,
    dump: i64,
    schema: u32,
    compressed: Content,
    expanded: Content,
}

const DAY: Duration = Duration::from_secs(86400);
const RETRY: Duration = Duration::from_secs(60);
const BACKOFF: Duration = Duration::from_secs(6 * 3600);
const SCHEMA: u32 = 1;

#[cfg_attr(test, expect(dead_code, reason = "only the app starts the worker"))]
pub fn start(music: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("songdb".into())
        .spawn(move || {
            let folder = music.join("songdb");
            let fetch = asset::github();
            let key = asset::pinned_key();
            let mut last = None;
            loop {
                let (wait, failure) = match check(&folder, &key, &fetch) {
                    Ok(wait) => (wait, None),
                    Err(error) => (RETRY, Some(failure_kind(error.as_ref()))),
                };
                if let Some(reason) = failure
                    && failure != last
                {
                    crate::diagnostics::emit(Event::Tool(Tool::Check {
                        manual: false,
                        channel: "songdb".into(),
                        outcome: ToolOutcome::Failed,
                        tag: None,
                        failure: Some(reason.into()),
                    }));
                }
                last = failure;
                // Recheck the wall clock after resume, even on systems whose timers pause.
                let due = std::time::SystemTime::now() + wait;
                while let Ok(left) = due.duration_since(std::time::SystemTime::now()) {
                    if left > wait {
                        break;
                    }
                    std::thread::park_timeout(left.min(RETRY));
                }
            }
        });
}

// Errors may include a local path or a signed download URL. Log only the category.
fn failure_kind(error: &(dyn std::error::Error + 'static)) -> &'static str {
    if error.is::<ureq::Error>() {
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

fn database(folder: &Path, version: i64) -> PathBuf {
    folder.join(format!("songdb-{version}.sqlite"))
}

fn active(folder: &Path) -> Result<Option<i64>> {
    match fs::read_to_string(folder.join("active")) {
        Ok(text) => Ok(text.trim().parse().ok()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn check(
    folder: &Path,
    key: &VerifyingKey,
    fetch: &impl Fn(&str) -> Result<Box<dyn Read>>,
) -> Result<Duration> {
    fs::create_dir_all(folder)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("writer.lock"))?;
    lock.try_lock()?;
    let current = active(folder)?.filter(|&v| database(folder, v).is_file());
    collect(folder, current);
    let marker = folder.join("checked");
    let elapsed = fs::metadata(&marker)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|checked| checked.elapsed().ok());
    let interval = if current.is_some() { DAY } else { BACKOFF };
    if let Some(age) = elapsed
        && age < interval
    {
        return Ok(interval - age);
    }
    // Retry offline startup promptly. Once the server responds, throttle even a failed
    // first install across restarts, before spending bandwidth on the payload.
    let response = fetch("songdb.json");
    if current.is_some()
        || response.is_ok()
        || response.as_ref().is_err_and(|e| {
            matches!(
                e.downcast_ref::<ureq::Error>(),
                Some(ureq::Error::StatusCode(_))
            )
        })
    {
        fs::write(&marker, b"checked")?;
    }
    let manifest: Manifest = asset::verify(response?, key)?;
    if manifest.kind != "songdb"
        || manifest.schema != SCHEMA
        || manifest.dump <= 0
        || manifest.version / 100 != manifest.dump
        || manifest.version % 100 <= 0
        || manifest.name != format!("songdb-{}.sqlite.zst", manifest.version)
        || !(1..=256_000_000).contains(&manifest.compressed.size)
        || !(1..=512_000_000).contains(&manifest.expanded.size)
    {
        return Err("unsupported song database manifest".into());
    }
    if current.is_some_and(|version| version >= manifest.version) {
        return Ok(DAY);
    }
    install(folder, &manifest, fetch(&manifest.name)?)?;
    collect(folder, Some(manifest.version));
    Ok(DAY)
}

fn install(folder: &Path, manifest: &Manifest, input: impl Read) -> Result<()> {
    let staged = folder.join("songdb.part");
    let destination = database(folder, manifest.version);
    let result = asset::stage(input, &manifest.compressed, &manifest.expanded, &staged)
        .and_then(|()| validate(&staged, manifest))
        .and_then(|()| Ok(fs::rename(&staged, &destination)?));
    if let Err(error) = result {
        let _ = fs::remove_file(staged);
        return Err(error);
    }
    if let Err(error) = asset::activate(folder, manifest.version) {
        let _ = fs::remove_file(destination);
        let _ = fs::remove_file(folder.join("active.tmp"));
        return Err(error.into());
    }
    Ok(())
}

fn validate(path: &Path, manifest: &Manifest) -> Result<()> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let schema: u32 = db.query_one("PRAGMA user_version", [], |row| row.get(0))?;
    let meta: (i64, i64) = db.query_one("SELECT version, dump FROM meta", [], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    if schema != manifest.schema
        || meta != (manifest.version, manifest.dump)
        || db.query_one("PRAGMA quick_check", [], |row| row.get::<_, String>(0))? != "ok"
    {
        return Err("invalid song database".into());
    }
    db.prepare("SELECT r.id, r.mbid, r.name, r.credit, r.length, a.id, a.mbid, a.name, a.sort_name,
        w.id, w.mbid, w.name, ra.recording_id, ra.position, ra.artist_id, ra.credited_as,
        rw.recording_id, rw.work_id, rw.cover, rw.live, wa.work_id, wa.artist_id,
        t.key, t.recording_id, t.basis, k.key, k.artist_id, d.kind, d.old_mbid, d.new_mbid,
        aa.artist_id, aa.name, ar.recording_id, ar.name, aw.work_id, aw.name
        FROM recording r, artist a, work w, recording_artist ra, recording_work rw, work_artist wa,
        title_key t, artist_key k, redirect d, artist_alias aa, recording_alias ar, work_alias aw LIMIT 0")?;
    Ok(())
}

// Retry cleanup on startup and each due check. A Windows reader may still hold an old version.
fn collect(folder: &Path, active: Option<i64>) {
    for name in ["songdb.part", "songdb.part.zst", "active.tmp"] {
        let _ = fs::remove_file(folder.join(name));
    }
    let Some(active) = active else { return };
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(version) = name
            .to_str()
            .and_then(|s| s.strip_prefix("songdb-"))
            .and_then(|s| s.strip_suffix(".sqlite"))
            .and_then(|s| s.parse::<i64>().ok())
            && version < active
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}
