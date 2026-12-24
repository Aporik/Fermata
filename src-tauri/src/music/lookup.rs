//! The MusicBrainz pass over song lines that missed every local layer. The background thread
//! runs it; it holds no Archive or Workspace lock while it waits on the network.

use std::sync::Arc;

use fermata_core::music::{Answers, Cached, LookupError, Transport};

use super::setlists::{error, refreshed};
use crate::media::{Library, lock};

#[derive(Debug)]
pub enum Pass {
    /// Nothing went out: every missed line has a cached answer, or `allowed` said no at once.
    Idle,
    /// Looked up queries until none was left or `allowed` stopped it.
    Looked,
    /// The first failed request ended the pass. Earlier answers stay cached.
    Stopped(LookupError),
}

/// The song lines whose every miss had a cached answer, and the answers as read then. A pass over
/// the same lines and answers has nothing to look up.
pub struct Answered {
    written: u64,
    answers: Arc<Cached>,
}

/// Derives the song lines, looks up the uncached misses in order while `allowed` holds, then
/// derives the lines again, so new links show in the panel and search without touching the
/// Archive.
pub fn pass(
    library: &Library,
    transport: &dyn Transport,
    allowed: &dyn Fn() -> bool,
) -> Result<Pass, String> {
    let (written, answers, misses) = {
        let (workspace, songs) = refreshed(library, || Ok(()))?;
        let written = workspace.song_lines_written();
        if (lock(&library.answered).as_ref()).is_some_and(|known| {
            known.written == written
                && (songs.cached.as_ref()).is_some_and(|now| Arc::ptr_eq(now, &known.answers))
        }) {
            return Ok(Pass::Idle);
        }
        let misses = workspace.song_misses().map_err(error)?;
        (written, songs.cached, misses)
    };
    let cache = library.songs.cache().map_err(error)?;
    let looked = cache.pass(transport, &misses, allowed);
    if let Ok(Answers {
        cached: 0,
        complete,
    }) = looked
    {
        if let Some(answers) = answers.filter(|_| complete) {
            *lock(&library.answered) = Some(Answered { written, answers });
        }
        return Ok(Pass::Idle);
    }
    drop(refreshed(library, || Ok(()))?);
    Ok(match looked {
        Ok(_) => Pass::Looked,
        Err(error) => Pass::Stopped(error),
    })
}

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod tests;
