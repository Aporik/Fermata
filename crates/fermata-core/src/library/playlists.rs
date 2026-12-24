//! Lists, reads, and searches followed playlists from the Workspace index only.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use jiff::Timestamp;
use serde::Serialize;

use crate::archive::{
    ChannelEntry, ChannelId, ItemEntry, ItemId, Playlist, PlaylistEntry, PlaylistId, SourceId,
    playlist::{Availability, Entry},
};
use crate::index::{self, ItemFacts, Workspace};

use super::{
    LibraryItem, MediaState, SearchScope, fold, library_item, youtube_channels, youtube_items,
};

/// How many entries the search for a playlist's cover reads first.
const FIRST_READ: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum PlaylistAvailability {
    Available,
    Unavailable,
}

impl From<Availability> for PlaylistAvailability {
    fn from(value: Availability) -> Self {
        match value {
            Availability::Available => Self::Available,
            Availability::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryPlaylist {
    pub id: PlaylistId,
    pub name: String,
    pub source: SourceId,
    pub publisher_channel: Option<ChannelId>,
    pub publisher_name: Option<String>,
    pub entry_count: u32,
    pub unavailable_count: u32,
    pub removed_count: u32,
    /// First entry in the saved order that Fermata holds with a thumbnail or saved media.
    pub cover_item: Option<LibraryItem>,
    /// First matching entry title when the playlist name and publisher did not match.
    pub matched_entry: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PlaylistItemEntry {
    pub video: String,
    pub title: Option<String>,
    pub uploader_name: Option<String>,
    pub availability: PlaylistAvailability,
    pub item: Option<LibraryItem>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PlaylistRemovedEntry {
    pub video: String,
    pub occurrence: u32,
    pub title: Option<String>,
    pub uploader_name: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub seen: Timestamp,
    pub item: Option<LibraryItem>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDetail {
    pub playlist: LibraryPlaylist,
    pub entries: Vec<PlaylistItemEntry>,
    pub removed: Vec<PlaylistRemovedEntry>,
}

/// Every followed playlist in the Workspace, or only those that `publisher` published, sorted by
/// name.
pub fn playlists(
    workspace: &Workspace,
    publisher: Option<ChannelId>,
) -> index::Result<Vec<LibraryPlaylist>> {
    let _read = workspace.read()?;
    let channels = workspace.channels()?;
    let by_channel = youtube_channels(&channels);
    let mut found: Vec<_> = (workspace.playlists()?.into_values())
        .map(|entry| entry.record)
        .filter(|record| {
            let published_by = || resolve_uploader(record.publisher.as_deref(), &by_channel).0;
            publisher.is_none() || published_by() == publisher
        })
        .collect();
    found.sort_by_cached_key(|record| (fold(&record.name), record.id()));
    (found.iter())
        .map(|record| {
            let cover = read_cover(workspace, &channels, record.entries())?;
            Ok(summarize(record, &by_channel, cover, None))
        })
        .collect()
}

/// One followed playlist in saved order, with removed entries most recently seen first.
pub fn playlist(workspace: &Workspace, id: PlaylistId) -> index::Result<Option<PlaylistDetail>> {
    let Some(PlaylistEntry { record, .. }) = workspace.playlist(id)? else {
        return Ok(None);
    };
    let channels = workspace.channels()?;
    let by_channel = youtube_channels(&channels);
    let videos: Vec<_> = (record.entries().iter().map(|entry| entry.video.as_str()))
        .chain(record.removed().iter().map(|entry| entry.video.as_str()))
        .collect();
    let (items, facts) = claimants(workspace, &videos)?;
    let by_video = youtube_items(&channels, &items);
    let cover = cover(record.entries(), &channels, &by_video, &facts);
    let summary = summarize(&record, &by_channel, cover, None);
    let entries = record
        .entries()
        .iter()
        .map(|item| {
            let resolved_item = resolve_item(&item.video, &channels, &by_video, &facts);
            let (_, uploader_name) = resolve_uploader(item.uploader.as_deref(), &by_channel);
            PlaylistItemEntry {
                video: item.video.clone(),
                title: item.title.clone(),
                uploader_name,
                availability: item.availability.into(),
                item: resolved_item,
            }
        })
        .collect();
    let mut removed: Vec<_> = record
        .removed()
        .iter()
        .map(|item| {
            let resolved_item = resolve_item(&item.video, &channels, &by_video, &facts);
            let (_, uploader_name) = resolve_uploader(item.uploader.as_deref(), &by_channel);
            PlaylistRemovedEntry {
                video: item.video.clone(),
                occurrence: item.occurrence,
                title: item.title.clone(),
                uploader_name,
                seen: item.seen,
                item: resolved_item,
            }
        })
        .collect();
    removed.sort_by_key(|item| Reverse(item.seen));
    Ok(Some(PlaylistDetail {
        playlist: summary,
        entries,
        removed,
    }))
}

pub(super) fn search_playlists(
    scope: &SearchScope,
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    youtube_items: &HashMap<&str, &ItemEntry>,
    playlists: &BTreeMap<PlaylistId, PlaylistEntry>,
    facts: &ItemFacts,
    words: &[&str],
) -> (Vec<LibraryPlaylist>, u32) {
    let mut matched = Vec::new();
    for entry in playlists.values() {
        let record = &entry.record;
        let folded_name = fold(&record.name);
        let (_, publisher_name) = resolve_uploader(record.publisher.as_deref(), youtube_channels);
        let folded_publisher = publisher_name
            .as_deref()
            .or(record.publisher.as_deref())
            .map(fold)
            .unwrap_or_default();
        let by_header = (!scope.id().is_empty() && record.source().id == scope.id())
            || words
                .iter()
                .all(|word| folded_name.contains(word) || folded_publisher.contains(word));
        let matched_entry = if by_header {
            None
        } else {
            let Some(found) = matching_entry(
                record,
                &folded_name,
                &folded_publisher,
                channels,
                youtube_channels,
                youtube_items,
                words,
                scope.id(),
            ) else {
                continue;
            };
            Some(found)
        };
        matched.push(((folded_name, record.id()), record, matched_entry));
    }
    let total = u32::try_from(matched.len()).unwrap_or(u32::MAX);
    matched.sort_by(|(a, _, _), (b, _, _)| a.cmp(b));
    let found = matched
        .into_iter()
        .take(scope.limit())
        .map(|(_, record, matched_entry)| {
            let cover = cover(record.entries(), channels, youtube_items, facts);
            summarize(record, youtube_channels, cover, matched_entry)
        })
        .collect();
    (found, total)
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper borrowing precomputed search lookup tables"
)]
fn matching_entry(
    record: &Playlist,
    folded_name: &str,
    folded_publisher: &str,
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    youtube_items: &HashMap<&str, &ItemEntry>,
    words: &[&str],
    raw_id: &str,
) -> Option<String> {
    let entries = record
        .entries()
        .iter()
        .map(|e| (e.video.as_str(), e.title.as_deref(), e.uploader.as_deref()))
        .chain(
            record
                .removed()
                .iter()
                .map(|r| (r.video.as_str(), r.title.as_deref(), r.uploader.as_deref())),
        );
    for (video, title, uploader) in entries {
        let item = youtube_items.get(video).copied();
        let display_title = title
            .or_else(|| item.map(|i| i.record.title.as_str()))
            .unwrap_or(video);
        if !raw_id.is_empty() && video == raw_id {
            return Some(display_title.to_owned());
        }
        let mut hay = String::new();
        if let Some(title) = title {
            hay.push_str(title);
        }
        if let Some(item) = item {
            hay.push(' ');
            hay.push_str(&item.record.title);
            if let Some(channel) = channels.get(&item.owner) {
                hay.push(' ');
                hay.push_str(&channel.record.name);
            }
        }
        if let Some(uploader) = uploader {
            if let Some((_, name)) = youtube_channels.get(uploader) {
                hay.push(' ');
                hay.push_str(name);
            }
            hay.push(' ');
            hay.push_str(uploader);
        }
        let folded_entry = fold(&hay);
        if words.iter().all(|word| {
            folded_name.contains(word)
                || folded_publisher.contains(word)
                || folded_entry.contains(word)
        }) {
            return Some(display_title.to_owned());
        }
    }
    None
}

/// The first of `entries` that has a picture to show, or else the first that Fermata holds.
fn cover(
    entries: &[Entry],
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    youtube_items: &HashMap<&str, &ItemEntry>,
    facts: &ItemFacts,
) -> Option<LibraryItem> {
    let held = || {
        let resolve = |entry: &Entry| resolve_item(&entry.video, channels, youtube_items, facts);
        entries.iter().filter_map(resolve)
    };
    held().find(has_picture).or_else(|| held().next())
}

fn has_picture(item: &LibraryItem) -> bool {
    item.has_thumbnail || item.media == MediaState::Saved
}

/// [`cover`], reading only as many items as it takes to find one. Each read takes twice the
/// entries of the last, so a playlist that Fermata holds nothing of needs few reads too.
fn read_cover(
    workspace: &Workspace,
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    entries: &[Entry],
) -> index::Result<Option<LibraryItem>> {
    let mut fallback = None;
    let (mut rest, mut size) = (entries, FIRST_READ);
    while !rest.is_empty() {
        let (next, later) = rest.split_at(size.min(rest.len()));
        let videos: Vec<_> = next.iter().map(|entry| entry.video.as_str()).collect();
        let (items, facts) = claimants(workspace, &videos)?;
        let found = cover(next, channels, &youtube_items(channels, &items), &facts);
        if found.as_ref().is_some_and(has_picture) {
            return Ok(found);
        }
        fallback = fallback.or(found);
        (rest, size) = (later, size * 2);
    }
    Ok(fallback)
}

/// The items that claim one of `videos`, and what the Workspace knows of them beside their records.
fn claimants(
    workspace: &Workspace,
    videos: &[&str],
) -> index::Result<(BTreeMap<ItemId, ItemEntry>, ItemFacts)> {
    let items = workspace.items_by_source(videos)?;
    if items.is_empty() {
        return Ok((items, ItemFacts::default()));
    }
    let ids: Vec<_> = items.keys().copied().collect();
    let facts = workspace.item_facts_of(&ids)?;
    Ok((items, facts))
}

fn summarize(
    record: &Playlist,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    cover_item: Option<LibraryItem>,
    matched_entry: Option<String>,
) -> LibraryPlaylist {
    let (publisher_channel, publisher_name) =
        resolve_uploader(record.publisher.as_deref(), youtube_channels);
    let unavailable = (record.entries().iter())
        .filter(|entry| entry.availability == Availability::Unavailable)
        .count();
    LibraryPlaylist {
        id: record.id(),
        name: record.name.clone(),
        source: record.source().clone(),
        publisher_channel,
        publisher_name,
        entry_count: u32::try_from(record.entries().len()).unwrap_or(u32::MAX),
        unavailable_count: u32::try_from(unavailable).unwrap_or(u32::MAX),
        removed_count: u32::try_from(record.removed().len()).unwrap_or(u32::MAX),
        cover_item,
        matched_entry,
    }
}

fn resolve_uploader(
    uploader: Option<&str>,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
) -> (Option<ChannelId>, Option<String>) {
    match uploader.and_then(|id| youtube_channels.get(id).copied()) {
        Some((id, name)) => (Some(id), Some(name.to_owned())),
        None => (None, None),
    }
}

fn resolve_item(
    video: &str,
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    youtube_items: &HashMap<&str, &ItemEntry>,
    facts: &ItemFacts,
) -> Option<LibraryItem> {
    let entry = youtube_items.get(video).copied()?;
    let channel = channels.get(&entry.owner)?;
    Some(library_item(entry, &channel.record, facts))
}
