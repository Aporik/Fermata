//! Finds song lines of shown setlists. Reads only the Workspace's derived lines.

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;

use super::{LibraryItem, SearchScope, fold, library_item, query_words};
use crate::archive::{ChannelId, ItemEntry, ItemId};
use crate::index::{self, Workspace};
use crate::music::stats::{Play, play};
use crate::music::{RowKey, Song};

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongResults {
    /// By broadcast, newest first unless sorted by the oldest, then by start.
    pub lines: Vec<SongHit>,
    /// Total matching lines, before the limit.
    pub count: u32,
    /// The channels of every line that matches when the scope names no channel.
    pub channels: BTreeSet<ChannelId>,
}

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongHit {
    pub item: LibraryItem,
    #[serde(flatten)]
    pub line: SungLine,
}

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SungLine {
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

impl SungLine {
    pub(super) fn new(entry: &ItemEntry, line: index::SongLine) -> Self {
        Self {
            play: play(entry, &line),
            key: line.key,
            start: line.start,
            remote: line.remote,
            songs: line.songs,
        }
    }
}

/// Each item's lines whose raw text, titles or artists hold every word, in their order. No words
/// find nothing.
pub(super) fn matching(
    workspace: &Workspace,
    words: &[&str],
) -> index::Result<HashMap<ItemId, Vec<index::SongLine>>> {
    if words.is_empty() {
        return Ok(HashMap::new());
    }
    let mut found = HashMap::new();
    for (id, mut lines) in workspace.song_lines()? {
        lines.retain(|line| {
            let mut haystack = fold(&line.raw);
            for song in &line.songs {
                haystack.push('\n');
                haystack.push_str(&fold(&song.title));
                if let Some(artist) = &song.artist {
                    haystack.push('\n');
                    haystack.push_str(&fold(artist));
                }
            }
            words.iter().all(|word| haystack.contains(word))
        });
        if !lines.is_empty() {
            found.insert(id, lines);
        }
    }
    Ok(found)
}

/// Lines whose raw text, titles or artists hold every word, without those of hidden items. Blank
/// finds nothing.
pub fn search_songs(workspace: &Workspace, scope: &SearchScope) -> index::Result<SongResults> {
    let folded = fold(&scope.text);
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let facts = workspace.item_facts()?;
    let hidden = workspace.hidden()?;
    let mut found_channels = BTreeSet::new();
    let mut found = Vec::new();
    for (id, lines) in matching(workspace, &query_words(&folded))? {
        let Some(entry) = items.get(&id).filter(|_| !hidden.contains(&id)) else {
            continue;
        };
        let Some(channel) = channels.get(&entry.owner) else {
            continue;
        };
        found_channels.insert(entry.owner);
        if scope.holds(entry.owner) {
            found.push((entry, channel, lines));
        }
    }
    found.sort_by_cached_key(|(entry, _, _)| {
        (scope.by_date(facts.at(&entry.record)), entry.record.id())
    });
    let count = found.iter().map(|(_, _, lines)| lines.len()).sum::<usize>();
    let lines = (found.into_iter())
        .flat_map(|(entry, channel, lines)| {
            (lines.into_iter()).map(move |line| (entry, channel, line))
        })
        .take(scope.limit())
        .map(|(entry, channel, line)| SongHit {
            item: library_item(entry, &channel.record, &facts),
            line: SungLine::new(entry, line),
        })
        .collect();
    Ok(SongResults {
        lines,
        count: u32::try_from(count).unwrap_or(u32::MAX),
        channels: found_channels,
    })
}
