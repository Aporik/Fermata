//! The MusicBrainz pass over song lines that missed every local layer. The background thread
//! runs it; it holds no Archive or Workspace lock while it waits on the network.

use fermata_core::music::{LookupError, Transport};

use super::setlists::{SongDb, error, refresh};
use crate::media::{Library, lock};

#[derive(Debug)]
pub enum Pass {
    /// Every missed line already has a cached answer.
    Idle,
    /// Looked up queries until none was left or `allowed` stopped it.
    Looked,
    /// The first failed request ended the pass. Earlier answers stay cached.
    Stopped(LookupError),
}

/// Derives the song lines, looks up the uncached misses in order while `allowed` holds, then
/// derives the lines again, so new links show in the panel and search without touching the
/// Archive.
pub fn pass(
    library: &Library,
    db: &SongDb,
    transport: &dyn Transport,
    allowed: &dyn Fn() -> bool,
) -> Result<Pass, String> {
    let misses = derive(library, db)?.song_misses().map_err(error)?;
    let cache = db.cache().map_err(error)?;
    let pending = cache.uncached(misses).map_err(error)?;
    if pending.is_empty() {
        return Ok(Pass::Idle);
    }
    let looked = cache.pass(transport, &pending, allowed);
    drop(cache);
    drop(derive(library, db)?);
    Ok(match looked {
        Ok(_) => Pass::Looked,
        Err(error) => Pass::Stopped(error),
    })
}

fn derive<'a>(
    library: &'a Library,
    db: &SongDb,
) -> Result<std::sync::MutexGuard<'a, fermata_core::index::Workspace>, String> {
    let mut workspace = lock(&library.workspace);
    let songs = db.open(&workspace.user_songs().map_err(error)?);
    refresh(&mut workspace, &songs).map_err(error)?;
    Ok(workspace)
}

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod tests;
