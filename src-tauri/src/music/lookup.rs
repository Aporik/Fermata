//! The MusicBrainz pass over song lines that missed every local layer. The background thread
//! runs it; it holds no Archive or Workspace lock while it waits on the network.

use fermata_core::music::{LookupError, Transport};

use super::setlists::{SongDb, error, refreshed};
use crate::media::Library;

#[derive(Debug)]
pub enum Pass {
    /// Nothing went out: every missed line has a cached answer, or `allowed` said no at once.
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
    let misses = refreshed(library, db)?.song_misses().map_err(error)?;
    let looked = db.cache().map_err(error)?.pass(transport, &misses, allowed);
    if matches!(looked, Ok(0)) {
        return Ok(Pass::Idle);
    }
    drop(refreshed(library, db)?);
    Ok(match looked {
        Ok(_) => Pass::Looked,
        Err(error) => Pass::Stopped(error),
    })
}

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod tests;
