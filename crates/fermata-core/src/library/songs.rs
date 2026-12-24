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
    let mut places = workspace.song_places(words)?;
    let ids: Vec<ItemId> = places.keys().copied().collect();
    let lines = workspace.song_lines_by_id(&ids)?;
    Ok((lines.into_iter())
        .filter_map(|(id, lines)| Some((id, at(lines, &places.remove(&id)?).collect())))
        .collect())
}

/// The lines at `places`, which are sorted.
fn at(lines: Vec<index::SongLine>, places: &[usize]) -> impl Iterator<Item = index::SongLine> {
    (lines.into_iter().enumerate())
        .filter(|(place, _)| places.binary_search(place).is_ok())
        .map(|(_, line)| line)
}

/// Lines whose raw text, titles or artists hold every word, without those of hidden items. Blank
/// finds nothing.
pub fn search_songs(workspace: &Workspace, scope: &SearchScope) -> index::Result<SongResults> {
    let folded = fold(&scope.text);
    let mut places = workspace.song_places(&query_words(&folded))?;
    let hidden = workspace.hidden()?;
    places.retain(|id, _| !hidden.contains(id));
    let ids: Vec<ItemId> = places.keys().copied().collect();
    let items = workspace.items_by_id(&ids)?;
    let owners = items.values().map(|entry| entry.owner).collect();
    let channels = workspace.channels_by_id(&owners)?;
    let facts = workspace.item_facts_of(&ids)?;
    let mut found_channels = BTreeSet::new();
    let mut found = Vec::new();
    for (id, entry) in &items {
        let Some(channel) = channels.get(&entry.owner) else {
            continue;
        };
        found_channels.insert(entry.owner);
        if scope.holds(entry.owner) {
            found.push((entry, channel, &places[id]));
        }
    }
    found.sort_by_cached_key(|(entry, _, _)| {
        (scope.by_date(facts.at(&entry.record)), entry.record.id())
    });
    let places = found.iter().map(|(_, _, places)| places.len());
    let count = places.sum::<usize>();
    // Each found item has a line, so the shown lines are on no more items than lines.
    found.truncate(scope.limit());
    let shown = found.iter().map(|(entry, _, _)| entry.record.id());
    let mut lines = workspace.song_lines_by_id(&shown.collect::<Vec<_>>())?;
    let lines = (found.into_iter())
        .flat_map(|(entry, channel, places)| {
            let lines = lines.remove(&entry.record.id()).unwrap_or_default();
            at(lines, places).map(move |line| (entry, channel, line))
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
