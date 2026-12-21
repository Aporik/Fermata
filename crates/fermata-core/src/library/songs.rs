//! Finds song lines of shown setlists. Reads only the Workspace's derived lines.

use serde::Serialize;

use super::{LIMIT, LibraryItem, fold, library_item, query_words};
use crate::archive::order;
use crate::index::{self, Workspace};
use crate::music::stats::{Play, play};
use crate::music::{RowKey, Song};

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongResults {
    /// Newest broadcast first, then by start. At most [`LIMIT`].
    pub lines: Vec<SongHit>,
    /// Total matching lines, before the limit.
    pub count: u32,
}

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongHit {
    pub item: LibraryItem,
    /// The line or authored row, which song mode plays by.
    pub key: RowKey,
    /// On the item's clock, where placed.
    pub start: Option<f64>,
    /// On the online video's own seconds, where placed.
    pub remote: Option<f64>,
    pub songs: Vec<Song>,
    /// Where it can play, if anywhere.
    pub play: Option<Play>,
}

/// Lines whose raw text, titles or artists hold every word. Blank finds nothing.
pub fn search_songs(workspace: &Workspace, text: &str) -> index::Result<SongResults> {
    let folded = fold(text);
    let words = query_words(&folded);
    if words.is_empty() {
        return Ok(SongResults {
            lines: Vec::new(),
            count: 0,
        });
    }
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let facts = workspace.item_facts()?;
    let mut found = Vec::new();
    for (id, lines) in workspace.song_lines()? {
        let Some(entry) = items.get(&id) else {
            continue;
        };
        let Some(channel) = channels.get(&entry.owner) else {
            continue;
        };
        for (position, line) in lines.into_iter().enumerate() {
            let mut haystack = fold(&line.raw);
            for song in &line.songs {
                haystack.push('\n');
                haystack.push_str(&fold(&song.title));
                if let Some(artist) = &song.artist {
                    haystack.push('\n');
                    haystack.push_str(&fold(artist));
                }
            }
            if words.iter().all(|word| haystack.contains(word)) {
                found.push((entry, channel, position, line));
            }
        }
    }
    let at = |entry: &crate::archive::ItemEntry| {
        facts
            .dates
            .of(&entry.record)
            .and_then(|date| order::earliest(&date))
    };
    found.sort_by(|a, b| {
        (std::cmp::Reverse(at(a.0)), a.0.record.id())
            .cmp(&(std::cmp::Reverse(at(b.0)), b.0.record.id()))
            .then(a.2.cmp(&b.2))
    });
    let count = u32::try_from(found.len()).unwrap_or(u32::MAX);
    let lines = (found.into_iter().take(LIMIT))
        .map(|(entry, channel, _, line)| SongHit {
            item: library_item(entry, &channel.record, &facts),
            play: play(entry, &line),
            key: line.key,
            start: line.start,
            remote: line.remote,
            songs: line.songs,
        })
        .collect();
    Ok(SongResults { lines, count })
}
