//! Finds items across every channel. Reads only the Workspace, so it works offline.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::{Deserialize, Serialize};

use crate::archive::{ChannelEntry, ChannelId, ItemEntry, ItemId, Published, SourceId, order};
use crate::channels::local_thumbnail_file;
use crate::index::{self, Workspace};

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
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryCounts {
    pub all: u32,
    pub saved: u32,
    pub metadata_only: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: ItemId,
    pub title: String,
    pub channel: ChannelId,
    pub channel_name: String,
    /// `None` for a local item without a provider identity.
    pub source: Option<SourceId>,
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
    fn of(entry: &ItemEntry) -> Self {
        match entry.record.representative() {
            None => Self::MetadataOnly,
            Some(version) if entry.missing.contains(&version.id) => Self::FileMissing,
            Some(_) => Self::Saved,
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
    let tags: HashMap<ItemId, Vec<String>> = (workspace.tags()?.into_iter())
        .map(|(item, tags)| (item, tags.iter().map(|tag| fold(tag)).collect()))
        .collect();
    let folded = fold(&query.text);
    let mut words: Vec<&str> = Vec::new();
    for word in folded.split_whitespace() {
        if words.len() == MAX_WORDS {
            break;
        }
        if !words.contains(&word) {
            words.push(word);
        }
    }
    let video = query.text.trim();
    let names: HashMap<ChannelId, String> = channels
        .iter()
        .map(|(&id, entry)| (id, fold(&entry.record.name)))
        .collect();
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
        if !by_title
            && !words.iter().all(|word| {
                title.contains(word)
                    || folded_name.contains(word)
                    || tags.iter().any(|tag| tag.contains(word))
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
        order::sort_newest_first(&channels[&owner].record, &mut entries, |e| &e.record);
        found.extend(
            entries
                .into_iter()
                .map(|entry| library_item(entry, owner, name)),
        );
        if found.len() >= LIMIT {
            found.truncate(LIMIT);
            break;
        }
    }
    Ok(LibraryResults {
        items: found,
        counts,
    })
}

/// The items with these IDs, in this order. An ID the Workspace does not hold is left out.
pub fn items(workspace: &Workspace, ids: &[ItemId]) -> index::Result<Vec<LibraryItem>> {
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    Ok(ids
        .iter()
        .filter_map(|id| {
            let entry = items.get(id)?;
            let channel = channels.get(&entry.owner)?;
            Some(library_item(entry, entry.owner, &channel.record.name))
        })
        .collect())
}

/// The items the person marked as favorites. Channels go by name, and each lists its items newest
/// first.
pub fn favorites(workspace: &Workspace) -> index::Result<Vec<LibraryItem>> {
    let channels = workspace.channels()?;
    let items = workspace.items()?;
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
        order::sort_newest_first(record, &mut entries, |e| &e.record);
        found.extend((entries.into_iter()).map(|entry| library_item(entry, owner, &record.name)));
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

fn library_item(entry: &ItemEntry, owner: ChannelId, channel_name: &str) -> LibraryItem {
    LibraryItem {
        id: entry.record.id(),
        title: entry.record.title.clone(),
        channel: owner,
        channel_name: channel_name.to_owned(),
        source: entry.record.source().cloned(),
        published: entry.record.published.clone(),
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
