use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use fermata_core::archive::{self, Archive};
use fermata_core::import::{Cancel, ImportError, Importer, MediaTool};
use fermata_core::index::Workspace;

/// Development builds open only this Archive, so they never touch a real one by accident.
const ARCHIVE_VARIABLE: &str = "FERMATA_ARCHIVE";
/// Replaces the app's local data folder as the home of Workspaces, such as in development.
const WORKSPACE_VARIABLE: &str = "FERMATA_WORKSPACE";

/// The Archive this window works on, and the imports running against it.
pub struct Library {
    pub archive: Mutex<Archive>,
    pub workspace: Mutex<Workspace>,
    pub importer: Result<Importer, ImportError>,
    jobs: Mutex<HashMap<u32, Cancel>>,
    next_job: AtomicU32,
}

impl Library {
    /// Opens the Archive at `FERMATA_ARCHIVE`, or creates one in an empty folder there.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn open(app_data: &Path) -> Result<Self, String> {
        let variable = std::env::var_os(ARCHIVE_VARIABLE);
        let root = variable
            .as_deref()
            .ok_or(format!("{ARCHIVE_VARIABLE} is not set"))?;
        let workspaces = std::env::var_os(WORKSPACE_VARIABLE)
            .map_or_else(|| app_data.join("workspaces"), PathBuf::from);
        Self::open_at(Path::new(root), variable.as_deref(), &workspaces)
    }

    fn open_at(root: &Path, permitted: Option<&OsStr>, workspaces: &Path) -> Result<Self, String> {
        check_root(root, permitted)?;
        let archive = match Archive::open(root) {
            Err(archive::Error::NotAnArchive(_)) => Archive::create(root),
            result => result,
        }
        .map_err(|error| error.to_string())?;
        // The Workspace mirrors one Archive, so each Archive gets its own.
        fs::create_dir_all(workspaces).map_err(|error| error.to_string())?;
        let workspace = Workspace::open(workspaces.join(format!("{}.sqlite", archive.id())))
            .map_err(|error| error.to_string())?;
        Ok(Self {
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            importer: MediaTool::from_env().map(Importer::new),
            jobs: Mutex::default(),
            next_job: AtomicU32::new(1),
        })
    }

    pub fn start_job(&self) -> (u32, Cancel) {
        let id = self.next_job.fetch_add(1, Ordering::Relaxed);
        let cancel = Cancel::default();
        lock(&self.jobs).insert(id, cancel.clone());
        (id, cancel)
    }

    pub fn end_job(&self, id: u32) {
        lock(&self.jobs).remove(&id);
    }

    pub fn cancel_job(&self, id: u32) {
        if let Some(cancel) = lock(&self.jobs).get(&id) {
            cancel.cancel();
        }
    }
}

/// A debug build refuses every root except the one that `FERMATA_ARCHIVE` names.
fn check_root(root: &Path, permitted: Option<&OsStr>) -> Result<(), String> {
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
    mutex
        .lock()
        .expect("a thread panicked while holding the Archive")
}

#[cfg(test)]
mod tests {
    use super::*;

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
