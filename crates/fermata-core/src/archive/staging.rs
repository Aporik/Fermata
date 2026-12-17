//! What saves and imports leave in `staging/`.
//!
//! `staging/` holds only bytes that Fermata can fetch or copy again. A save or an import removes
//! its own files when it ends, so only a crash leaves entries behind. Opening an Archive deletes
//! none of them. [`Archive::leftovers`] reports them, and [`Archive::clear_leftovers`] deletes
//! them when the person asks.

use std::collections::HashSet;
use std::fs::{self, DirEntry, FileType};
use std::io::{self, ErrorKind};
use std::path::Path;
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
        let mut leftovers = Vec::new();
        for (name, entry) in self.unheld()? {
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
            leftovers.push(Leftover { name, kind, size });
        }
        leftovers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(leftovers)
    }

    /// Deletes the leftovers named in `names`. Skips a name that a running save or import holds,
    /// or that is not in `staging/`.
    pub fn clear_leftovers(&self, names: &[String]) -> Result<()> {
        for (name, entry) in self.unheld()? {
            if !names.contains(&name) {
                continue;
            }
            let path = entry.path();
            if entry.file_type().at(&path)?.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            }
            .at(&path)?;
        }
        Ok(())
    }

    /// The entries of `staging/` that no running save or import holds, with their names.
    fn unheld(&self) -> Result<Vec<(String, DirEntry)>> {
        self.verify_root()?;
        let staging = self.root.join(STAGING);
        let entries = match fs::read_dir(&staging) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            result => result.at(&staging)?,
        };
        let mut unheld = Vec::new();
        for entry in entries {
            let entry = entry.at(&staging)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !self.holds.contains(&name) {
                unheld.push((name, entry));
            }
        }
        Ok(unheld)
    }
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
