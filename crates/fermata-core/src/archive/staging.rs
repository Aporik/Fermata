//! What saves and imports leave in `staging/`.
//!
//! `staging/` holds only bytes that Fermata can fetch or copy again. A save or an import removes
//! its own files when it ends, so only a crash leaves entries behind. Opening an Archive deletes
//! none of them. [`Archive::leftovers`] reports them, and [`Archive::clear_leftovers`] deletes
//! them when the person asks.

use std::collections::HashSet;
use std::fs::{self, FileType};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{Archive, At, Result};

pub(super) const STAGING: &str = "staging";

/// An entry of `staging/` that no running save or import of this process holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leftover {
    /// The name of the file or folder in `staging/`.
    pub name: String,
    pub kind: LeftoverKind,
    /// Every file in a folder counts.
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftoverKind {
    /// A `.mkv` or `.mka` file. A save had finished it, or an import was still copying it.
    Media,
    /// A folder where yt-dlp was saving.
    Folder,
    /// Any other file, such as an attachment that had not joined its item.
    File,
}

impl Archive {
    /// Lists `staging/` without the entries that running saves and imports hold. Deletes nothing.
    pub fn leftovers(&self) -> Result<Vec<Leftover>> {
        Ok(self
            .staged_entries()?
            .into_iter()
            .map(|(leftover, _)| leftover)
            .collect())
    }

    /// Deletes the leftovers named in `names`. Skips a name that a running save or import holds,
    /// or that is not in `staging/`.
    pub fn clear_leftovers(&self, names: &[String]) -> Result<()> {
        for (leftover, path) in self.staged_entries()? {
            if !names.contains(&leftover.name) {
                continue;
            }
            match leftover.kind {
                LeftoverKind::Folder => fs::remove_dir_all(&path),
                LeftoverKind::Media | LeftoverKind::File => fs::remove_file(&path),
            }
            .at(&path)?;
        }
        Ok(())
    }

    /// Sorted by name.
    fn staged_entries(&self) -> Result<Vec<(Leftover, PathBuf)>> {
        self.verify_root()?;
        let staging = self.root.join(STAGING);
        let entries = match fs::read_dir(&staging) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            result => result.at(&staging)?,
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.at(&staging)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if self.holds.contains(&name) {
                continue;
            }
            let path = entry.path();
            let file_type = entry.file_type().at(&path)?;
            let kind = if file_type.is_dir() {
                LeftoverKind::Folder
            } else if path
                .extension()
                .is_some_and(|extension| extension == "mkv" || extension == "mka")
            {
                LeftoverKind::Media
            } else {
                LeftoverKind::File
            };
            let size = size(&path, file_type).at(&path)?;
            found.push((Leftover { name, kind, size }, path));
        }
        found.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));
        Ok(found)
    }
}

/// Reads sizes by path, because a directory entry can report 0 for a file that a program holds
/// open. Never follows a link.
fn size(path: &Path, file_type: FileType) -> io::Result<u64> {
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

/// Names in `staging/` that running saves and imports hold, shared with their staged handles.
#[derive(Clone, Debug, Default)]
pub(super) struct Holds(Arc<Mutex<HashSet<String>>>);

impl Holds {
    /// Keeps `names` out of the leftovers until the returned value is dropped.
    pub(super) fn hold(&self, names: Vec<String>) -> Hold {
        self.lock().extend(names.iter().cloned());
        Hold {
            holds: self.clone(),
            names,
        }
    }

    fn contains(&self, name: &str) -> bool {
        self.lock().contains(name)
    }

    /// The set stays whole after a panic, because each change is one insert or remove.
    fn lock(&self) -> MutexGuard<'_, HashSet<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
pub(super) struct Hold {
    holds: Holds,
    names: Vec<String>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut held = self.holds.lock();
        for name in &self.names {
            held.remove(name);
        }
    }
}
