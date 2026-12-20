//! App-wide, lazy model downloads. A run never holds a lease while waiting for an install.
use super::{Result, package::Transfer, runtime};
use crate::media::lock;
use ed25519_dalek::VerifyingKey;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;

pub(crate) type Fetch<'a> = &'a dyn Fn(&str) -> Result<Box<dyn Read>>;

/// One install attempt. Sets `ready` once a usable install is known and returns the wait
/// before the next attempt, and whether a usable install remains.
pub(crate) type Refresh =
    fn(&Path, &VerifyingKey, Fetch<'_>, &AtomicBool, &Transfer) -> (Duration, bool);

pub(crate) struct OnDemand {
    pub(crate) folder: PathBuf,
    kind: &'static str,
    release: &'static str,
    refresh: Refresh,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    pub(crate) ready: Arc<AtomicBool>,
    /// Not installed, and waiting to retry the download.
    retrying: Arc<AtomicBool>,
    pub(crate) transfer: Arc<Transfer>,
}

impl OnDemand {
    /// Resumes an install or a first download that a previous launch started.
    pub(crate) fn start(
        folder: PathBuf,
        kind: &'static str,
        release: &'static str,
        refresh: Refresh,
    ) -> Self {
        let resume = folder.join("active").is_file() || folder.join("writer.lock").is_file();
        let model = Self {
            folder,
            kind,
            release,
            refresh,
            worker: Mutex::default(),
            ready: Arc::default(),
            retrying: Arc::default(),
            transfer: Arc::default(),
        };
        if resume {
            model.request();
        }
        model
    }

    /// Repeated requests respect backoff.
    pub(crate) fn request(&self) {
        let mut worker = lock(&self.worker);
        if worker.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let folder = self.folder.clone();
        let ready = self.ready.clone();
        let retrying = self.retrying.clone();
        let transfer = self.transfer.clone();
        let (release, refresh) = (self.release, self.refresh);
        *worker = thread::Builder::new()
            .name(self.kind.into())
            .spawn(move || {
                runtime::lower_priority();
                let key = super::pinned_key();
                // The body timeout covers the entire transfer, including slow connections.
                let fetch = super::github(release, super::DAY);
                while Arc::strong_count(&ready) > 1 {
                    retrying.store(false, Ordering::Release);
                    let (delay, available) = refresh(&folder, &key, &fetch, &ready, &transfer);
                    retrying.store(!available, Ordering::Release);
                    super::sleep_until_retry(delay, || {
                        Arc::strong_count(&ready) > 1 && ready.load(Ordering::Acquire) == available
                    });
                }
            })
            .ok();
    }

    pub(crate) fn ready_or_request(&self) -> bool {
        let ready = self.ready();
        if !ready {
            self.request();
        }
        ready
    }

    pub(crate) fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub(crate) fn retrying(&self) -> bool {
        self.retrying.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn started(&self) -> bool {
        lock(&self.worker).is_some()
    }

    /// Opens the install under a shared run lease. A failure wakes the worker to repair it.
    pub(crate) fn open<T>(&self, open: impl FnOnce(File) -> Result<T>) -> Result<T> {
        lease(&self.folder).and_then(open).inspect_err(|_| {
            if self.ready.swap(false, Ordering::AcqRel)
                && let Some(task) = lock(&self.worker).as_ref()
            {
                task.thread().unpark();
            }
        })
    }
}

/// Waits until no run holds a lease. The updater keeps it through activation and cleanup.
pub(crate) fn exclusive(folder: &Path) -> Result<File> {
    let gate = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("runs.lock"))?;
    gate.lock()?;
    Ok(gate)
}

pub(crate) fn lease(folder: &Path) -> Result<File> {
    let path = folder.join("runs.lock");
    let gate = match File::open(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?,
        other => other?,
    };
    gate.lock_shared()?;
    Ok(gate)
}

#[cfg(windows)]
pub(crate) fn check_space(folder: &Path, required: u64) -> io::Result<()> {
    use windows::{Win32::Storage::FileSystem::GetDiskFreeSpaceExW, core::HSTRING};
    let path = HSTRING::from(folder.as_os_str());
    let mut free = 0;
    // SAFETY: the path and the output variable live through the call.
    unsafe { GetDiskFreeSpaceExW(&path, Some(&mut free), None, None) }.map_err(io::Error::other)?;
    if free < required {
        return Err(io::ErrorKind::StorageFull.into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn check_space(_: &Path, _: u64) -> io::Result<()> {
    // The Windows packages are only installed on Windows. Writes still fail closed.
    Ok(())
}
