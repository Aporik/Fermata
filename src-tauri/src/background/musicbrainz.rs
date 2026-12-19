//! The MusicBrainz thread: while automation is on, looks up song lines that missed every local
//! layer, one paced request at a time, on its own thread so collection and editing never wait on
//! the network. A failed request stops the pass for as long as a failed music download waits.

use std::sync::Arc;
use std::time::{Duration, Instant};

use fermata_core::music::MusicBrainz;
use jiff::{SignedDuration, Timestamp};

use super::{Background, RETRY};
use crate::media::lock;
use crate::music::lookup::{self, Pass};
use crate::music::setlists::SongDb;

/// How often an idle thread derives the lines again, for new setlists and catalog changes.
const RESYNC: SignedDuration = SignedDuration::from_mins(1);
/// The longest stretch of requests before the lines are derived again, so links show early.
const SLICE: Duration = Duration::from_secs(60);

impl Background {
    pub(super) fn run_musicbrainz(self: &Arc<Self>, db: &SongDb) {
        let transport = MusicBrainz::default();
        let mut failures = 0;
        let mut retry: Option<Timestamp> = None;
        while !self.is_stopping() {
            let (state, generation) = self.snapshot();
            let library = state.library.clone().filter(|_| state.automation);
            drop(state);
            let Some(library) = library else {
                self.wait(generation, None);
                continue;
            };
            if retry.is_some_and(|at| at > Timestamp::now()) {
                self.wait(generation, retry);
                continue;
            }
            let until = Instant::now() + SLICE;
            let allowed = || {
                let state = lock(&self.state);
                !self.is_stopping()
                    && Instant::now() < until
                    && state.automation
                    && (state.library.as_ref()).is_some_and(|open| Arc::ptr_eq(open, &library))
            };
            match lookup::pass(&library, db, &transport, &allowed) {
                Ok(Pass::Idle) => self.wait(generation, Some(Timestamp::now() + RESYNC)),
                Ok(Pass::Looked) => {
                    failures = 0;
                    retry = None;
                }
                Ok(Pass::Stopped(error)) => {
                    failures += 1;
                    retry = Timestamp::now()
                        .checked_add(crate::music::backoff(failures))
                        .ok();
                    eprintln!("musicbrainz: {error}");
                }
                Err(error) => {
                    eprintln!("musicbrainz: {error}");
                    self.wait(generation, Some(Timestamp::now() + RETRY));
                }
            }
        }
    }
}
