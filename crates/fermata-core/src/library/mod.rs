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

use crate::archive::order;
use crate::archive::{
    Channel, ChannelEntry, ChannelId, ItemEntry, ItemId, Provider, Published, SourceId, UserWork,
};
use crate::channels::{Airing, Listed, airings, is_broadcast, local_thumbnail_file};
use crate::index::{self, ItemFacts, Workspace};
use crate::tags::{self, Tags};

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
    /// Takes only items with this tag, ignoring case, width, and kana script. Posts and
    /// playlists have none, so it leaves them alone.
    pub tag: Option<String>,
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
    /// The item is or was a live broadcast, which can have a chat replay.
    pub broadcast: bool,
    /// The percentage watched, while the next play resumes there.
    pub watched: Option<u8>,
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
    pub fn of(entry: &ItemEntry) -> Self {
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
    let (work, setlists) = (workspace.user_work()?, workspace.setlists()?);
    let tags = Tags::new(&work, &setlists, workspace)?;
    let airings = airings(workspace)?;
    let infos = workspace.info_tabs()?;
    let listed: HashMap<ChannelId, Listed> = channels
        .iter()
        .map(|(&id, entry)| (id, Listed::index(&entry.record)))
        .collect();
    let narrowed = query.tag.as_deref().map(fold);
    let folded = fold(&query.text);
    let words = query_words(&folded);
    let video = query.text.trim();
    let names: HashMap<ChannelId, String> = channels
        .iter()
        .map(|(&id, entry)| (id, fold(&entry.record.name)))
        .collect();
    let by_channel = youtube_channels(&channels);
    let by_video = youtube_items(&channels, &items);
    let facts = workspace.item_facts()?;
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
        if !by_title || narrowed.is_some() {
            let airing = airings.get(&entry.record.id()).copied();
            let info = infos.get(&entry.record.id()).copied();
            let kind = listed[&entry.owner].kind(&entry.record, airing, info);
            let tags = tags.of(&entry.record, kind);
            let found = by_title
                || words.iter().all(|word| {
                    title.contains(word)
                        || folded_name.contains(word)
                        || (tags.iter().flat_map(|tag| tags::searched(tag)))
                            .any(|tag| tag.contains(word))
                });
            let wanted = |wanted: &String| tags.iter().any(|tag| fold(tag) == *wanted);
            if !found || !narrowed.as_ref().is_none_or(wanted) {
                continue;
            }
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
    for (Group { owner, .. }, mut entries) in matches {
        let channel = &channels[&owner].record;
        order::sort_newest_first(channel, &mut entries, |e| &e.record, &facts.dates);
        found.extend(
            entries
                .into_iter()
                .take(LIMIT - found.len())
                .map(|entry| library_item(entry, channel, &facts)),
        );
        if found.len() >= LIMIT {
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
        &facts,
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
    let facts = workspace.item_facts()?;
    Ok(ids
        .iter()
        .filter_map(|id| {
            let entry = items.get(id)?;
            let channel = channels.get(&entry.owner)?;
            Some(library_item(entry, &channel.record, &facts))
        })
        .collect())
}

/// The broadcasts that the last tab listing showed as live, sorted by channel name and title.
pub fn on_air(workspace: &Workspace) -> index::Result<Vec<LibraryItem>> {
    let live: Vec<_> = (airings(workspace)?.into_iter())
        .filter_map(|(item, airing)| (airing == Airing::Live).then_some(item))
        .collect();
    let mut found = items(workspace, &live)?;
    found.sort_by_cached_key(|item| (fold(&item.channel_name), fold(&item.title), item.id));
    Ok(found)
}

/// Every tag of the person's own on an item, once ignoring case, width, and kana script, sorted
/// that way. Of tags that fold alike, the one on the item with the lowest ID is kept.
pub fn own_tags(workspace: &Workspace) -> index::Result<Vec<String>> {
    let work = workspace.user_work()?;
    let mut found = BTreeMap::new();
    for tag in work.values().flat_map(UserWork::tags) {
        if tags::built_in(tag).is_none() {
            found.entry(fold(tag)).or_insert_with(|| tag.clone());
        }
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

pub(crate) fn library_item(entry: &ItemEntry, channel: &Channel, facts: &ItemFacts) -> LibraryItem {
    LibraryItem {
        id: entry.record.id(),
        title: entry.record.title.clone(),
        channel: channel.id(),
        channel_name: channel.name.clone(),
        source: entry.record.source().cloned(),
        published: facts.dates.of(&entry.record),
        duration_seconds: entry.record.duration,
        media: MediaState::of(entry),
        has_thumbnail: local_thumbnail_file(&entry.record).is_some()
            || !entry.record.thumbnails.is_empty(),
        broadcast: is_broadcast(channel, &entry.record),
        watched: facts.watched(&entry.record),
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
