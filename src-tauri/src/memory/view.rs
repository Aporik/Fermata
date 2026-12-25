//! What `기억` shows, each row with what a list needs of its item, so the page asks once.

use std::collections::{BTreeMap, HashMap};

use fermata_core::archive::{ChannelId, ItemEntry, ItemId, VersionId, order};
use fermata_core::import::Cancel;
use fermata_core::index::{
    ChannelMemory, MemorySearch, SongLine, StreamMemory, TermAppearance, Workspace, length,
};
use fermata_core::library::MediaState;
use fermata_core::memory::search::Meaning;
use fermata_core::memory::vectors::VectorStore;
use fermata_core::memory::{
    DistributionStream, MemoryMoment, MemorySourceKind, MomentKind, PeriodFilter, SearchFilter,
    SearchHit, TermCount, Today,
};
use fermata_core::music::stats;
use serde::Serialize;
use specta::Type;

use super::indexer::MemoryIndexProgress;
use super::sync::song_start;
use crate::language::embedder::{Embedder, EmbeddingModelState};
use crate::media::{Library, error, lock};

const HITS: usize = 50;
/// Hits read before a filter by moments drops some of them.
const UNFILTERED_HITS: usize = 500;
/// Seconds between a hit and a moment that it still belongs to.
const NEAR_MOMENT: f64 = 30.0;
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
    /// Keys of each item's songs that have a place, once each.
    songs: HashMap<ItemId, Vec<String>>,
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
        let songs = (entries.iter())
            .map(|(item, entry)| {
                let placed = songs(entry, lines.get(item).map_or(&[], Vec::as_slice));
                let mut keys: Vec<String> = placed.into_iter().map(|song| song.key).collect();
                keys.sort_unstable();
                keys.dedup();
                (*item, keys)
            })
            .collect();
        Ok(Self {
            songs,
            infos: (entries.iter())
                .map(|(item, entry)| (*item, info(entry, &dates, today)))
                .collect(),
            titles: (lines.into_values().flatten())
                .flat_map(|line| line.songs)
                .map(|song| (song.key, song.title))
                .collect(),
        })
    }

    fn info(&self, item: ItemId) -> Option<MemoryItemInfo> {
        self.infos.get(&item).cloned()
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
    embedding_model: EmbeddingModelState,
    mut indexing: MemoryIndexProgress,
) -> Result<ChannelMemoryOverview, String> {
    let workspace = lock(&library.workspace);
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
            .map(|song| (song.key.clone(), song))
            .collect();
        for (key, song) in sung {
            let option = songs.entry(key).or_insert(MemorySongOption {
                key: song.key,
                title: song.title,
                artist: song.artist,
                count: 0,
            });
            option.count += 1;
        }
    }
    let mut available_songs: Vec<_> = songs.into_values().collect();
    available_songs.sort_by(|a, b| {
        (b.count.cmp(&a.count)).then_with(|| (&a.title, &a.key).cmp(&(&b.title, &b.key)))
    });
    indexing.embedded = memory.embedded;
    Ok(ChannelMemoryOverview {
        memory,
        total_items,
        available_songs,
        available_months: (months.into_iter().rev())
            .map(|((year, month), count)| MemoryMonthOption { year, month, count })
            .collect(),
        embedding_model,
        indexing,
    })
}

pub(super) fn streams(
    library: &Library,
    channel: ChannelId,
    period: PeriodFilter,
    kind: Option<MomentKind>,
    today: Today,
) -> Result<Vec<MemoryStream>, String> {
    let workspace = lock(&library.workspace);
    let streams =
        (workspace.channel_memory_streams(channel, period, kind, today)).map_err(error)?;
    let mut items = Items::read(&workspace, streams.iter().map(|one| one.item), today)?;
    Ok((streams.into_iter())
        .filter_map(|stream| {
            Some(MemoryStream {
                info: items.info(stream.item)?,
                songs: items.songs.remove(&stream.item).unwrap_or_default(),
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
    let entries = workspace.items_by_id(&[item]).map_err(error)?;
    let Some(entry) = entries.get(&item) else {
        return Ok(None);
    };
    let items = Items::read(&workspace, [item], today)?;
    let memory = workspace.item_memory_detail(item).map_err(error)?;
    let lines = workspace.song_lines_by_id(&[item]).map_err(error)?;
    let source_kind = memory.as_ref().map(|memory| memory.source_kind);
    let (moments, mut terms) =
        memory.map_or_else(Default::default, |memory| (memory.moments, memory.terms));
    // A word said once stands out in nothing.
    terms.retain(|term| term.count >= 2);
    terms.truncate(DETAIL_TERMS);
    let mut detail = ItemMemoryDetail {
        item,
        info: info(
            entry,
            &workspace.item_facts_of(&[item]).map_err(error)?.dates,
            today,
        ),
        source_kind,
        overview: Vec::new(),
        topics: Vec::new(),
        segments: Vec::new(),
        moments: (moments.into_iter())
            .map(|moment| items.moment(moment))
            .collect(),
        songs: songs(entry, lines.get(&item).map_or(&[], Vec::as_slice)),
        terms,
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

fn songs(entry: &ItemEntry, lines: &[SongLine]) -> Vec<MemorySong> {
    let mut songs: Vec<_> = (lines.iter())
        .filter_map(|line| Some((song_start(&entry.record, line)?, line)))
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

pub(super) fn search(
    library: &Library,
    embedder: &Embedder,
    channel: ChannelId,
    query: &str,
    filter: &SearchFilter,
    kind: Option<MomentKind>,
    today: Today,
) -> Result<MemorySearchResults, String> {
    let limit = if kind.is_some() {
        UNFILTERED_HITS
    } else {
        HITS
    };
    let query = query.trim();
    let mut meant = (!query.is_empty())
        .then(|| meaning(library, embedder, channel, query))
        .flatten();
    let workspace = lock(&library.workspace);
    let lexical = || workspace.search_memory_lexical(channel, query, filter, today, limit);
    let by_meaning = meant.as_mut().and_then(|(vectors, embedded)| {
        let meaning = Meaning {
            vectors,
            query: embedded,
        };
        // Files that a save replaced meanwhile leave the words.
        (workspace.search_memory(channel, query, meaning, filter, today, limit)).ok()
    });
    let semantic = by_meaning.is_some();
    let mut found = by_meaning.map_or_else(lexical, Ok).map_err(error)?;
    if let Some(kind) = kind {
        near_moments(&workspace, channel, kind, filter, today, &mut found)?;
    }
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

/// The channel's vectors and the query's, or `None` when only words can search.
fn meaning(
    library: &Library,
    embedder: &Embedder,
    channel: ChannelId,
    query: &str,
) -> Option<(fermata_core::memory::vectors::ChannelVectors, Vec<f32>)> {
    if !embedder.is_ready() {
        return None;
    }
    let vectors = VectorStore::new(&library.memory_dir).open(channel).ok()??;
    if vectors.model() != embedder.model() {
        return None;
    }
    let query = embedder.embed_query(query, &Cancel::default()).ok()?;
    (query.len() == vectors.dim()).then_some((vectors, query))
}

/// Keeps the hits at a moment of `kind`, and the broadcasts that have one.
fn near_moments(
    workspace: &Workspace,
    channel: ChannelId,
    kind: MomentKind,
    filter: &SearchFilter,
    today: Today,
    found: &mut MemorySearch,
) -> Result<(), String> {
    let period = SearchFilter {
        period: filter.period,
        anchor: None,
    };
    let mut moments: HashMap<ItemId, Vec<f64>> = HashMap::new();
    for one in
        (workspace.channel_memory_moments(channel, Some(kind), &period, today)).map_err(error)?
    {
        moments.entry(one.item).or_default().push(one.moment.t_s);
    }
    found.hits.retain(|hit| {
        let near = hit.start_s - NEAR_MOMENT..=hit.end_s + NEAR_MOMENT;
        (moments.get(&hit.item)).is_some_and(|times| times.iter().any(|at| near.contains(at)))
    });
    found.hits.truncate(HITS);
    found
        .streams
        .retain(|stream| moments.contains_key(&stream.item));
    Ok(())
}

pub(super) fn moments(
    library: &Library,
    channel: ChannelId,
    kind: Option<MomentKind>,
    filter: &SearchFilter,
    today: Today,
) -> Result<Vec<ChannelMoment>, String> {
    let workspace = lock(&library.workspace);
    let found = (workspace.channel_memory_moments(channel, kind, filter, today)).map_err(error)?;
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
