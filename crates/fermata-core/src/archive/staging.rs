//! What saves and imports leave in `staging/`.
//!
//! `staging/` holds only bytes that Fermata can fetch or copy again. A save or an import removes
//! its own files when it ends, so only a crash or a drive that went away leaves entries behind.
//! Nothing uses them again, because each save and import stages under a new UUID. The app lists
//! them with [`Archive::leftovers`] each time it opens an Archive, and deletes them.

use std::collections::HashMap;
use std::fs::{self, FileType};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{Archive, At, Result};

pub(super) const STAGING: &str = "staging";

/// Entries of `staging/` that no running save or import of this process held when listed. None
/// joins an item later, so [`Self::clear`] is safe while new work stages files.
#[derive(Debug)]
pub struct Leftovers(Vec<PathBuf>);

/// What [`Leftovers::clear`] did.
#[derive(Debug, Default)]
pub struct Cleared {
    pub entries: usize,
    /// Every file in a deleted folder counts.
    pub bytes: u64,
    /// Why each entry that stayed could not be deleted, such as a file that a program holds open.
    pub failures: Vec<io::Error>,
}

impl Archive {
    /// Lists `staging/` without the entries that running saves and imports hold. Refuses a
    /// `staging/` that is a link, so no caller deletes outside the root.
    pub fn leftovers(&self) -> Result<Leftovers> {
        self.verify_root()?;
        let staging = self.root.join(STAGING);
        match fs::symlink_metadata(&staging) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Leftovers(Vec::new())),
            Ok(found) if !found.is_dir() => {
                return Err(ErrorKind::NotADirectory.into()).at(&staging);
            }
            result => result.at(&staging)?,
        };
        let mut unheld = Vec::new();
        for entry in fs::read_dir(&staging).at(&staging)? {
            let entry = entry.at(&staging)?;
            if !self.holds.contains(&entry.file_name().to_string_lossy()) {
                unheld.push(entry.path());
            }
        }
        Ok(Leftovers(unheld))
    }
}

impl Leftovers {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Deletes every entry it can. Deletes a link itself, never what it points to.
    pub fn clear(self) -> Cleared {
        let mut cleared = Cleared::default();
        for path in self.0 {
            match delete(&path) {
                Ok(bytes) => {
                    cleared.entries += 1;
                    cleared.bytes += bytes;
                }
                // An earlier listing's clear can still be running.
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => cleared.failures.push(error),
            }
        }
        cleared
    }
}

/// Deletes a file, a folder, or a link, and returns its size.
fn delete(path: &Path) -> io::Result<u64> {
    let file_type = fs::symlink_metadata(path)?.file_type();
    let bytes = size(path, file_type).unwrap_or_default();
    if file_type.is_dir() {
        fs::remove_dir_all(path)?;
    } else if let Err(error) = fs::remove_file(path) {
        if !file_type.is_symlink() {
            return Err(error);
        }
        // Windows deletes a link to a folder, such as a junction, only as a folder.
        fs::remove_dir(path)?;
    }
    Ok(bytes)
}

/// Reads sizes by path, because a directory entry can report 0 for a file that a program holds
/// open. Never follows a link.
pub(super) fn size(path: &Path, file_type: FileType) -> io::Result<u64> {
    if !file_type.is_dir() {
        return Ok(fs::symlink_metadata(path)?.len());
    }
    let mut total = 0;
    let mut pending = vec![path.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else {
                total += fs::symlink_metadata(entry.path())?.len();
            }
        }
    }
    Ok(total)
}

/// What running work holds, and how many hold it: names in `staging/`, shared with their staged
/// handles, or IDs of items whose folder must not move.
#[derive(Debug, Default)]
pub(super) struct Holds(Arc<Mutex<HashMap<String, usize>>>);

impl Holds {
    /// Holds `held` until the returned value is dropped.
    pub(super) fn hold(&self, held: Vec<String>) -> Hold {
        let mut counts = self.lock();
        for key in &held {
            *counts.entry(key.clone()).or_default() += 1;
        }
        Hold {
            holds: Self(Arc::clone(&self.0)),
            held,
        }
    }

    pub(super) fn contains(&self, key: &str) -> bool {
        self.lock().contains_key(key)
    }

    /// The counts stay whole after a panic, because each change is one insert or remove.
    fn lock(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
pub(super) struct Hold {
    holds: Holds,
    held: Vec<String>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut counts = self.holds.lock();
        for key in &self.held {
            if let Some(count) = counts.get_mut(key) {
                *count -= 1;
                if *count == 0 {
                    counts.remove(key);
                }
            }
        }
    }
}
