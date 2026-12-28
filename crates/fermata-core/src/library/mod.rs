//! Finds items, posts, and followed playlists across every channel. Reads only the Workspace, so
//! it works offline, except for the earlier details and
//! the collaborators of one item.

mod collaborators;
mod earlier;
mod playlists;
mod posts;
mod songs;
#[cfg(test)]
mod tests;
mod transcripts;

use std::borrow::Cow;
use std::cell::LazyCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use icu_normalizer::ComposingNormalizerBorrowed;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::archive::order;
use crate::archive::{
    Channel, ChannelEntry, ChannelId, ItemEntry, ItemId, Provider, Published, SourceId, Tab,
    UserWork,
};
use crate::channels::{
    Airing, Listed, airings, is_broadcast, is_broadcast_by, live_videos, local_thumbnail_file,
};
use crate::index::{self, ItemFacts, Workspace};
use crate::tags::{self, Tags};

pub use collaborators::collaborators;
pub use earlier::{EarlierDetails, earlier_details};
pub use playlists::{
    LibraryPlaylist, PlaylistAvailability, PlaylistDetail, PlaylistItemEntry, PlaylistRemovedEntry,
    playlist, playlists,
};
pub use posts::{
    LibraryPost, LibraryPostPoll, LibraryPostPollChoice, LibraryPostRepost, LibraryPostVideo,
    PostAudience,
};
pub use songs::{SongHit, SongResults, SungLine, search_songs};
pub use transcripts::{TextPart, TranscriptHit, TranscriptResults, search_transcripts};

/// Later words are ignored.
pub const MAX_WORDS: usize = 8;

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SearchScope {
    /// Words that must each appear, ignoring case, width, and kana script.
    pub text: String,
    /// Takes only what this channel holds. Followed playlists belong to none, so it leaves them
    /// alone.
    pub channel: Option<ChannelId>,
    pub sort: SearchSort,
    /// The most results of each kind to return. The counts still cover every match.
    pub limit: u32,
}

impl SearchScope {
    /// The first 200 results of every channel, newest first.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            channel: None,
            sort: SearchSort::Newest,
            limit: 200,
        }
    }

    /// The text as an ID, which finds the video, post or playlist it names.
    fn id(&self) -> &str {
        self.text.trim()
    }

    fn limit(&self) -> usize {
        usize::try_from(self.limit).unwrap_or(usize::MAX)
    }

    fn holds(&self, channel: ChannelId) -> bool {
        self.channel.is_none_or(|wanted| wanted == channel)
    }

    /// Orders by date, as this scope sorts. Without a date a result comes last either way.
    fn by_date(
        &self,
        at: Option<Timestamp>,
    ) -> (bool, Reverse<Option<Timestamp>>, Option<Timestamp>) {
        match self.sort {
            SearchSort::Oldest => (at.is_none(), Reverse(None), at),
            SearchSort::Newest => (at.is_none(), Reverse(at), None),
        }
    }
}

/// By date. Followed playlists have none, so they always list by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum SearchSort {
    Newest,
    Oldest,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryQuery {
    /// Its words match the title, the channel name, or one of the item's tags, or together one of
    /// its song lines. Text equal to a YouTube video ID also finds that item. Blank matches every
    /// item.
    pub scope: SearchScope,
    pub filter: LibraryFilter,
    /// Takes only items that this tab of their channel lists.
    pub kind: Option<Tab>,
    /// Takes only items with this tag, ignoring case, width, and kana script. Posts and
    /// playlists have none, so it leaves them alone.
    pub tag: Option<String>,
}

impl LibraryQuery {
    /// Every kind of item in the first results of `text`.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            scope: SearchScope::new(text),
            filter: LibraryFilter::All,
            kind: None,
            tag: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum LibraryFilter {
    All,
    /// Items with a representative version, including one whose file is missing.
    Saved,
    MetadataOnly,
    /// Items that the person hid, which no other filter takes.
    Hidden,
}

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryResults {
    /// Items that match by title, channel name, tag or song line, by date.
    pub items: Vec<LibraryItem>,
    /// The first matching song line of each of `items` that only a line matched.
    pub lines: BTreeMap<ItemId, SungLine>,
    /// The channels of every item that matches when the scope names no channel.
    pub item_channels: BTreeSet<ChannelId>,
    /// Matches of the text under each filter, before the limit.
    pub counts: LibraryCounts,
    /// Posts that match by body, attachments or channel name, by date.
    pub posts: Vec<LibraryPost>,
    /// Total matching posts, before the limit.
    pub post_count: u32,
    /// The channels of every post that matches when the scope names no channel.
    pub post_channels: BTreeSet<ChannelId>,
    /// Followed playlists that match by name, publisher or entry, by name.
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
    pub hidden: u32,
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
    fn admits(self, media: MediaState, hidden: bool) -> bool {
        match self {
            Self::Hidden => hidden,
            _ if hidden => false,
            Self::All => true,
            Self::Saved => media != MediaState::MetadataOnly,
            Self::MetadataOnly => media == MediaState::MetadataOnly,
        }
    }
}

pub fn search(workspace: &Workspace, query: &LibraryQuery) -> index::Result<LibraryResults> {
    let channels = workspace.channels()?;
    let items = workspace.items()?;
    let posts_index = workspace.posts()?;
    let playlists_index = workspace.playlists()?;
    let work = workspace.user_work()?;
    let rooms = workspace.empty_rooms()?;
    let narrowed = query.tag.as_deref().map(fold);
    let scope = &query.scope;
    let folded = fold(&scope.text);
    let words = query_words(&folded);
    let video = scope.id();
    // Most words are in no tag, so working out the tags of each item could find nothing.
    let searchable = tags::searchable(&words, &work);
    let narrows = query.kind.is_some() || narrowed.is_some();
    let (setlists, facts);
    let tagging = if narrows || !searchable.is_empty() {
        setlists = workspace.setlists()?;
        facts = workspace.item_facts()?;
        Some(Tagging {
            airings: airings(workspace)?,
            listed: (channels.iter())
                .map(|(&id, entry)| (id, Listed::index(&entry.record)))
                .collect(),
            tags: Tags::new(&work, &setlists, workspace)?,
        })
    } else {
        facts = workspace.unmarked_facts()?;
        None
    };
    let mut song_lines = songs::matching(workspace, &words)?;
    let names: HashMap<ChannelId, String> = channels
        .iter()
        .map(|(&id, entry)| (id, fold(&entry.record.name)))
        .collect();
    let by_channel = youtube_channels(&channels);
    let by_video = youtube_items(&channels, &items);
    let mut counts = LibraryCounts::default();
    let mut item_channels = BTreeSet::new();
    let mut matches: BTreeMap<ChannelId, Vec<&ItemEntry>> = BTreeMap::new();
    let mut by_line = BTreeSet::new();
    for entry in items.values() {
        let Some(folded_name) = names.get(&entry.owner) else {
            continue;
        };
        let id = entry.record.id();
        if rooms.contains(&id) {
            continue;
        }
        let title = LazyCell::new(|| lower(&entry.record.title));
        let by_id = (entry.record.source()).is_some_and(|source| source.id == video);
        // The words that only a tag can still hold.
        let mut left = Vec::new();
        if !by_id && !words.is_empty() {
            let title = hiragana(&title);
            left.extend(
                (words.iter().copied())
                    .filter(|word| !title.contains(word) && !folded_name.contains(word)),
            );
        }
        let by_tag = !left.is_empty() && left.iter().all(|word| searchable.contains(word));
        if !left.is_empty() && !by_tag && !song_lines.contains_key(&id) {
            continue;
        }
        if let Some(tagging) = tagging.as_ref().filter(|_| by_tag || narrows) {
            let airing = tagging.airings.get(&id).copied();
            let kind =
                tagging.listed[&entry.owner].kind(&entry.record, airing, facts.marks(id).tab);
            if query.kind.is_some_and(|wanted| wanted != kind) {
                continue;
            }
            if by_tag || narrowed.is_some() {
                let tags = tagging.tags.of_lower(&entry.record, kind, &title);
                let wanted = |wanted: &String| tags.iter().any(|tag| fold(tag) == *wanted);
                if !narrowed.as_ref().is_none_or(wanted) {
                    continue;
                }
                if by_tag {
                    let tags: Vec<_> = tags.iter().flat_map(|tag| tags::searched(tag)).collect();
                    left.retain(|word| !tags.iter().any(|tag| tag.contains(word)));
                }
            }
        }
        if !left.is_empty() {
            if !song_lines.contains_key(&id) {
                continue;
            }
            by_line.insert(id);
        }
        let media = MediaState::of(entry);
        let hidden = (work.get(&id)).is_some_and(|work| work.hidden);
        if query.filter.admits(media, hidden) {
            item_channels.insert(entry.owner);
        }
        if !scope.holds(entry.owner) {
            continue;
        }
        let count = |filter: LibraryFilter| u32::from(filter.admits(media, hidden));
        counts.all += count(LibraryFilter::All);
        counts.saved += count(LibraryFilter::Saved);
        counts.metadata_only += count(LibraryFilter::MetadataOnly);
        counts.hidden += count(LibraryFilter::Hidden);
        if query.filter.admits(media, hidden) {
            matches.entry(entry.owner).or_default().push(entry);
        }
    }
    let mut found = interleave(scope, matches, &channels, &facts);
    found.truncate(scope.limit());
    let lines = (found.iter())
        .filter(|entry| by_line.contains(&entry.record.id()))
        .filter_map(|entry| {
            let id = entry.record.id();
            let line = song_lines.remove(&id)?.into_iter().next()?;
            Some((id, SungLine::new(entry, line)))
        })
        .collect();
    let found = (found.into_iter())
        .map(|entry| library_item(entry, &channels[&entry.owner].record, &facts))
        .collect();
    let found_posts = posts::search_posts(
        scope,
        &channels,
        &names,
        &by_channel,
        &by_video,
        &posts_index,
        &words,
    );
    let (found_playlists, playlist_count) = playlists::search_playlists(
        scope,
        &channels,
        &by_channel,
        &by_video,
        &playlists_index,
        &facts,
        &words,
    );
    Ok(LibraryResults {
        items: found,
        lines,
        item_channels,
        counts,
        posts: found_posts.posts,
        post_count: found_posts.count,
        post_channels: found_posts.channels,
        playlists: found_playlists,
        playlist_count,
    })
}

/// What tells the kind and the tags of each item.
struct Tagging<'a> {
    airings: HashMap<ItemId, Airing>,
    listed: HashMap<ChannelId, Listed<'a>>,
    tags: Tags<'a>,
}

/// The matches of every channel by date as `scope` sorts. Each channel keeps its own order, which its
/// listings settle where dates do not, and only channels interleave by time.
fn interleave<'a>(
    scope: &SearchScope,
    matches: BTreeMap<ChannelId, Vec<&'a ItemEntry>>,
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    facts: &ItemFacts,
) -> Vec<&'a ItemEntry> {
    let mut keyed = Vec::new();
    for (owner, mut entries) in matches {
        let channel = &channels[&owner].record;
        order::sort_newest_first(channel, &mut entries, |e| &e.record, &facts.dates);
        // A vague or missing date is no older than what the channel lists below it.
        let mut below = None;
        for (place, found) in entries.into_iter().enumerate().rev() {
            below = below.max(facts.at(&found.record));
            let place = match scope.sort {
                SearchSort::Oldest => (Reverse(place), 0),
                SearchSort::Newest => (Reverse(0), place),
            };
            keyed.push(((scope.by_date(below), owner, place), found));
        }
    }
    keyed.sort_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, found)| found).collect()
}

/// The first [`MAX_WORDS`] distinct words of a folded query.
pub(crate) fn query_words(folded: &str) -> Vec<&str> {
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
    let items = workspace.items_by_id(ids)?;
    let owners = items.values().map(|entry| entry.owner).collect();
    let channels = workspace.channels_by_id(&owners)?;
    // Finding each video in the Live tabs themselves is slow for thousands of items of a channel.
    let live: HashMap<_, HashSet<_>> = (channels.iter())
        .map(|(id, entry)| (id, live_videos(&entry.record).collect()))
        .collect();
    let facts = workspace.item_facts_of(ids)?;
    Ok(ids
        .iter()
        .filter_map(|id| {
            let entry = items.get(id)?;
            let channel = channels.get(&entry.owner)?;
            let live = &live[&entry.owner];
            let broadcast = is_broadcast_by(&entry.record, |video| live.contains(video));
            Some(listed_item(entry, &channel.record, broadcast, &facts))
        })
        .collect())
}

/// The broadcasts that the last tab listing showed as live, without hidden ones, sorted by channel name and title.
pub fn on_air(workspace: &Workspace) -> index::Result<Vec<LibraryItem>> {
    let hidden = workspace.hidden()?;
    let live: Vec<_> = (airings(workspace)?.into_iter())
        .filter_map(|(item, airing)| (airing == Airing::Live).then_some(item))
        .filter(|item| !hidden.contains(item))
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
    listed_item(entry, channel, is_broadcast(channel, &entry.record), facts)
}

fn listed_item(
    entry: &ItemEntry,
    channel: &Channel,
    broadcast: bool,
    facts: &ItemFacts,
) -> LibraryItem {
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
        broadcast,
        watched: facts.watched(&entry.record),
    }
}

/// NFKC, lowercase, then katakana as hiragana, so width, case, and kana script do not matter.
pub fn fold(text: &str) -> String {
    let lower = lower(text);
    match hiragana(&lower) {
        Cow::Owned(folded) => folded,
        Cow::Borrowed(_) => lower,
    }
}

/// The first part of [`fold`]: NFKC, then lowercase.
pub(crate) fn lower(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize(text)
        .chars()
        .flat_map(char::to_lowercase)
        .collect()
}

/// The rest of [`fold`]: katakana as hiragana.
pub(crate) fn hiragana(text: &str) -> Cow<'_, str> {
    let is_katakana = |c| matches!(c, '\u{30A1}'..='\u{30F6}' | '\u{30FD}'..='\u{30FE}');
    if !text.contains(is_katakana) {
        return text.into();
    }
    (text.chars())
        .map(|c| match c {
            _ if is_katakana(c) => char::from_u32(u32::from(c) - 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}
