//! The signed summary model. Release assets stay under GitHub's 2 GiB limit, so the
//! manifest lists parts whose concatenation holds the GGUF and its notices in order.
use crate::asset::{
    self, Content, Result,
    demand::{Fetch, OnDemand, check_space, exclusive},
    package::Transfer,
};
use ed25519_dalek::VerifyingKey;
use fermata_core::diagnostics::MusicAsset;
use fermata_core::import::Cancel;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const KIND: &str = "summary";
const MANIFEST: &str = "summary.json";
/// Prompts and grammars are written for this model, so a different one needs a new app.
pub(crate) const MODEL: &str = "gemma-4-E2B-it-qat-q4_0";
const FILES: [&str; 3] = ["model.gguf", "LICENSE", "NOTICE.txt"];
const PART_LIMIT: u64 = (2 << 30) - 1;
const LIMIT: u64 = 8_000_000_000;
/// Verified parts of an unfinished download, kept across attempts and launches.
const PARTS: &str = "parts";

#[derive(Deserialize)]
pub(crate) struct Manifest {
    kind: String,
    schema: u32,
    pub version: u32,
    pub model: String,
    parts: Vec<Entry>,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    #[serde(flatten)]
    content: Content,
}

impl Manifest {
    fn read(input: impl Read, key: &VerifyingKey) -> Result<Self> {
        let m: Self = asset::verify(input, key)?;
        let total = m.parts.iter().map(|p| p.content.size).sum::<u64>();
        if m.kind != KIND
            || m.schema != 1
            || m.version < 1
            || m.model != MODEL
            || m.parts.is_empty()
            || m.parts.iter().enumerate().any(|(i, p)| {
                p.name != format!("{KIND}-{}.gguf.part-{}", m.version, i + 1)
                    || !(1..=PART_LIMIT).contains(&p.content.size)
            })
            || m.files.len() != FILES.len()
            || m.files
                .iter()
                .zip(FILES)
                .any(|(f, name)| f.name != name || !(1..=LIMIT).contains(&f.content.size))
            || total > LIMIT
            || m.files.iter().map(|f| f.content.size).sum::<u64>() != total
        {
            return Err("unsupported summary manifest".into());
        }
        Ok(m)
    }

    /// The assembled GGUF, which the summary record cites.
    pub(crate) fn gguf(&self) -> &Content {
        &self.files[0].content
    }

    fn bytes(&self) -> u64 {
        self.parts.iter().map(|p| p.content.size).sum()
    }
}

fn verified(path: &Path, content: &Content) -> Result<()> {
    asset::checked_copy(File::open(path)?, io::sink(), content)
}

/// Rechecks every file, so same-size corruption fails before a run.
fn installed(folder: &Path, key: &VerifyingKey) -> Result<(PathBuf, Manifest)> {
    check_install(folder, key, &Cancel::default())
}

/// Check cancellation between the hash reader's 64 KiB blocks.
struct Cancellable<'a>(File, &'a Cancel);

impl Read for Cancellable<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.1.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.0.read(buffer)
    }
}

fn check_install(
    folder: &Path,
    key: &VerifyingKey,
    cancel: &Cancel,
) -> Result<(PathBuf, Manifest)> {
    let slot = asset::active(folder)?.ok_or("no active model")?;
    let path = folder.join(format!("package-{slot}"));
    let m = Manifest::read(File::open(path.join(MANIFEST))?, key)?;
    for file in &m.files {
        let reader = Cancellable(File::open(path.join(&file.name))?, cancel);
        asset::checked_copy(reader, io::sink(), &file.content)?;
    }
    Ok((std::path::absolute(path)?, m))
}

fn gguf(path: &Path) -> Result<()> {
    let mut magic = [0; 4];
    File::open(path.join(FILES[0]))?.read_exact(&mut magic)?;
    if &magic != b"GGUF" {
        return Err("not a GGUF model".into());
    }
    Ok(())
}

/// Leaves the active package and the staged parts. A file a run still maps stays until a
/// later refresh.
fn collect(folder: &Path, keep: Option<i64>) -> Result<()> {
    let prefix = format!("{KIND}.part-");
    let _ = fs::remove_file(folder.join("active.tmp"));
    for entry in fs::read_dir(folder)?.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let old = name
            .strip_prefix("package-")
            .and_then(|n| n.parse::<i64>().ok())
            .is_some_and(|slot| Some(slot) != keep);
        if old || name.starts_with(&prefix) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    Ok(())
}

fn clear_parts(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder.join(PARTS)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Downloads the parts this manifest still needs and returns their folder.
fn download(
    folder: &Path,
    m: &Manifest,
    fetch: Fetch<'_>,
    transfer: &Transfer,
    space: fn(&Path, u64) -> io::Result<()>,
) -> Result<PathBuf> {
    let parts = folder.join(PARTS);
    fs::create_dir_all(&parts)?;
    // Drop leftovers of another version and partial writes. Keep each part that still matches.
    for entry in fs::read_dir(&parts)?.flatten() {
        let name = entry.file_name();
        if !m.parts.iter().any(|p| name.to_str() == Some(&p.name)) {
            let path = entry.path();
            let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir_all(&path));
        }
    }
    let mut staged = 0;
    let mut missing = Vec::new();
    for part in &m.parts {
        let path = parts.join(&part.name);
        if path.is_file() && verified(&path, &part.content).is_ok() {
            staged += part.content.size;
        } else {
            let _ = fs::remove_file(&path);
            missing.push(part);
        }
    }
    // Assembly copies every byte once more before the parts go.
    space(folder, m.bytes() - staged + m.bytes())?;
    let progress = transfer.start(m.bytes(), staged);
    for part in missing {
        let path = parts.join(&part.name);
        let partial = path.with_added_extension("tmp");
        asset::copy(progress.track(fetch(&part.name)?), &partial, &part.content).inspect_err(
            |_| {
                let _ = fs::remove_file(&partial);
            },
        )?;
        fs::rename(partial, path)?;
    }
    Ok(parts)
}

/// Splits the verified parts into the package's files and checks each one.
fn assemble(parts: &Path, m: &Manifest, staging: &Path) -> Result<()> {
    let mut input: Box<dyn Read> = Box::new(io::empty());
    for part in &m.parts {
        input = Box::new(input.chain(File::open(parts.join(&part.name))?));
    }
    for file in &m.files {
        let mut dest = File::create(staging.join(&file.name))?;
        asset::checked_copy(
            (&mut input).take(file.content.size),
            &mut dest,
            &file.content,
        )?;
        dest.sync_all()?;
    }
    if input.read(&mut [0])? != 0 {
        return Err("oversize summary parts".into());
    }
    gguf(staging)
}

/// Validation runs before `gate`, which waits for runs to end and is held through activation
/// and cleanup.
fn update<G>(
    folder: &Path,
    key: &VerifyingKey,
    fetch: Fetch<'_>,
    transfer: &Transfer,
    space: fn(&Path, u64) -> io::Result<()>,
    gate: impl FnOnce() -> Result<G>,
    mut report: impl FnMut(Option<&Manifest>),
) -> Result<Duration> {
    let _lock = asset::writer(folder)?;
    let active = asset::active(folder)?;
    collect(folder, active)?;
    let installed = installed(folder, key).ok().map(|(_, m)| m);
    report(installed.as_ref());
    let current = installed.map(|m| m.version);
    asset::attempt(folder, MusicAsset::Summary, current.map(i64::from), || {
        let mut envelope = Vec::new();
        fetch(MANIFEST)?
            .take(asset::LIMIT + 1)
            .read_to_end(&mut envelope)
            .map_err(ureq::Error::Io)?;
        let m = Manifest::read(envelope.as_slice(), key)?;
        if current.is_some_and(|v| v >= m.version) {
            let _ = clear_parts(folder);
            return Ok(None);
        }
        let parts = download(folder, &m, fetch, transfer, space)?;
        let staging = tempfile::Builder::new()
            .prefix(&format!("{KIND}.part-"))
            .tempdir_in(folder)?;
        assemble(&parts, &m, staging.path())?;
        // The parts go after activation, so a lost manifest would mean a full download.
        {
            let mut manifest = File::create(staging.path().join(MANIFEST))?;
            manifest.write_all(&envelope)?;
            manifest.sync_all()?;
        }
        let mut slot = active.unwrap_or_default();
        let target = loop {
            slot = slot.checked_add(1).ok_or("invalid package slot")?;
            let path = folder.join(format!("package-{slot}"));
            if !path.try_exists()? {
                break path;
            }
        };
        fs::rename(staging.path(), &target)?;
        let _guard = gate()
            .and_then(|guard| {
                asset::activate(folder, slot)?;
                Ok(guard)
            })
            .inspect_err(|_| {
                let _ = fs::remove_dir_all(&target);
            })?;
        report(Some(&m));
        // Activation has committed. A later refresh retries cleanup.
        let _ = clear_parts(folder);
        let _ = collect(folder, Some(slot));
        Ok(Some((i64::from(m.version), m.bytes())))
    })
}

fn refresh(
    folder: &Path,
    key: &VerifyingKey,
    fetch: Fetch<'_>,
    ready: &AtomicBool,
    transfer: &Transfer,
) -> (Duration, bool) {
    let mut status = None;
    let result = update(
        folder,
        key,
        fetch,
        transfer,
        check_space,
        || exclusive(folder),
        |current| {
            status = Some(current.is_some());
            ready.store(current.is_some(), Ordering::Release);
        },
    );
    // Even if the writer lock or cleanup failed, an intact install can still run.
    let installed = status.unwrap_or_else(|| {
        let available = installed(folder, key).is_ok();
        ready.store(available, Ordering::Release);
        available
    });
    let delay = result.unwrap_or_else(|error| {
        asset::failed_download(MusicAsset::Summary, folder, installed, error.as_ref())
    });
    (delay, installed)
}

/// A verified model and the lease that keeps an update from replacing it.
pub(crate) struct Opened {
    /// The absolute path of the GGUF to pass to [`super::Runtime::run`].
    pub gguf: PathBuf,
    pub version: u32,
    pub model: String,
    pub sha256: String,
    pub(super) _lease: File,
}

pub(crate) struct SummaryModel(OnDemand);

impl std::ops::Deref for SummaryModel {
    type Target = OnDemand;
    fn deref(&self) -> &OnDemand {
        &self.0
    }
}

impl SummaryModel {
    pub(crate) fn start(folder: PathBuf) -> Self {
        Self(OnDemand::start(folder, KIND, "summary-v1", refresh))
    }

    /// Hold the result until the run ends.
    pub(crate) fn open(&self, cancel: &Cancel) -> Result<Option<Opened>> {
        self.0.open(|lease| {
            let checked = check_install(&self.folder, &asset::pinned_key(), cancel);
            // Cancellation says nothing about the install. Do not trigger repair.
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let (path, m) = checked?;
            Ok(Some(Opened {
                gguf: path.join(FILES[0]),
                sha256: m.gguf().sha256.clone(),
                version: m.version,
                model: m.model,
                _lease: lease,
            }))
        })
    }
}

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;
