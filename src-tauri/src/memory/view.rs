//! What `기억` shows, each row with what a list needs of its item, so the page asks once.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fermata_core::archive::{ChannelId, Item, ItemEntry, ItemId, VersionId, order};
use fermata_core::import::Cancel;
use fermata_core::index::{
    ChannelMemory, SongLine, StreamMemory, TermAppearance, Workspace, length,
};
use fermata_core::library::MediaState;
use fermata_core::memory::search::Meaning;
use fermata_core::memory::stamps::RemoteSong;
use fermata_core::memory::vectors::VectorStore;
use fermata_core::memory::{
    DistributionStream, MemoryLine, MemoryMoment, MemorySourceKind, PeriodFilter, ReadAloudMatch,
    SearchFilter, SearchHit, TermCount, Today,
};
use fermata_core::music::stats;
use serde::Serialize;
use specta::Type;

use super::backfill::{MemoryFetchProgress, uncached};
use super::indexer::{MemoryIndexProgress, MemoryIndexer, Tools};
use super::sync::{fetched_songs, singing, song_spans, song_start};
use crate::language::embedder::{Embedder, EmbeddingModelState};
use crate::media::{Library, error, lock};

const HITS: usize = 50;
const DETAIL_TERMS: usize = 20;

/// What a list shows of an item.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryItemInfo {
    pub title: String,
    /// The local day as `YYYY-MM-DD`.
    pub date: Option<String>,
    pub duration_seconds: Option<f64>,
    /// The representative's file is here to play.
    pub has_media: bool,
    pub representative_version: Option<VersionId>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMemoryOverview {
    #[serde(flatten)]
    pub memory: ChannelMemory,
    /// The channel's shown items, with or without memory.
    pub total_items: u32,
    /// Songs of the shown items with memory, those of the most items first.
    pub available_songs: Vec<MemorySongOption>,
    /// Months of the same items, the newest first.
    pub available_months: Vec<MemoryMonthOption>,
    pub embedding_model: EmbeddingModelState,
    pub indexing: MemoryIndexProgress,
    /// Shown YouTube items without a transcript or captions that nothing was fetched for yet.
    pub uncached_remote: u32,
    pub fetching: MemoryFetchProgress,
    /// A model that can read the talk after songs is here.
    pub song_talk_available: bool,
}

/// What an overview tells of the work around it.
pub(super) struct Work {
    pub embedding_model: EmbeddingModelState,
    pub indexing: MemoryIndexProgress,
    pub fetching: MemoryFetchProgress,
    pub song_talk_available: bool,
}

impl Work {
    pub fn of(indexer: &MemoryIndexer, tools: &Tools, channel: ChannelId) -> Self {
        Self {
            embedding_model: tools.embedder.status(),
            indexing: indexer.progress(channel),
            fetching: indexer.fetching(channel),
            song_talk_available: tools.talker.key().is_some(),
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Type)]
pub struct MemorySongOption {
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    /// Items with the song.
    pub count: u32,
}

#[derive(Debug, PartialEq, Serialize, Type)]
pub struct MemoryMonthOption {
    pub year: i32,
    pub month: u8,
    pub count: u32,
}

#[derive(Debug, Serialize, Type)]
pub struct MemoryStream {
    #[serde(flatten)]
    pub stream: StreamMemory,
    /// Keys of its songs, once each, as the overview's songs have them.
    pub songs: Vec<String>,
    #[serde(flatten)]
    pub info: MemoryItemInfo,
}

/// Times are on the item's clock, which is the broadcast's for a live recording. A page that
/// plays a version finds its seconds through the version's map.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ItemMemoryDetail {
    pub item: ItemId,
    #[serde(flatten)]
    pub info: MemoryItemInfo,
    /// Null for an item without memory.
    pub source_kind: Option<MemorySourceKind>,
    /// The saved summary, empty without one or while the Archive is away.
    pub overview: Vec<String>,
    pub topics: Vec<MemoryTopic>,
    /// In time order.
    pub segments: Vec<MemorySegment>,
    pub moments: Vec<MemoryDetailMoment>,
    pub songs: Vec<MemorySong>,
    /// The most frequent first.
    pub terms: Vec<TermCount>,
    /// Chat that was read aloud, in the order of the lines.
    pub read_aloud: Vec<ReadAloudMatch>,
}

#[derive(Debug, Serialize, Type)]
pub struct MemoryTopic {
    pub label: String,
    /// IDs of [`MemorySegment`]s.
    pub segments: Vec<u32>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemorySegment {
    pub id: u32,
    pub start_s: f64,
    pub end_s: f64,
    pub heading: String,
    pub sentences: Vec<MemorySentence>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemorySentence {
    pub text: String,
    /// Where the talk it sums up starts.
    pub start_s: f64,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDetailMoment {
    #[serde(flatten)]
    pub moment: MemoryMoment,
    pub song_title: Option<String>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemorySong {
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    pub start_s: f64,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryContextLine {
    /// Its index among all lines of the item, as [`ReadAloudMatch`] has them.
    pub idx: u32,
    #[serde(flatten)]
    pub line: MemoryLine,
}

/// What was said and sung around a time.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryContext {
    pub lines: Vec<MemoryContextLine>,
    /// In time order. One that is sung as the lines begin starts before them.
    pub songs: Vec<MemorySong>,
    /// Chat that the lines read aloud.
    pub read_aloud: Vec<ReadAloudMatch>,
}

impl From<RemoteSong> for MemorySong {
    fn from(song: RemoteSong) -> Self {
        Self {
            key: song.key,
            title: song.title,
            artist: song.artist,
            start_s: song.start_s,
        }
    }
}

#[derive(Debug, Serialize, Type)]
pub struct MemorySearchResults {
    /// The best first.
    pub hits: Vec<MemoryHit>,
    /// The broadcasts that match most.
    pub streams: Vec<MemoryDistribution>,
    /// The search went by meaning too, not by words alone.
    pub semantic: bool,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryHit {
    #[serde(flatten)]
    pub hit: SearchHit,
    #[serde(flatten)]
    pub info: MemoryItemInfo,
    /// The song that the line follows, else the one it leads to.
    pub song_title: Option<String>,
}

#[derive(Debug, Serialize, Type)]
pub struct MemoryDistribution {
    #[serde(flatten)]
    pub stream: DistributionStream,
    #[serde(flatten)]
    pub info: MemoryItemInfo,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMoment {
    pub item: ItemId,
    #[serde(flatten)]
    pub info: MemoryItemInfo,
    #[serde(flatten)]
    pub moment: MemoryDetailMoment,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTermAppearance {
    #[serde(flatten)]
    pub appearance: TermAppearance,
    #[serde(flatten)]
    pub info: MemoryItemInfo,
    pub song_title: Option<String>,
}

/// What rows of some items need of them.
struct Items {
    infos: HashMap<ItemId, MemoryItemInfo>,
    /// Song titles by their keys.
    titles: HashMap<String, String>,
    /// Each item's songs that have a place, in time order.
    songs: HashMap<ItemId, Vec<MemorySong>>,
}

impl Items {
    fn read(
        workspace: &Workspace,
        items: impl IntoIterator<Item = ItemId>,
        today: Today,
    ) -> Result<Self, String> {
        let mut ids: Vec<ItemId> = items.into_iter().collect();
        ids.sort_unstable();
        ids.dedup();
        let entries = workspace.items_by_id(&ids).map_err(error)?;
        let dates = workspace.item_facts_of(&ids).map_err(error)?.dates;
        let lines = workspace.song_lines_by_id(&ids).map_err(error)?;
        let songs = placed_songs(workspace, &entries, &lines)?;
        let placed: Vec<_> = (songs.values().flatten())
            .map(|song| (song.key.clone(), song.title.clone()))
            .collect();
        Ok(Self {
            songs,
            infos: (entries.iter())
                .map(|(item, entry)| (*item, info(entry, &dates, today)))
                .collect(),
            titles: (lines.into_values().flatten())
                .flat_map(|line| line.songs)
                .map(|song| (song.key, song.title))
                .chain(placed)
                .collect(),
        })
    }

    fn info(&self, item: ItemId) -> Option<MemoryItemInfo> {
        self.infos.get(&item).cloned()
    }

    /// Keys of the item's songs, once each.
    fn song_keys(&self, item: ItemId) -> Vec<String> {
        let songs = self.songs.get(&item).into_iter().flatten();
        let keys: BTreeSet<&String> = songs.map(|song| &song.key).collect();
        keys.into_iter().cloned().collect()
    }

    /// The title of the first of `keys` that is a song.
    fn title<'a>(&self, keys: impl IntoIterator<Item = &'a Option<String>>) -> Option<String> {
        let mut known = (keys.into_iter().flatten()).filter_map(|key| self.titles.get(key));
        known.next().cloned()
    }

    fn moment(&self, moment: MemoryMoment) -> MemoryDetailMoment {
        MemoryDetailMoment {
            song_title: self.title([&moment.song_key]),
            moment,
        }
    }
}

fn info(entry: &ItemEntry, dates: &order::Dates, today: Today) -> MemoryItemInfo {
    let record = &entry.record;
    let day = stats::day(dates.of(record).as_ref(), today.offset);
    MemoryItemInfo {
        title: record.title.clone(),
        date: day.map(|day| day.to_string()),
        duration_seconds: length(record),
        has_media: MediaState::of(entry) == MediaState::Saved,
        representative_version: record.representative().map(|version| version.id),
    }
}

fn count(items: usize) -> u32 {
    u32::try_from(items).unwrap_or(u32::MAX)
}

pub(super) fn overview(
    library: &Library,
    channel: ChannelId,
    today: Today,
    work: Work,
) -> Result<ChannelMemoryOverview, String> {
    let (workspace, uncached_remote) = {
        let archive = lock(&library.archive);
        let workspace = lock(&library.workspace);
        let uncached = uncached(&archive, &workspace, channel)?;
        (workspace, count(uncached.len()))
    };
    let memory = workspace.channel_memory_overview(channel).map_err(error)?;
    let hidden = workspace.hidden().map_err(error)?;
    let mut items = workspace.items_of(channel).map_err(error)?;
    items.retain(|item, _| !hidden.contains(item));
    let total_items = count(items.len());
    let kept = workspace.memory_stamps(channel).map_err(error)?;
    items.retain(|item, _| kept.contains_key(item));
    let ids: Vec<ItemId> = items.keys().copied().collect();
    let dates = workspace.item_facts_of(&ids).map_err(error)?.dates;
    let mut lines = workspace.song_lines_by_id(&ids).map_err(error)?;
    let mut fetched = fetched_songs(&workspace, &items, &lines)?;
    let mut months: BTreeMap<(i32, u8), u32> = BTreeMap::new();
    let mut songs: HashMap<String, MemorySongOption> = HashMap::new();
    for (item, entry) in &items {
        let record = &entry.record;
        if let Some(day) = stats::day(dates.of(record).as_ref(), today.offset) {
            let month = (day.year().into(), day.month().unsigned_abs());
            *months.entry(month).or_default() += 1;
        }
        // A song without a place is in no search.
        let sung: HashMap<String, _> = (lines.remove(item).unwrap_or_default().into_iter())
            .filter(|line| song_start(record, line).is_some())
            .flat_map(|line| line.songs)
            .map(|song| (song.key, (song.title, song.artist)))
            .chain(
                (fetched.remove(item).into_iter().flatten())
                    .map(|song| (song.key, (song.title, song.artist))),
            )
            .collect();
        for (key, (title, artist)) in sung {
            let option = songs.entry(key.clone()).or_insert(MemorySongOption {
                key,
                title,
                artist,
                count: 0,
            });
            option.count += 1;
        }
    }
    let mut available_songs: Vec<_> = songs.into_values().collect();
    available_songs.sort_by(|a, b| {
        (b.count.cmp(&a.count)).then_with(|| (&a.title, &a.key).cmp(&(&b.title, &b.key)))
    });
    let indexing = MemoryIndexProgress {
        embedded: memory.embedded,
        ..work.indexing
    };
    Ok(ChannelMemoryOverview {
        memory,
        total_items,
        available_songs,
        available_months: (months.into_iter().rev())
            .map(|((year, month), count)| MemoryMonthOption { year, month, count })
            .collect(),
        embedding_model: work.embedding_model,
        indexing,
        uncached_remote,
        fetching: work.fetching,
        song_talk_available: work.song_talk_available,
    })
}

pub(super) fn streams(
    library: &Library,
    channel: ChannelId,
    period: PeriodFilter,
    today: Today,
) -> Result<Vec<MemoryStream>, String> {
    let workspace = lock(&library.workspace);
    let streams = (workspace.channel_memory_streams(channel, period, today)).map_err(error)?;
    let items = Items::read(&workspace, streams.iter().map(|one| one.item), today)?;
    Ok((streams.into_iter())
        .filter_map(|stream| {
            Some(MemoryStream {
                info: items.info(stream.item)?,
                songs: items.song_keys(stream.item),
                stream,
            })
        })
        .collect())
}

pub(super) fn detail(
    library: &Library,
    item: ItemId,
    today: Today,
) -> Result<Option<ItemMemoryDetail>, String> {
    // A summary that cannot be read, as while the Archive is away, leaves the rest to show.
    let reading = (lock(&library.archive).read_summary(item, &[]))
        .ok()
        .flatten();
    let workspace = lock(&library.workspace);
    let mut items = Items::read(&workspace, [item], today)?;
    let Some(info) = items.info(item) else {
        return Ok(None);
    };
    let memory = workspace.item_memory_detail(item).map_err(error)?;
    let source_kind = memory.as_ref().map(|memory| memory.source_kind);
    let (moments, mut terms, read_aloud) = memory.map_or_else(Default::default, |memory| {
        (memory.moments, memory.terms, memory.read_aloud)
    });
    // A word said once stands out in nothing.
    terms.retain(|term| term.count >= 2);
    terms.truncate(DETAIL_TERMS);
    let mut detail = ItemMemoryDetail {
        item,
        info,
        source_kind,
        overview: Vec::new(),
        topics: Vec::new(),
        segments: Vec::new(),
        moments: (moments.into_iter())
            .map(|moment| items.moment(moment))
            .collect(),
        songs: items.songs.remove(&item).unwrap_or_default(),
        terms,
        read_aloud,
    };
    if let Some(reading) = reading {
        let record = reading.record;
        detail.overview = record.overview;
        detail.topics = (record.topics.into_iter())
            .map(|topic| MemoryTopic {
                label: topic.label,
                segments: topic.segments.into_iter().map(count).collect(),
            })
            .collect();
        detail.segments = (record.segments.into_iter())
            .map(|segment| MemorySegment {
                id: count(segment.id),
                start_s: segment.start,
                end_s: segment.end,
                heading: segment.heading,
                sentences: (segment.sentences.into_iter())
                    .map(|sentence| MemorySentence {
                        text: sentence.text,
                        start_s: sentence.evidence.start,
                    })
                    .collect(),
            })
            .collect();
        (detail.segments).sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    }
    Ok(Some(detail))
}

pub(super) fn context(
    library: &Library,
    item: ItemId,
    center_s: f64,
    window_s: f64,
) -> Result<MemoryContext, String> {
    let workspace = lock(&library.workspace);
    let said = (workspace.item_memory_context(item, center_s, window_s)).map_err(error)?;
    let read_aloud =
        (workspace.item_memory_context_read_aloud(item, center_s, window_s)).map_err(error)?;
    let entries = workspace.items_by_id(&[item]).map_err(error)?;
    let near =
        |start_s: f64, end_s: f64| end_s >= center_s - window_s && start_s <= center_s + window_s;
    let mut sung = Vec::new();
    if let Some(entry) = entries.get(&item) {
        let record = &entry.record;
        let lines = workspace.song_lines_by_id(&[item]).map_err(error)?;
        let fetched = fetched_songs(&workspace, &entries, &lines)?;
        let lines = lines.get(&item).map_or(&[][..], Vec::as_slice);
        let mut spans = song_spans(record, lines, &singing(&workspace, record)?);
        spans.retain(|span| near(span.start_s, span.end_s));
        sung = songs(record, lines);
        sung.retain(|song| {
            let same = |at: f64| at.total_cmp(&song.start_s).is_eq();
            (spans.iter()).any(|span| span.song_key == song.key && same(span.start_s))
        });
        let fetched = fetched.into_values().flatten();
        sung.extend((fetched.filter(|song| near(song.start_s, song.end_s))).map(MemorySong::from));
    }
    Ok(MemoryContext {
        lines: (said.into_iter())
            .map(|(idx, line)| MemoryContextLine { idx, line })
            .collect(),
        songs: sung,
        read_aloud,
    })
}

fn songs(record: &Item, lines: &[SongLine]) -> Vec<MemorySong> {
    let mut songs: Vec<_> = (lines.iter())
        .filter_map(|line| Some((song_start(record, line)?, line)))
        .flat_map(|(start_s, line)| {
            line.distinct().map(move |song| MemorySong {
                key: song.key.clone(),
                title: song.title.clone(),
                artist: song.artist.clone(),
                start_s,
            })
        })
        .collect();
    songs.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    songs
}

/// Each item's songs that have a place, listed or fetched, in time order.
fn placed_songs(
    workspace: &Workspace,
    entries: &BTreeMap<ItemId, ItemEntry>,
    lines: &BTreeMap<ItemId, Vec<SongLine>>,
) -> Result<HashMap<ItemId, Vec<MemorySong>>, String> {
    let mut fetched = fetched_songs(workspace, entries, lines)?;
    Ok((entries.iter())
        .map(|(item, entry)| {
            let songs = match fetched.remove(item) {
                Some(fetched) => fetched.into_iter().map(Into::into).collect(),
                None => {
                    let lines = lines.get(item).map_or(&[][..], Vec::as_slice);
                    songs(&entry.record, lines)
                }
            };
            (*item, songs)
        })
        .collect())
}

pub(super) fn songs_of(workspace: &Workspace, item: ItemId) -> Result<Vec<MemorySong>, String> {
    let entries = workspace.items_by_id(&[item]).map_err(error)?;
    let lines = workspace.song_lines_by_id(&[item]).map_err(error)?;
    let songs = placed_songs(workspace, &entries, &lines)?.remove(&item);
    Ok(songs.unwrap_or_default())
}

pub(super) fn search(
    library: &Library,
    embedder: &Embedder,
    channel: ChannelId,
    query: &str,
    filter: &SearchFilter,
    today: Today,
) -> Result<MemorySearchResults, String> {
    let turn = embedder.next_search();
    let query = query.trim();
    let mut meant = (!query.is_empty())
        .then(|| meaning(library, embedder, channel, query, &turn))
        .flatten();
    let workspace = lock(&library.workspace);
    let lexical = || workspace.search_memory_lexical(channel, query, filter, today, HITS);
    let by_meaning = meant.as_mut().and_then(|(vectors, embedded)| {
        let meaning = Meaning {
            vectors,
            query: embedded,
        };
        // Files that a save replaced meanwhile leave the words.
        (workspace.search_memory(channel, query, meaning, filter, today, HITS)).ok()
    });
    let semantic = by_meaning.is_some();
    let found = by_meaning.map_or_else(lexical, Ok).map_err(error)?;
    let ids = (found.hits.iter().map(|hit| hit.item))
        .chain(found.streams.iter().map(|stream| stream.item));
    let items = Items::read(&workspace, ids, today)?;
    Ok(MemorySearchResults {
        hits: (found.hits.into_iter())
            .filter_map(|hit| {
                Some(MemoryHit {
                    info: items.info(hit.item)?,
                    song_title: items.title([&hit.line.after_song, &hit.line.before_song]),
                    hit,
                })
            })
            .collect(),
        streams: (found.streams.into_iter())
            .filter_map(|stream| {
                Some(MemoryDistribution {
                    info: items.info(stream.item)?,
                    stream,
                })
            })
            .collect(),
        semantic,
    })
}

/// The channel's vectors and the query's, or `None` when only words can search, as while the model
/// is busy.
fn meaning(
    library: &Library,
    embedder: &Embedder,
    channel: ChannelId,
    query: &str,
    turn: &Cancel,
) -> Option<(fermata_core::memory::vectors::ChannelVectors, Vec<f32>)> {
    if !embedder.is_ready() {
        return None;
    }
    let vectors = VectorStore::new(&library.memory_dir).open(channel).ok()??;
    if vectors.model() != embedder.model() {
        return None;
    }
    let query = embedder.embed_query(query, turn).ok()?;
    (query.len() == vectors.dim()).then_some((vectors, query))
}

pub(super) fn moments(
    library: &Library,
    channel: ChannelId,
    filter: &SearchFilter,
    today: Today,
) -> Result<Vec<ChannelMoment>, String> {
    let workspace = lock(&library.workspace);
    let found = (workspace.channel_memory_moments(channel, filter, today)).map_err(error)?;
    let items = Items::read(&workspace, found.iter().map(|one| one.item), today)?;
    Ok((found.into_iter())
        .filter_map(|one| {
            Some(ChannelMoment {
                item: one.item,
                info: items.info(one.item)?,
                moment: items.moment(one.moment),
            })
        })
        .collect())
}

pub(super) fn appearances(
    library: &Library,
    channel: ChannelId,
    term: &str,
    filter: &SearchFilter,
    today: Today,
) -> Result<Vec<MemoryTermAppearance>, String> {
    let workspace = lock(&library.workspace);
    let found =
        (workspace.channel_memory_term_appearances(channel, term, filter, today)).map_err(error)?;
    let items = Items::read(&workspace, found.iter().map(|one| one.item), today)?;
    Ok((found.into_iter())
        .filter_map(|appearance| {
            let line = &appearance.line;
            Some(MemoryTermAppearance {
                info: items.info(appearance.item)?,
                song_title: items.title([&line.after_song, &line.before_song]),
                appearance,
            })
        })
        .collect())
}
