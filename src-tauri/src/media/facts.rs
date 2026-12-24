//! What ffprobe says of saved files, read once per run for the player and the jobs.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use fermata_core::archive::VersionId;
use fermata_core::import::Facts;

use super::{Library, lock};

/// What ffprobe read of a version's file, and the size and time that file had.
pub struct Probed {
    size: u64,
    modified: Option<SystemTime>,
    pub(crate) facts: Facts,
}

impl Library {
    /// What ffprobe says of a version's `file` as it is now. Runs it when no caller asked before
    /// or the file changed since. `None` while the file is away or cannot be read, which keeps
    /// nothing, so the next caller runs it again.
    pub(crate) fn facts(&self, version: VersionId, file: &Path) -> Option<Facts> {
        let metadata = fs::metadata(file).ok()?;
        let (size, modified) = (metadata.len(), metadata.modified().ok());
        let known = (lock(&self.probed).get(&version))
            .filter(|known| (known.size, known.modified) == (size, modified))
            .map(|known| known.facts);
        if known.is_some() {
            return known;
        }
        let facts = self.importer.as_ref().ok()?.tool().facts(file)?;
        let probed = Probed {
            size,
            modified,
            facts,
        };
        lock(&self.probed).insert(version, probed);
        Some(facts)
    }

    /// [`Self::facts`], or what an earlier call read of a file that is away or unreadable now.
    pub(crate) fn last_facts(&self, version: VersionId, file: &Path) -> Option<Facts> {
        self.facts(version, file)
            .or_else(|| Some(lock(&self.probed).get(&version)?.facts))
    }
}
