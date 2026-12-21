//! Lists, reads, and searches followed playlists from the Workspace index only.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use jiff::Timestamp;
use serde::Serialize;

use crate::archive::{
    ChannelEntry, ChannelId, ItemEntry, Playlist, PlaylistEntry, PlaylistId, SourceId,
    playlist::Availability,
};
use crate::index::{self, ItemFacts, Workspace};

use super::{
    LibraryItem, MediaState, SearchScope, fold, library_item, youtube_channels, youtube_items,
};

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
    pub publisher: Option<String>,
    pub publisher_channel: Option<ChannelId>,
    pub publisher_name: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub observed: Option<Timestamp>,
    pub entry_count: u32,
    pub available_count: u32,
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
    pub uploader: Option<String>,
    pub uploader_channel: Option<ChannelId>,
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
    pub uploader: Option<String>,
    pub uploader_channel: Option<ChannelId>,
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

/// Every followed playlist in the Workspace, sorted by name.
pub fn playlists(workspace: &Workspace) -> index::Result<Vec<LibraryPlaylist>> {
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let playlists = workspace.playlists()?;
    let by_channel = youtube_channels(&channels);
    let by_video = youtube_items(&channels, &items);
    let facts = workspace.item_facts()?;
    let mut rows: Vec<_> = playlists
        .values()
        .map(|entry| {
            (
                (fold(&entry.record.name), entry.record.id()),
                summarize(
                    &entry.record,
                    &channels,
                    &by_channel,
                    &by_video,
                    &facts,
                    None,
                ),
            )
        })
        .collect();
    rows.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(rows.into_iter().map(|(_, playlist)| playlist).collect())
}

/// One followed playlist in saved order, with removed entries most recently seen first.
pub fn playlist(workspace: &Workspace, id: PlaylistId) -> index::Result<Option<PlaylistDetail>> {
    let playlists = workspace.playlists()?;
    let Some(entry) = playlists.get(&id) else {
        return Ok(None);
    };
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let by_channel = youtube_channels(&channels);
    let by_video = youtube_items(&channels, &items);
    let facts = workspace.item_facts()?;
    let record = &entry.record;
    let summary = summarize(record, &channels, &by_channel, &by_video, &facts, None);
    let entries = record
        .entries()
        .iter()
        .map(|item| {
            let resolved_item = resolve_item(&item.video, &channels, &by_video, &facts);
            let (uploader_channel, uploader_name) =
                resolve_uploader(item.uploader.as_deref(), &by_channel);
            PlaylistItemEntry {
                video: item.video.clone(),
                title: item.title.clone(),
                uploader: item.uploader.clone(),
                uploader_channel,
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
            let (uploader_channel, uploader_name) =
                resolve_uploader(item.uploader.as_deref(), &by_channel);
            PlaylistRemovedEntry {
                video: item.video.clone(),
                occurrence: item.occurrence,
                title: item.title.clone(),
                uploader: item.uploader.clone(),
                uploader_channel,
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
        let by_name = (!scope.id().is_empty() && record.source().id == scope.id())
            || words.iter().all(|word| folded_name.contains(word));
        let by_header = by_name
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
        matched.push((
            (!by_name, !by_header, folded_name, record.id()),
            record,
            matched_entry,
        ));
    }
    let total = u32::try_from(matched.len()).unwrap_or(u32::MAX);
    matched.sort_by(|(a, _, _), (b, _, _)| a.cmp(b));
    let found = matched
        .into_iter()
        .take(scope.limit())
        .map(|(_, record, matched_entry)| {
            summarize(
                record,
                channels,
                youtube_channels,
                youtube_items,
                facts,
                matched_entry,
            )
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

fn summarize(
    record: &Playlist,
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    youtube_items: &HashMap<&str, &ItemEntry>,
    facts: &ItemFacts,
    matched_entry: Option<String>,
) -> LibraryPlaylist {
    let (publisher_channel, publisher_name) =
        resolve_uploader(record.publisher.as_deref(), youtube_channels);
    let available = record
        .entries()
        .iter()
        .filter(|entry| entry.availability == Availability::Available)
        .count();
    let unavailable = record.entries().len().saturating_sub(available);
    let cover_item = record
        .entries()
        .iter()
        .find_map(|entry| {
            let item = resolve_item(&entry.video, channels, youtube_items, facts)?;
            (item.has_thumbnail || item.media == MediaState::Saved).then_some(item)
        })
        .or_else(|| {
            record
                .entries()
                .iter()
                .find_map(|entry| resolve_item(&entry.video, channels, youtube_items, facts))
        });
    LibraryPlaylist {
        id: record.id(),
        name: record.name.clone(),
        source: record.source().clone(),
        publisher: record.publisher.clone(),
        publisher_channel,
        publisher_name,
        observed: record.observed(),
        entry_count: u32::try_from(record.entries().len()).unwrap_or(u32::MAX),
        available_count: u32::try_from(available).unwrap_or(u32::MAX),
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
