//! The MusicBrainz thread: while automation is on, looks up song lines that missed every local
//! layer, one paced request at a time, on its own thread so collection and editing never wait on
//! the network. A failed request stops the pass until a growing delay passes.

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

/// The wait after the `failures`-th stopped pass in a row, as music downloads wait.
pub(super) fn delay(failures: u32) -> SignedDuration {
    SignedDuration::from_mins(match failures {
        0 | 1 => 1,
        2 => 5,
        3 => 30,
        4 => 120,
        _ => 360,
    })
}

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
                    retry = Some(Timestamp::now() + delay(failures));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopped_passes_wait_longer_each_time_up_to_six_hours() {
        let minutes: Vec<i64> = (1..=7).map(|n| delay(n).as_mins()).collect();
        assert_eq!(minutes, [1, 5, 30, 120, 360, 360, 360]);
    }
}
