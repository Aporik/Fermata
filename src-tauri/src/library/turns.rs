//! Ends a search that nobody waits for any more before it reads. Searches wait for each other at
//! the Workspace, and async commands can start in another order than the page sent them, so the
//! page numbers its calls.

use std::sync::{Arc, Mutex};

use serde::Deserialize;
use specta::Type;

use crate::media::lock;

/// The number of a call among those that one page made of the same command.
#[derive(Clone, Copy, Deserialize, Type)]
pub struct Turn {
    /// Names the page at random. One that loads again counts from the start.
    page: u32,
    number: u32,
}

impl Turn {
    fn replaces(self, other: Self) -> bool {
        self.page == other.page && self.number > other.number
    }
}

/// The latest call of each search command. Each has its own, since a page can ask one again alone.
#[derive(Default)]
pub struct Searches {
    pub library: Latest,
    pub songs: Latest,
    pub transcripts: Latest,
}

/// The latest call of one command.
#[derive(Default)]
pub struct Latest(Arc<Mutex<Option<Turn>>>);

impl Latest {
    /// Notes a call as it arrives.
    pub fn arrive(&self, turn: Turn) -> Arrived {
        let mut latest = lock(&self.0);
        if !latest.is_some_and(|latest| latest.replaces(turn)) {
            *latest = Some(turn);
        }
        Arrived {
            latest: Arc::clone(&self.0),
            turn,
        }
    }
}

pub struct Arrived {
    latest: Arc<Mutex<Option<Turn>>>,
    turn: Turn,
}

impl Arrived {
    /// Fails once a newer call arrived. An empty result would pass for an answer.
    pub fn check(&self) -> Result<(), String> {
        if lock(&self.latest).is_some_and(|latest| latest.replaces(self.turn)) {
            return Err("a newer search replaced this one".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(page: u32, number: u32) -> Turn {
        Turn { page, number }
    }

    #[test]
    fn only_the_newest_call_of_a_page_stays_in_any_order_of_arrival() {
        let latest = Latest::default();
        let first = latest.arrive(turn(1, 1));
        assert!(first.check().is_ok());
        let third = latest.arrive(turn(1, 3));
        let second = latest.arrive(turn(1, 2));
        assert!(first.check().is_err());
        assert!(second.check().is_err());
        assert!(third.check().is_ok());
    }

    #[test]
    fn a_page_that_loads_again_is_not_behind_the_one_before() {
        let latest = Latest::default();
        let old = latest.arrive(turn(1, 9));
        let new = latest.arrive(turn(2, 1));
        assert!(new.check().is_ok());
        // A late call of the page that is gone ends no call of this one.
        latest.arrive(turn(1, 10));
        assert!(new.check().is_ok());
        assert!(old.check().is_err());
    }

    #[test]
    fn a_search_of_one_command_ends_none_of_another() {
        let searches = Searches::default();
        let songs = searches.songs.arrive(turn(1, 1));
        searches.library.arrive(turn(1, 2));
        assert!(songs.check().is_ok());
    }
}
