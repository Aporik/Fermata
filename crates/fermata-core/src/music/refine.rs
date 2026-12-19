//! Parsed entries, their matches and their display, derived together on read.

use super::catalog::Catalog;
use super::display;
use super::matching::{Match, interpretations, match_body};
use super::online::Query;
use super::parse::{Entry, Talk};
use crate::archive::music::SongLink;

#[derive(Clone, Debug, PartialEq)]
pub struct Refined {
    pub entry: Entry,
    pub status: Status,
    pub display: Display,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Milliseconds of the representative or another studio recording.
    Song {
        link: SongLink,
        length: Option<u32>,
    },
    /// Several songs fit, so nothing links.
    Several,
    /// No song fits.
    Parsed,
    NonSong,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub title: String,
    pub artist: Option<String>,
}

/// Match every entry, then infer unlinked display from the list's prevailing layout.
pub fn refine(entries: Vec<Entry>, catalog: &dyn Catalog) -> rusqlite::Result<Vec<Refined>> {
    let mut matches = Vec::with_capacity(entries.len());
    for entry in &entries {
        let found = match entry.talk {
            Some(Talk::Marker) => Match::None,
            _ => match_body(&entry.body, catalog)?,
        };
        matches.push(found);
    }
    Ok(display::infer(entries, matches))
}

/// Title and artist pairs of unmatched song entries, for the online lookup.
pub fn queries(refined: &[Refined]) -> Vec<Query> {
    let mut out: Vec<Query> = Vec::new();
    for row in refined.iter().filter(|r| r.status == Status::Parsed) {
        for interpretation in interpretations(&row.entry.body) {
            let Some(artist) = interpretation.artist else {
                continue;
            };
            let query = Query {
                title: interpretation.title,
                artist,
            };
            if query.key().is_some() && !out.iter().any(|q| q.key() == query.key()) {
                out.push(query);
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "refine_tests.rs"]
mod tests;
