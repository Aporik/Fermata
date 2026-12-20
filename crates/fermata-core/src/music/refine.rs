//! Parsed entries, their matches and their display, derived together on read.

use std::collections::HashMap;

use super::catalog::Catalog;
use super::display;
use super::matching::{Layout, Match, interpretations, match_readings};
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
pub fn refine(mut entries: Vec<Entry>, catalog: &dyn Catalog) -> rusqlite::Result<Vec<Refined>> {
    let mut matches = Vec::with_capacity(entries.len());
    for section in entries.chunk_by_mut(|a, b| a.song_header == b.song_header) {
        let mut evidence = Vec::with_capacity(section.len());
        for entry in section.iter() {
            let readings = interpretations(&display::tidy(&entry.body));
            let found = match entry.talk {
                Some(Talk::Marker) => Match::None,
                _ => match_readings(&readings, catalog)?,
            };
            let verified = matches!(
                found,
                Match::Song {
                    by_artist: true,
                    ..
                }
            );
            evidence.push(Evidence {
                verified,
                split: readings
                    .iter()
                    .any(|r| r.artist.is_some() && r.layout != Layout::Paren),
                candidate: verified || matches!(entry.talk, None | Some(Talk::Label)),
            });
            matches.push(found);
        }
        if section[0].song_header.is_some()
            && let Some(start) = talk_suffix(section, &evidence)
        {
            for entry in &mut section[start..] {
                if !entry.performance {
                    entry.talk.get_or_insert(Talk::Section);
                }
            }
        }
    }
    Ok(display::infer(entries, matches))
}

struct Evidence {
    verified: bool,
    split: bool,
    candidate: bool,
}

fn talk_suffix(section: &[Entry], evidence: &[Evidence]) -> Option<usize> {
    // Every split and verified match must precede the cut, so count them just once.
    if !evidence.iter().any(|e| e.verified)
        || evidence.iter().filter(|e| e.candidate && e.split).count() < 3
    {
        return None;
    }
    let mut first = HashMap::new();
    for (i, entry) in section.iter().enumerate() {
        first.entry(entry.start?).or_insert(i);
    }
    let mut earliest = None;
    let mut candidates = 0;
    let mut first_occurrence = section.len();
    for i in (1..section.len()).rev() {
        if evidence[i].split || evidence[i].verified {
            break;
        }
        candidates += usize::from(evidence[i].candidate);
        let start = section[i].start?;
        // A repeat within the suffix is fine. A time shared across the cut is not.
        first_occurrence = first_occurrence.min(first[&start]);
        if candidates >= 3
            && first_occurrence == i
            && section[i].after_blank
            && start < section[i - 1].start?
        {
            earliest = Some(i);
        }
    }
    earliest
}

#[cfg(test)]
#[path = "refine_tests.rs"]
mod tests;
