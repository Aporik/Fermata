use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

use fermata_core::archive::{self, Archive};
use fermata_core::import::{Batch, Cancel, EntryId, ImportError, Importer, MediaTool};
use fermata_core::index::Workspace;
use fermata_core::youtube::download::{DownloadError, Downloader};

/// Development builds open only this Archive, so they never touch a real one by accident.
pub const ARCHIVE_VARIABLE: &str = "FERMATA_ARCHIVE";
/// Development builds run the bundled programs from this folder when it is set.
const TOOLS_VARIABLE: &str = "FERMATA_TOOLS";

/// The folder of yt-dlp, Deno, `ffmpeg`, and `ffprobe`: beside the executable, or in
/// `FERMATA_TOOLS` in a development build.
fn tools_folder() -> PathBuf {
    if cfg!(debug_assertions)
        && let Some(folder) = std::env::var_os(TOOLS_VARIABLE)
    {
        return folder.into();
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned))
        .unwrap_or_default()
}

/// The Archive this window works on, and the saves and imports running against it.
pub struct Library {
    pub cache_dir: PathBuf,
    pub archive: Mutex<Archive>,
    pub workspace: Mutex<Workspace>,
    pub importer: Result<Importer, ImportError>,
    pub downloader: Result<Arc<Downloader>, DownloadError>,
    /// Every save and import batch, so a normal exit can wait for each to remove its own files.
    pub jobs: Jobs,
    batches: Mutex<HashMap<u32, Cancels>>,
    next_batch: AtomicU32,
}

/// Stops a whole batch, or one entry of it.
struct Cancels {
    batch: Cancel,
    entries: HashMap<EntryId, Cancel>,
}

impl Library {
    /// Opens the Archive at `root`, or creates one in a missing or empty folder there.
    pub(crate) fn open_at(
        root: &Path,
        permitted: Option<&OsStr>,
        workspaces: &Path,
    ) -> Result<Self, String> {
        check_root(root, permitted)?;
        let archive = match Archive::open(root) {
            Err(archive::Error::NotAnArchive(_)) => Archive::create(root),
            Err(archive::Error::Io { path, source })
                if cfg!(debug_assertions)
                    && source.kind() == std::io::ErrorKind::NotFound
                    && path == std::path::absolute(root).map_err(|error| error.to_string())? =>
            {
                fs::create_dir_all(root).map_err(|error| error.to_string())?;
                Archive::create(root)
            }
            result => result,
        }
        .map_err(|error| error.to_string())?;
        Self::new(archive, workspaces)
    }

    /// Indexes `archive` into its own Workspace under `workspaces`, and empties that Workspace's
    /// temporary folder.
    pub(crate) fn new(mut archive: Archive, workspaces: &Path) -> Result<Self, String> {
        // The Workspace mirrors one Archive, so each Archive gets its own.
        fs::create_dir_all(workspaces).map_err(|error| error.to_string())?;
        let mut workspace = Workspace::open(workspaces.join(format!("{}.sqlite", archive.id())))
            .map_err(|error| error.to_string())?;
        archive
            .reindex(&mut workspace)
            .map_err(|error| error.to_string())?;
        // Scratch that only this Workspace uses, never Archive data. The Archive's lock keeps
        // other instances out, so nothing in it is in use yet.
        let temp = workspaces.join(format!("{}.temp", archive.id()));
        let _ = fs::remove_dir_all(&temp);
        let tools = tools_folder();
        Ok(Self {
            cache_dir: workspaces.join(format!("{}.cache", archive.id())),
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            importer: MediaTool::in_folder(&tools).map(Importer::new),
            downloader: Downloader::in_folder(&tools, &temp).map(Arc::new),
            jobs: Jobs::default(),
            batches: Mutex::default(),
            next_batch: AtomicU32::new(1),
        })
    }

    pub fn start_batch(&self, batch: &Batch) -> u32 {
        let id = self.next_batch.fetch_add(1, Ordering::Relaxed);
        let cancels = Cancels {
            batch: batch.cancel().clone(),
            entries: batch
                .jobs()
                .map(|(entry, cancel)| (entry, cancel.clone()))
                .collect(),
        };
        lock(&self.batches).insert(id, cancels);
        id
    }

    pub fn end_batch(&self, id: u32) {
        lock(&self.batches).remove(&id);
    }

    pub fn cancel(&self, batch: u32, entry: Option<EntryId>) {
        let batches = lock(&self.batches);
        let Some(cancels) = batches.get(&batch) else {
            return;
        };
        let cancel = match entry {
            None => Some(&cancels.batch),
            Some(entry) => cancels.entries.get(&entry),
        };
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    }
}

/// Threads that write to the Archive, each with the token that cancels it.
#[derive(Default)]
pub struct Jobs(Mutex<Threads>);

#[derive(Default)]
struct Threads {
    stopped: bool,
    running: Vec<(Cancel, JoinHandle<()>)>,
}

impl Jobs {
    /// Runs `work` on its own thread. Returns `false` without running it once quitting began.
    pub fn spawn(&self, cancel: Cancel, work: impl FnOnce() + Send + 'static) -> bool {
        let mut threads = lock(&self.0);
        if threads.stopped {
            return false;
        }
        threads.running.retain(|(_, thread)| !thread.is_finished());
        threads.running.push((cancel, thread::spawn(work)));
        true
    }

    /// Cancels every job and waits until each has removed its own staged files. Refuses new jobs
    /// from then on.
    pub fn stop(&self) {
        let running = {
            let mut threads = lock(&self.0);
            threads.stopped = true;
            mem::take(&mut threads.running)
        };
        for (cancel, _) in &running {
            cancel.cancel();
        }
        for (_, thread) in running {
            let _ = thread.join();
        }
    }
}

/// A debug build refuses every root except the one that `FERMATA_ARCHIVE` names.
pub fn check_root(root: &Path, permitted: Option<&OsStr>) -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Ok(());
    }
    let absolute = |path: &Path| std::path::absolute(path).ok();
    match permitted {
        Some(permitted) if absolute(root) == absolute(Path::new(permitted)) => Ok(()),
        _ => Err(format!(
            "development builds open only the Archive in {ARCHIVE_VARIABLE}, not {}",
            root.display()
        )),
    }
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_waits_until_every_job_has_removed_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::default();
        let staged: Vec<_> = (0..3)
            .map(|n| dir.path().join(format!("{n}.mkv")))
            .collect();
        for path in staged.clone() {
            fs::write(&path, b"partial").unwrap();
            let cancel = Cancel::default();
            let token = cancel.clone();
            jobs.spawn(cancel, move || {
                while !token.is_cancelled() {
                    thread::yield_now();
                }
                fs::remove_file(path).unwrap();
            });
        }
        jobs.stop();
        assert!(staged.iter().all(|path| !path.exists()));
    }

    #[test]
    fn a_fresh_checkout_creates_the_permitted_development_archive() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dev/archive");
        let library = Library::open_at(
            &root,
            Some(root.as_os_str()),
            &dir.path().join("workspaces"),
        )
        .unwrap();
        assert!(root.join("archive.json").is_file());
        assert!(lock(&library.archive).catalog().items.is_empty());
    }

    #[test]
    fn a_debug_build_refuses_an_archive_other_than_fermata_archive() {
        let dir = tempfile::tempdir().unwrap();
        let permitted = dir.path().join("disposable");
        let other = dir.path().join("real");
        fs::create_dir(&permitted).unwrap();
        fs::create_dir(&other).unwrap();

        for refused in [Some(permitted.as_os_str()), None] {
            assert!(Library::open_at(&other, refused, dir.path()).is_err());
        }
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        let library = Library::open_at(&permitted, Some(permitted.as_os_str()), dir.path());
        assert!(library.is_ok());
    }
}
