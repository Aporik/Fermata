//! Signed zstd bundles of concatenated files. Only fixed member names reach disk.
use crate::asset::{self, Content, Result, active};
use crate::media::lock;
use ed25519_dalek::VerifyingKey;
use fermata_core::diagnostics::MusicAsset;
use serde::Deserialize;
use std::borrow::Borrow;
use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// Only bytes from the compressed response count, never local verification or extraction.
#[derive(Default)]
pub(crate) struct Transfer(Mutex<Option<u8>>);

impl Transfer {
    pub(crate) fn percent(&self) -> Option<u8> {
        *lock(&self.0)
    }

    /// Counts responses toward `total` bytes, `received` of which are already on disk,
    /// until the guard drops.
    pub(crate) fn start(&self, total: u64, received: u64) -> Progress<'_> {
        let progress = Progress {
            transfer: self,
            total: total.max(1),
            received: Cell::new(received),
        };
        progress.add(0);
        progress
    }

    fn track(&self, input: impl Read, total: u64) -> impl Read {
        Counted {
            input,
            progress: self.start(total, 0),
        }
    }
}

pub(crate) struct Progress<'a> {
    transfer: &'a Transfer,
    total: u64,
    received: Cell<u64>,
}

impl Progress<'_> {
    fn add(&self, n: usize) {
        let received = self.received.get() + n as u64;
        self.received.set(received);
        *lock(&self.transfer.0) = Some((100 * received.min(self.total) / self.total) as u8);
    }

    pub(crate) fn track<R: Read>(&self, input: R) -> impl Read {
        Counted {
            input,
            progress: self,
        }
    }
}

impl Drop for Progress<'_> {
    fn drop(&mut self) {
        *lock(&self.transfer.0) = None;
    }
}

struct Counted<R, P> {
    input: R,
    progress: P,
}

impl<'a, R: Read, P: Borrow<Progress<'a>>> Read for Counted<R, P> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        self.progress.borrow().add(n);
        Ok(n)
    }
}

pub(crate) struct Spec {
    pub kind: &'static str,
    pub asset: MusicAsset,
    pub first_version: u32,
    pub files: &'static [&'static str],
    pub limit: u64,
    pub member_limit: u64,
    pub check_space: fn(&Path, u64) -> io::Result<()>,
    pub readers: Mutex<()>,
}

const RUNTIME: &str = "0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c";

#[derive(Deserialize)]
pub(crate) struct Manifest {
    kind: String,
    schema: u32,
    pub version: u32,
    pub model: Option<String>,
    name: String,
    compressed: Content,
    expanded: Content,
    files: Vec<Member>,
}
#[derive(Deserialize)]
struct Member {
    name: String,
    #[serde(flatten)]
    content: Content,
}

impl Spec {
    fn manifest(&self, input: impl Read, key: &VerifyingKey) -> Result<Manifest> {
        let m: Manifest = asset::verify(input, key)?;
        if m.kind != self.kind
            || m.schema != 1
            || m.version < self.first_version
            || m.name != format!("{}-{}.bin.zst", self.kind, m.version)
            || !(1..=self.limit).contains(&m.compressed.size)
            || m.files.len() != self.files.len()
            || m.files
                .iter()
                .zip(self.files.iter().copied())
                .any(|(f, name)| {
                    f.name != name || !(1..=self.member_limit).contains(&f.content.size)
                })
            || m.expanded.size != m.files.iter().map(|f| f.content.size).sum::<u64>()
            || m.expanded.size > self.limit
        {
            return Err("unsupported model manifest".into());
        }
        Ok(m)
    }

    pub(crate) fn installed(
        &self,
        folder: &Path,
        key: &VerifyingKey,
    ) -> Result<(PathBuf, Manifest)> {
        let slot = active(folder)?.ok_or("no active model")?;
        let path = folder.join(format!("package-{slot}"));
        let m = self.manifest(File::open(path.join(self.manifest_name()))?, key)?;

        for member in &m.files {
            asset::checked_copy(
                File::open(path.join(&member.name))?,
                io::sink(),
                &member.content,
            )?;
        }
        Ok((std::path::absolute(path)?, m))
    }

    fn manifest_name(&self) -> String {
        format!("{}.json", self.kind)
    }

    fn discard(&self, path: &Path) {
        let dll = path.join(self.files[0]);
        if !dll.exists() || fs::remove_file(dll).is_ok() {
            let _ = fs::remove_dir_all(path);
        } else if self.asset == MusicAsset::Speech {
            // Windows may keep the first DLL mapped. Release the large weights now.
            for name in &self.files[1..] {
                let _ = fs::remove_file(path.join(name));
            }
        }
    }

    fn collect(&self, folder: &Path, keep: Option<i64>) -> Result<()> {
        let _guard = crate::media::lock(&self.readers);
        let prefix = format!("{}.part-", self.kind);
        let _ = fs::remove_file(folder.join("active.tmp"));
        for entry in fs::read_dir(folder)?.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with(&prefix) {
                let _ = fs::remove_dir_all(entry.path());
            } else if let Some(slot) = name
                .strip_prefix("package-")
                .and_then(|n| n.parse::<i64>().ok())
                && Some(slot) != keep
            {
                self.discard(&entry.path());
            }
        }
        Ok(())
    }

    // Keep the validation guard through activation and cleanup. Only speech waits for
    // runs, and only after the download, extraction and session checks have finished.
    #[cfg(test)]
    pub(crate) fn update<G>(
        &self,
        folder: &Path,
        key: &VerifyingKey,
        fetch: impl Fn(&str) -> Result<Box<dyn Read>>,
        validate: impl FnOnce(&Path, &Manifest) -> Result<G>,
    ) -> Result<Duration> {
        self.update_with_status(folder, key, fetch, validate, &Transfer::default(), |_| {})
    }

    pub(crate) fn update_with_status<G>(
        &self,
        folder: &Path,
        key: &VerifyingKey,
        fetch: impl Fn(&str) -> Result<Box<dyn Read>>,
        validate: impl FnOnce(&Path, &Manifest) -> Result<G>,
        transfer: &Transfer,
        mut report: impl FnMut(Option<(&Path, &Manifest)>),
    ) -> Result<Duration> {
        let _lock = asset::writer(folder)?;
        let active = active(folder)?;
        self.collect(folder, active)?;
        // Report the verified install before any network wait, without hashing it twice.
        let installed = self.installed(folder, key).ok();
        report(installed.as_ref().map(|(path, m)| (path.as_path(), m)));
        let current = installed.map(|(_, m)| m.version);
        asset::attempt(folder, self.asset, current.map(i64::from), || {
            let mut envelope = Vec::new();
            fetch(&self.manifest_name())?
                .take(asset::LIMIT + 1)
                .read_to_end(&mut envelope)
                .map_err(ureq::Error::Io)?;
            let m = self.manifest(envelope.as_slice(), key)?;
            if current.is_some_and(|v| v >= m.version) {
                return Ok(None);
            }

            // The compressed file is gone before we split the expanded bundle.
            let peak = m.expanded.size + m.compressed.size.max(m.expanded.size);
            (self.check_space)(folder, peak)?;
            let staging = tempfile::Builder::new()
                .prefix(&format!("{}.part-", self.kind))
                .tempdir_in(folder)?;
            let bundle = staging.path().join("bundle");
            let input = transfer.track(fetch(&m.name)?, m.compressed.size);
            asset::stage(input, &m.compressed, &m.expanded, &bundle)?;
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
            fs::write(staging.path().join(self.manifest_name()), envelope)?;
            // The pointer names an installation, not a model. Even a same-version repair needs
            // a fresh directory because Windows can keep the previous DLL mapped until exit.
            let mut slot = active.unwrap_or_default();
            let target = loop {
                slot = slot.checked_add(1).ok_or("invalid package slot")?;
                let path = folder.join(format!("package-{slot}"));
                if !path.try_exists()? {
                    break std::path::absolute(path)?;
                }
            };
            fs::rename(staging.path(), &target)?;
            let _guard = validate(&target, &m)
                .and_then(|guard| {
                    asset::activate(folder, slot)?;
                    Ok(guard)
                })
                .inspect_err(|_| self.discard(&target))?;
            report(Some((&target, &m)));
            // Activation has committed. A later refresh retries cleanup.
            let _ = self.collect(folder, Some(slot));
            Ok(Some((i64::from(m.version), m.compressed.size)))
        })
    }
}
impl Manifest {
    pub(crate) fn check_runtime(&self) -> Result<()> {
        if self.files[0].content.sha256 != RUNTIME {
            return Err("unsupported runtime".into());
        }
        Ok(())
    }
}

#[test]
fn model_progress_counts_response_bytes_and_clears_between_attempts() {
    let transfer = Transfer::default();
    assert_eq!(transfer.percent(), None);
    let mut input = transfer.track(&b"abc"[..], 6);
    assert_eq!(transfer.percent(), Some(0));
    input.read_exact(&mut [0; 3]).unwrap();
    assert_eq!(transfer.percent(), Some(50));
    assert!(input.read_exact(&mut [0]).is_err());
    drop(input);
    assert_eq!(transfer.percent(), None);
    let mut retry = transfer.track(&b"xy"[..], 2);
    assert_eq!(transfer.percent(), Some(0));
    retry.read_exact(&mut [0; 2]).unwrap();
    assert_eq!(transfer.percent(), Some(100));
    drop(retry);
    assert_eq!(transfer.percent(), None);
    let parts = transfer.start(10, 4);
    assert_eq!(transfer.percent(), Some(40));
    parts.track(&b"abc"[..]).read_exact(&mut [0; 3]).unwrap();
    assert_eq!(transfer.percent(), Some(70));
    parts.track(&b"xyz"[..]).read_exact(&mut [0; 3]).unwrap();
    assert_eq!(transfer.percent(), Some(100));
    drop(parts);
    assert_eq!(transfer.percent(), None);
}
