//! Finds items, posts, and followed playlists across every channel. Reads only the Workspace, so
//! it works offline.

mod playlists;
mod posts;
mod songs;
#[cfg(test)]
mod tests;
mod transcripts;

use std::collections::{BTreeMap, HashMap};

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::{Deserialize, Serialize};

use crate::archive::order::{self, Dates};
use crate::archive::{ChannelEntry, ChannelId, ItemEntry, ItemId, Provider, Published, SourceId};
use crate::channels::local_thumbnail_file;
use crate::index::{self, Workspace};
use crate::youtube::setlists::suggests_singing;

/// The tag the setlist holds, folded.
const SINGING: &str = "singing";

pub use playlists::{
    LibraryPlaylist, PlaylistAvailability, PlaylistDetail, PlaylistItemEntry, PlaylistRemovedEntry,
    playlist, playlists,
};
pub use posts::{
    LibraryPost, LibraryPostPoll, LibraryPostPollChoice, LibraryPostRepost, LibraryPostVideo,
    PostAudience,
};
pub use songs::{SongHit, SongResults, search_songs};
pub use transcripts::{TextPart, TranscriptHit, TranscriptResults, search_transcripts};

/// The most items one search returns. The counts still cover every match.
pub const LIMIT: usize = 200;
/// Later words are ignored.
pub const MAX_WORDS: usize = 8;

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryQuery {
    /// Words that must each appear in the title, the channel name, or one of the item's tags,
    /// ignoring case, width, and kana script. Text equal to a YouTube video ID also finds that
    /// item. Blank matches every item.
    pub text: String,
    pub filter: LibraryFilter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum LibraryFilter {
    All,
    /// Items with a representative version, including one whose file is missing.
    Saved,
    MetadataOnly,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryResults {
    /// Items whose titles match come first, then items matched through their channel name or
    /// tags. Each group lists channels by name and items newest first. At most [`LIMIT`].
    pub items: Vec<LibraryItem>,
    /// Matches of the text under each filter, before the limit.
    pub counts: LibraryCounts,
    /// Posts whose body or attachments match come first, then channel-name matches, newest first.
    /// At most [`LIMIT`].
    pub posts: Vec<LibraryPost>,
    /// Total matching posts, before the limit.
    pub post_count: u32,
    /// Followed playlists whose names match come first, then publisher and entry matches.
    /// At most [`LIMIT`].
    pub playlists: Vec<LibraryPlaylist>,
    /// Total matching followed playlists, before the limit.
    pub playlist_count: u32,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryCounts {
    pub all: u32,
    pub saved: u32,
    pub metadata_only: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: ItemId,
    pub title: String,
    pub channel: ChannelId,
    pub channel_name: String,
    /// `None` for a local item without a provider identity.
    pub source: Option<SourceId>,
    /// A broadcast's actual or scheduled start when the Workspace knows one, else the publication
    /// date. The item sorts by it.
    pub published: Option<Published>,
    pub duration_seconds: Option<u32>,
    pub media: MediaState,
    pub has_thumbnail: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum MediaState {
    MetadataOnly,
    /// The representative version is in the item folder.
    Saved,
    /// The representative version was not in the item folder at the last scan.
    FileMissing,
}

impl MediaState {
    pub(crate) fn of(entry: &ItemEntry) -> Self {
        match entry.record.representative() {
            None => Self::MetadataOnly,
            Some(version) if entry.missing.contains(&version.id) => Self::FileMissing,
            Some(_) => Self::Saved,
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Saved => 2,
            Self::FileMissing => 1,
            Self::MetadataOnly => 0,
        }
    }
}

impl LibraryFilter {
    fn admits(self, media: MediaState) -> bool {
        match self {
            Self::All => true,
            Self::Saved => media != MediaState::MetadataOnly,
            Self::MetadataOnly => media == MediaState::MetadataOnly,
        }
    }
}

/// Lists matches by title before the rest, then channels by name.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Group<'a> {
    beyond_title: bool,
    folded_name: String,
    name: &'a str,
    owner: ChannelId,
}

pub fn search(workspace: &Workspace, query: &LibraryQuery) -> index::Result<LibraryResults> {
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let posts_index = workspace.posts()?;
    let playlists_index = workspace.playlists()?;
    // The `singing` tag is the setlist's, as Tags shows it, never one of the person's own.
    let setlists = workspace.setlists()?;
    let tags: HashMap<ItemId, Vec<String>> = (workspace.tags()?.into_iter())
        .map(|(item, tags)| {
            let folded = tags.iter().map(|tag| fold(tag));
            (item, folded.filter(|tag| tag != SINGING).collect())
        })
        .collect();
    let folded = fold(&query.text);
    let words = query_words(&folded);
    let video = query.text.trim();
    let names: HashMap<ChannelId, String> = channels
        .iter()
        .map(|(&id, entry)| (id, fold(&entry.record.name)))
        .collect();
    let by_channel = youtube_channels(&channels);
    let by_video = youtube_items(&channels, &items);
    let dates = workspace.dates()?;
    let mut counts = LibraryCounts::default();
    let mut matches: BTreeMap<Group, Vec<&ItemEntry>> = BTreeMap::new();
    for entry in items.values() {
        let (Some(channel), Some(folded_name)) =
            (channels.get(&entry.owner), names.get(&entry.owner))
        else {
            continue;
        };
        let title = fold(&entry.record.title);
        let by_title = words.iter().all(|word| title.contains(word))
            || entry
                .record
                .source()
                .is_some_and(|source| source.id == video);
        let tags = tags.get(&entry.record.id()).map_or(&[][..], Vec::as_slice);
        let singing = (setlists.get(&entry.record.id()))
            .and_then(|setlist| setlist.singing)
            .unwrap_or_else(|| suggests_singing(&entry.record.title));
        if !by_title
            && !words.iter().all(|word| {
                title.contains(word)
                    || folded_name.contains(word)
                    || tags.iter().any(|tag| tag.contains(word))
                    || (singing && SINGING.contains(word))
            })
        {
            continue;
        }
        let media = MediaState::of(entry);
        counts.all += 1;
        counts.saved += u32::from(LibraryFilter::Saved.admits(media));
        counts.metadata_only += u32::from(LibraryFilter::MetadataOnly.admits(media));
        if query.filter.admits(media) {
            let group = Group {
                beyond_title: !by_title,
                folded_name: folded_name.clone(),
                name: &channel.record.name,
                owner: entry.owner,
            };
            matches.entry(group).or_default().push(entry);
        }
    }
    let mut found = Vec::new();
    for (Group { name, owner, .. }, mut entries) in matches {
        order::sort_newest_first(
            &channels[&owner].record,
            &mut entries,
            |e| &e.record,
            &dates,
        );
        found.extend(
            entries
                .into_iter()
                .map(|entry| library_item(entry, owner, name, &dates)),
        );
        if found.len() >= LIMIT {
            found.truncate(LIMIT);
            break;
        }
    }
    let (found_posts, post_count) = posts::search_posts(
        &channels,
        &names,
        &by_channel,
        &by_video,
        &posts_index,
        &words,
        video,
    );
    let (found_playlists, playlist_count) = playlists::search_playlists(
        &channels,
        &by_channel,
        &by_video,
        &playlists_index,
        &dates,
        &words,
        video,
    );
    Ok(LibraryResults {
        items: found,
        counts,
        posts: found_posts,
        post_count,
        playlists: found_playlists,
        playlist_count,
    })
}

/// The first [`MAX_WORDS`] distinct words of a folded query.
fn query_words(folded: &str) -> Vec<&str> {
    let mut words: Vec<&str> = Vec::new();
    for word in folded.split_whitespace() {
        if words.len() == MAX_WORDS {
            break;
        }
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words
}

/// The items with these IDs, in this order. An ID the Workspace does not hold is left out.
pub fn items(workspace: &Workspace, ids: &[ItemId]) -> index::Result<Vec<LibraryItem>> {
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let dates = workspace.dates()?;
    Ok(ids
        .iter()
        .filter_map(|id| {
            let entry = items.get(id)?;
            let channel = channels.get(&entry.owner)?;
            Some(library_item(
                entry,
                entry.owner,
                &channel.record.name,
                &dates,
            ))
        })
        .collect())
}

/// The items the person marked as favorites. Channels go by name, and each lists its items newest
/// first.
pub fn favorites(workspace: &Workspace) -> index::Result<Vec<LibraryItem>> {
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let dates = workspace.dates()?;
    let mut groups: BTreeMap<(String, ChannelId), Vec<&ItemEntry>> = BTreeMap::new();
    for entry in workspace.favorites()?.iter().filter_map(|id| items.get(id)) {
        if let Some(channel) = channels.get(&entry.owner) {
            (groups.entry((fold(&channel.record.name), entry.owner)))
                .or_default()
                .push(entry);
        }
    }
    let mut found = Vec::new();
    for ((_, owner), mut entries) in groups {
        let ChannelEntry { record, .. } = &channels[&owner];
        order::sort_newest_first(record, &mut entries, |e| &e.record, &dates);
        found.extend(
            (entries.into_iter()).map(|entry| library_item(entry, owner, &record.name, &dates)),
        );
    }
    Ok(found)
}

/// Every tag on an item, once ignoring case, width, and kana script, sorted that way. Of tags
/// that fold alike, the one on the item with the lowest ID is kept.
pub fn tags(workspace: &Workspace) -> index::Result<Vec<String>> {
    let by_item: BTreeMap<ItemId, Vec<String>> = workspace.tags()?.into_iter().collect();
    let mut found = BTreeMap::new();
    for tag in by_item.into_values().flatten() {
        found.entry(fold(&tag)).or_insert(tag);
    }
    Ok(found.into_values().collect())
}

pub(super) fn youtube_channels(
    channels: &BTreeMap<ChannelId, ChannelEntry>,
) -> HashMap<&str, (ChannelId, &str)> {
    let mut found = HashMap::new();
    for (&id, entry) in channels {
        for source in entry.record.sources() {
            if source.provider == Provider::Youtube {
                found
                    .entry(source.id.as_str())
                    .or_insert((id, entry.record.name.as_str()));
            }
        }
    }
    found
}

/// Maps each YouTube video ID to the best indexed item (preferring saved media, then lowest ID).
pub(super) fn youtube_items<'a>(
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    items: &'a BTreeMap<ItemId, ItemEntry>,
) -> HashMap<&'a str, &'a ItemEntry> {
    let mut found: HashMap<&'a str, &'a ItemEntry> = HashMap::new();
    for entry in items.values() {
        if !channels.contains_key(&entry.owner) {
            continue;
        }
        let Some(source) = entry.record.source() else {
            continue;
        };
        if source.provider != Provider::Youtube {
            continue;
        }
        found
            .entry(source.id.as_str())
            .and_modify(|current| {
                if MediaState::of(entry).rank() > MediaState::of(current).rank() {
                    *current = entry;
                }
            })
            .or_insert(entry);
    }
    found
}

pub(crate) fn library_item(
    entry: &ItemEntry,
    owner: ChannelId,
    channel_name: &str,
    dates: &Dates,
) -> LibraryItem {
    LibraryItem {
        id: entry.record.id(),
        title: entry.record.title.clone(),
        channel: owner,
        channel_name: channel_name.to_owned(),
        source: entry.record.source().cloned(),
        published: dates.of(&entry.record),
        duration_seconds: entry.record.duration,
        media: MediaState::of(entry),
        has_thumbnail: local_thumbnail_file(&entry.record).is_some()
            || !entry.record.thumbnails.is_empty(),
    }
}

/// NFKC, lowercase, then katakana as hiragana, so width, case, and kana script do not matter.
pub fn fold(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize(text)
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '\u{30A1}'..='\u{30F6}' | '\u{30FD}'..='\u{30FE}' => {
                char::from_u32(u32::from(c) - 0x60).unwrap_or(c)
            }
            _ => c,
        })
        .collect()
}
