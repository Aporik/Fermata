//! Lists what a channel's broadcasts hold: words, moments, and the lines around a moment.

use std::collections::HashMap;

use rusqlite::{Row, params};
use serde::Serialize;

use super::super::{Result, Workspace};
use super::{LINE, MOMENT, READ_ALOUD, id, kind, line, moment, read_aloud};
use crate::archive::{ChannelId, ItemId, Published, order};
use crate::memory::{
    MemoryLine, MemoryMoment, MemorySourceKind, MomentKind, PeriodFilter, ReadAloudMatch,
    SearchFilter, SongRelation, TermCount, Today,
};
use crate::music::stats;

/// Words that an overview and a broadcast name.
const CHANNEL_TERMS: usize = 30;
const STREAM_TERMS: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelMemory {
    pub indexed: u32,
    /// How many of them have vectors.
    pub embedded: u32,
    pub sources: SourceCounts,
    /// Chat questions that were read aloud.
    pub qa_count: u32,
    pub song_talk_count: u32,
    /// Words of the most broadcasts first.
    pub terms: Vec<ChannelTerm>,
}

/// How many items were built from each kind of source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SourceCounts {
    pub transcript: u32,
    /// The publisher's captions or automatic ones, from the Archive.
    pub caption: u32,
    pub remote_caption: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelTerm {
    pub term: String,
    pub streams: u32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct StreamMemory {
    pub item: ItemId,
    /// Words said often here and in few other broadcasts of the channel.
    pub terms: Vec<TermCount>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ItemMemory {
    pub source_kind: MemorySourceKind,
    pub embedded_model: Option<String>,
    /// In time order.
    pub moments: Vec<MemoryMoment>,
    /// The most frequent first.
    pub terms: Vec<TermCount>,
    /// In the order of the lines.
    pub read_aloud: Vec<ReadAloudMatch>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct StreamMoment {
    pub item: ItemId,
    pub moment: MemoryMoment,
}

impl Workspace {
    pub fn channel_memory_overview(&self, channel: ChannelId) -> Result<ChannelMemory> {
        let items = self.shown_memory(channel, None)?;
        let asked = serde_json::to_string(&items)?;
        let (embedded, sources) = self
            .db
            .prepare_cached(
                "SELECT count(embedded_model),
                    count(*) FILTER (WHERE source_kind = 'transcript'),
                    count(*) FILTER (WHERE source_kind IN ('publisher_caption', 'auto_caption')),
                    count(*) FILTER (WHERE source_kind = 'remote_caption')
                 FROM memory_items WHERE item IN (SELECT value FROM json_each(?1))",
            )?
            .query_row([&asked], |row| {
                let sources = SourceCounts {
                    transcript: row.get(1)?,
                    caption: row.get(2)?,
                    remote_caption: row.get(3)?,
                };
                Ok((row.get(0)?, sources))
            })?;
        let mut moments = self.db.prepare_cached(
            "SELECT count(*) FROM memory_moments
             WHERE kind = ?2 AND item IN (SELECT value FROM json_each(?1))",
        )?;
        let mut moments =
            |kind: MomentKind| moments.query_row([&asked, kind.key()], |row| row.get(0));
        let (qa_count, song_talk_count) =
            (moments(MomentKind::Qa)?, moments(MomentKind::SongTalk)?);
        // A word of one broadcast recurs in the channel only when there is no other broadcast.
        let terms = self
            .db
            .prepare_cached(
                "SELECT term, count(*) AS streams, sum(count) AS said FROM memory_terms
                 WHERE item IN (SELECT value FROM json_each(?1))
                 GROUP BY term HAVING streams >= ?2 AND said >= 2
                 ORDER BY streams DESC, said DESC, term LIMIT ?3",
            )?
            .query_map(
                params![asked, items.len().min(2) as i64, CHANNEL_TERMS as i64],
                |row| {
                    Ok(ChannelTerm {
                        term: row.get(0)?,
                        streams: row.get(1)?,
                        count: row.get(2)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ChannelMemory {
            indexed: u32::try_from(items.len()).unwrap_or(u32::MAX),
            embedded,
            sources,
            qa_count,
            song_talk_count,
            terms,
        })
    }

    /// The channel's broadcasts of `period` that have memory, newest first.
    pub fn channel_memory_streams(
        &self,
        channel: ChannelId,
        period: PeriodFilter,
        today: Today,
    ) -> Result<Vec<StreamMemory>> {
        let filter = SearchFilter {
            period,
            ..SearchFilter::default()
        };
        let items = self.memory_scope(channel, &filter, today)?;
        let asked = serde_json::to_string(&items)?;
        let mut terms = self.standout_terms(channel, &asked)?;
        Ok((items.into_iter())
            .map(|item| StreamMemory {
                item,
                terms: terms.remove(&item).unwrap_or_default(),
            })
            .collect())
    }

    pub fn item_memory_detail(&self, item: ItemId) -> Result<Option<ItemMemory>> {
        let id = item.to_string();
        let mut statement = self.db.prepare_cached(
            "SELECT source_kind, embedded_model FROM memory_items WHERE item = ?1",
        )?;
        let mut rows = statement.query([&id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let moments = self
            .db
            .prepare_cached(&format!(
                "SELECT {MOMENT} FROM memory_moments m WHERE m.item = ?1 ORDER BY m.t_s, m.idx"
            ))?
            .query_and_then([&id], |row| moment(row, 0))?
            .collect::<Result<_>>()?;
        let terms = self
            .db
            .prepare_cached(
                "SELECT term, count, first_s FROM memory_terms WHERE item = ?1
                 ORDER BY count DESC, first_s, term",
            )?
            .query_map([&id], |row| term(row, 0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(ItemMemory {
            source_kind: kind(row, 0)?,
            embedded_model: row.get(1)?,
            moments,
            terms,
            read_aloud: self.read_aloud_of(item)?,
        }))
    }

    /// The item's lines, lyrics included, that reach within `window_s` seconds of `center_s`, each
    /// after its index among all lines.
    pub fn item_memory_context(
        &self,
        item: ItemId,
        center_s: f64,
        window_s: f64,
    ) -> Result<Vec<(u32, MemoryLine)>> {
        self.db
            .prepare_cached(&format!(
                "SELECT l.idx, {LINE} FROM memory_lines l
                 WHERE l.item = ?1 AND l.end_s >= ?2 AND l.start_s <= ?3 ORDER BY l.idx"
            ))?
            .query_and_then(
                params![item.to_string(), center_s - window_s, center_s + window_s],
                |row| Ok((row.get(0)?, line(row, 1)?)),
            )?
            .collect()
    }

    /// The item's read chat, in the order of the lines.
    pub(super) fn read_aloud_of(&self, item: ItemId) -> Result<Vec<ReadAloudMatch>> {
        Ok(self
            .db
            .prepare_cached(&format!(
                "SELECT {READ_ALOUD} FROM memory_read_aloud r WHERE r.item = ?1 ORDER BY r.idx"
            ))?
            .query_map([item.to_string()], read_aloud)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The chat that the lines of [`Self::item_memory_context`] read.
    pub fn item_memory_context_read_aloud(
        &self,
        item: ItemId,
        center_s: f64,
        window_s: f64,
    ) -> Result<Vec<ReadAloudMatch>> {
        Ok(self
            .db
            .prepare_cached(&format!(
                "SELECT {READ_ALOUD} FROM memory_read_aloud r WHERE r.item = ?1 AND EXISTS (
                     SELECT 1 FROM memory_lines l
                     WHERE l.item = r.item AND l.idx BETWEEN r.line_idx AND r.end_line_idx
                        AND l.end_s >= ?2 AND l.start_s <= ?3
                 ) ORDER BY r.idx"
            ))?
            .query_map(
                params![item.to_string(), center_s - window_s, center_s + window_s],
                read_aloud,
            )?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The channel's moments that `filter` allows, of the newest broadcast first and then in time
    /// order.
    pub fn channel_memory_moments(
        &self,
        channel: ChannelId,
        filter: &SearchFilter,
        today: Today,
    ) -> Result<Vec<StreamMoment>> {
        let items = self.memory_scope(channel, filter, today)?;
        let (near, song) = near_song(filter, "l.start_s <= m.t_s AND l.end_s >= m.t_s", "m");
        let mut found = self
            .db
            .prepare_cached(&format!(
                "SELECT m.item, {MOMENT} FROM memory_moments m
                 WHERE m.item IN (SELECT value FROM json_each(?1)) AND (?3 IS NULL OR m.kind = ?3)
                    AND (?4 OR {near})
                 ORDER BY m.t_s, m.idx"
            ))?
            .query_and_then(
                params![
                    serde_json::to_string(&items)?,
                    song,
                    filter.moment.map(MomentKind::key),
                    !narrows(filter),
                ],
                |row| {
                    Ok(StreamMoment {
                        item: id(row, 0)?,
                        moment: moment(row, 1)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>>>()?;
        let places = places(&items);
        found.sort_by_key(|one| places[&one.item]);
        Ok(found)
    }

    /// The channel's items with memory that the person did not hide, or only those with `song`.
    pub(super) fn shown_memory(
        &self,
        channel: ChannelId,
        song: Option<&str>,
    ) -> Result<Vec<ItemId>> {
        let items: Vec<ItemId> = self
            .db
            .prepare_cached(
                "SELECT item FROM memory_items WHERE channel = ?1 AND (?2 IS NULL
                    OR EXISTS (SELECT 1 FROM json_each(memory_items.songs) WHERE value = ?2))",
            )?
            .query_and_then(params![channel.to_string(), song], |row| id(row, 0))?
            .collect::<Result<_>>()?;
        let hidden = self.hidden_of(&items)?;
        Ok((items.into_iter())
            .filter(|item| !hidden.contains(item))
            .collect())
    }

    /// The shown items in the period of `filter` and with its song, newest first.
    pub(super) fn memory_scope(
        &self,
        channel: ChannelId,
        filter: &SearchFilter,
        today: Today,
    ) -> Result<Vec<ItemId>> {
        let song = (filter.anchor.as_ref()).map(|anchor| anchor.song_key.as_str());
        self.newest_first(self.shown_memory(channel, song)?, |date| {
            (filter.period).holds(stats::day(date, today.offset), today)
        })
    }

    /// Those of `items` whose date `keeps` allows. Undated ones come last.
    pub(super) fn newest_first(
        &self,
        items: Vec<ItemId>,
        keeps: impl Fn(Option<&Published>) -> bool,
    ) -> Result<Vec<ItemId>> {
        let dates = self.dates_of(&items)?;
        let mut dated: Vec<_> = (self.items_by_id(&items)?.into_iter())
            .map(|(item, entry)| (item, dates.of(&entry.record)))
            .filter(|(_, date)| keeps(date.as_ref()))
            .map(|(item, date)| (date.as_ref().and_then(order::earliest), item))
            .collect();
        dated.sort_by(|a, b| b.cmp(a));
        Ok(dated.into_iter().map(|(_, item)| item).collect())
    }

    /// The words that set each item of the JSON list `asked` apart from the rest of the channel.
    fn standout_terms(
        &self,
        channel: ChannelId,
        asked: &str,
    ) -> Result<HashMap<ItemId, Vec<TermCount>>> {
        let mut statement = self.db.prepare_cached(
            "WITH spread AS (
                 SELECT term, count(*) AS streams FROM memory_terms
                 WHERE item IN (SELECT item FROM memory_items WHERE channel = ?1) GROUP BY term
             ), ranked AS (
                 SELECT item, term, count, first_s, row_number() OVER (
                     PARTITION BY item ORDER BY count * 1.0 / streams DESC, count DESC, first_s, term
                 ) AS place
                 FROM memory_terms JOIN spread USING (term)
                 WHERE count >= 2 AND item IN (SELECT value FROM json_each(?2))
             )
             SELECT item, term, count, first_s FROM ranked WHERE place <= ?3 ORDER BY item, place",
        )?;
        let mut rows = statement.query(params![channel.to_string(), asked, STREAM_TERMS as i64])?;
        let mut found: HashMap<_, Vec<_>> = HashMap::new();
        while let Some(row) = rows.next()? {
            (found.entry(id(row, 0)?).or_default()).push(term(row, 1)?);
        }
        Ok(found)
    }
}

fn term(row: &Row, from: usize) -> rusqlite::Result<TermCount> {
    Ok(TermCount {
        term: row.get(from)?,
        count: row.get(from + 1)?,
        first_s: row.get(from + 2)?,
    })
}

pub(super) fn places(items: &[ItemId]) -> HashMap<ItemId, usize> {
    items.iter().copied().zip(0..).collect()
}

/// Whether `filter` leaves out rows of a broadcast with the song.
pub(super) fn narrows(filter: &SearchFilter) -> bool {
    (filter.anchor.as_ref()).is_some_and(|anchor| anchor.relation != SongRelation::SameStream)
}

/// The SQL condition that a line of the row `of` at `place` is next to the filter's song, and the
/// song to bind at `?2`.
pub(super) fn near_song<'a>(
    filter: &'a SearchFilter,
    place: &str,
    of: &str,
) -> (String, Option<&'a str>) {
    let anchor = filter.anchor.as_ref();
    let side = match anchor.map(|anchor| anchor.relation) {
        None | Some(SongRelation::SameStream) => "(l.after_song = ?2 OR l.before_song = ?2)",
        Some(SongRelation::AfterSong) => "l.after_song = ?2",
        Some(SongRelation::BeforeSong) => "l.before_song = ?2",
    };
    let near = format!(
        "(?2 IS NOT NULL AND EXISTS (
             SELECT 1 FROM memory_lines l WHERE l.item = {of}.item AND {place} AND {side}
         ))"
    );
    (near, anchor.map(|anchor| anchor.song_key.as_str()))
}
