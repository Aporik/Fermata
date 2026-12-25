//! What each channel said, built from its items' transcripts and captions by [`crate::memory`].
//! Disposable: an item whose stamp differs is built again. Hidden items stay out of every list.
//!
//! `memory_lines_fts` indexes talk as `transcript_grams` does, with a line's Korean translation
//! after it. Lyrics are kept for reading around a moment and never searched.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Display;

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::transcripts::{grams, grams_query};
use super::{Catalog, Error, Result, Transaction, Workspace};
use crate::archive::{ChannelId, ItemId, order};
use crate::library::{fold, query_words};
use crate::memory::chunk::Talk;
use crate::memory::l0::StreamDigest;
use crate::memory::search::{Candidate, Match, Meaning, rank};
use crate::memory::{
    DistributionStream, MemoryLine, MemoryMoment, MemorySourceKind, MemoryStamp, MomentKind,
    PeriodFilter, SearchFilter, SearchHit, SongRelation, SongSpan, TermCount, Today,
};
use crate::music::stats;

/// Added by schema 35.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS memory_items (
        item TEXT PRIMARY KEY,
        channel TEXT NOT NULL,
        stamp TEXT NOT NULL,
        source_kind TEXT NOT NULL,
        embedded_model TEXT,
        line_count INTEGER NOT NULL,
        chunk_count INTEGER NOT NULL,
        indexed_at TEXT NOT NULL,
        songs TEXT NOT NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS memory_items_by_channel ON memory_items (channel);
    CREATE TABLE IF NOT EXISTS memory_lines (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        idx INTEGER NOT NULL,
        chunk_idx INTEGER NOT NULL,
        start_s REAL NOT NULL,
        end_s REAL NOT NULL,
        is_lyric INTEGER NOT NULL,
        after_song TEXT,
        before_song TEXT,
        text TEXT NOT NULL,
        folded TEXT NOT NULL,
        text_ko TEXT,
        PRIMARY KEY (item, idx)
    ) STRICT;
    CREATE VIRTUAL TABLE IF NOT EXISTS memory_lines_fts USING fts5(
        grams,
        content = '',
        contentless_delete = 1,
        tokenize = 'unicode61 remove_diacritics 0 categories ''L* N* M* So Co''',
        prefix = '1'
    );
    CREATE TABLE IF NOT EXISTS memory_chunks (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        idx INTEGER NOT NULL,
        start_s REAL NOT NULL,
        end_s REAL NOT NULL,
        first_line INTEGER NOT NULL,
        last_line INTEGER NOT NULL,
        text TEXT NOT NULL,
        PRIMARY KEY (item, idx)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS memory_moments (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        idx INTEGER NOT NULL,
        kind TEXT NOT NULL,
        t_s REAL NOT NULL,
        label TEXT NOT NULL,
        quote TEXT NOT NULL,
        quote_ko TEXT,
        song_key TEXT,
        PRIMARY KEY (item, idx)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS memory_moments_by_kind ON memory_moments (kind, item);
    CREATE TABLE IF NOT EXISTS memory_terms (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        term TEXT NOT NULL,
        count INTEGER NOT NULL,
        first_s REAL NOT NULL,
        PRIMARY KEY (item, term)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS memory_terms_by_term ON memory_terms (term);
";

/// `chunk_idx` of a lyric.
const NO_CHUNK: i64 = -1;
/// The columns that [`line`] reads.
const LINE: &str = "l.start_s, l.end_s, l.is_lyric, l.chunk_idx, l.after_song, l.before_song,
    l.text, l.text_ko";
/// The columns that [`moment`] reads.
const MOMENT: &str = "m.kind, m.t_s, m.label, m.quote, m.quote_ko, m.song_key";
/// Words that an overview and a broadcast name.
const CHANNEL_TERMS: usize = 30;
const STREAM_TERMS: usize = 5;

/// Everything to keep of one item.
#[derive(Clone, Copy, Debug)]
pub struct MemoryItem<'a> {
    pub item: ItemId,
    pub stamp: &'a MemoryStamp,
    pub source_kind: MemorySourceKind,
    pub songs: &'a [SongSpan],
    pub talk: &'a Talk,
    pub digest: &'a StreamDigest,
}

/// What an item's vectors are made of, each text by its index. Lyrics are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryTexts {
    /// To mark the vectors with.
    pub stamp: String,
    pub chunks: Vec<(u32, String)>,
    pub lines: Vec<(u32, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelMemory {
    pub indexed: u32,
    /// How many of them have vectors.
    pub embedded: u32,
    pub moments: BTreeMap<MomentKind, u32>,
    /// Words of the most broadcasts first.
    pub terms: Vec<ChannelTerm>,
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
    pub source_kind: MemorySourceKind,
    pub embedded_model: Option<String>,
    pub line_count: u32,
    pub chunk_count: u32,
    pub moments: BTreeMap<MomentKind, u32>,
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
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct StreamMoment {
    pub item: ItemId,
    pub moment: MemoryMoment,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TermAppearance {
    pub item: ItemId,
    pub line_idx: u32,
    pub line: MemoryLine,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MemorySearch {
    /// The best first.
    pub hits: Vec<SearchHit>,
    /// The broadcasts that match most.
    pub streams: Vec<DistributionStream>,
}

/// Which words of a query a talk line holds, one bit each.
struct LineWords {
    item: ItemId,
    idx: u32,
    /// In the line itself or its translation.
    own: u32,
    /// Only in the line joined with the next one.
    joined: u32,
    line: MemoryLine,
}

/// Drops items that left the catalog or whose transcripts changed, and follows moved ones.
pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    for (item, stamp) in stamps(tx, None)? {
        let current = (catalog.transcripts.get(&item))
            .filter(|_| catalog.items.contains_key(&item))
            .is_some_and(|transcript| stamp.starts_with(&MemoryStamp::prefix(transcript)));
        if !current {
            delete(tx, item)?;
        }
    }
    // The vectors stay behind in the files of the channel that the item left.
    tx.execute(
        "UPDATE memory_items SET channel = items.owner, embedded_model = NULL FROM items
         WHERE items.id = memory_items.item AND items.owner <> memory_items.channel",
        [],
    )?;
    Ok(())
}

fn delete(tx: &Transaction, item: ItemId) -> Result<()> {
    let item = item.to_string();
    tx.prepare_cached(
        "DELETE FROM memory_lines_fts WHERE rowid IN
         (SELECT rowid FROM memory_lines WHERE item = ?1 AND NOT is_lyric)",
    )?
    .execute([&item])?;
    tx.prepare_cached("DELETE FROM memory_items WHERE item = ?1")?
        .execute([&item])?;
    Ok(())
}

fn stamps(
    db: &rusqlite::Connection,
    channel: Option<ChannelId>,
) -> Result<BTreeMap<ItemId, String>> {
    let channel = channel.map(|channel| channel.to_string());
    db.prepare_cached("SELECT item, stamp FROM memory_items WHERE channel = ?1 OR ?1 IS NULL")?
        .query_and_then([channel], |row| Ok((id(row, 0)?, row.get(1)?)))?
        .collect()
}

fn id(row: &Row, column: usize) -> Result<ItemId> {
    Ok(row.get::<_, String>(column)?.parse()?)
}

/// Reads a kind, which is stored as serde writes it.
fn kind<T: DeserializeOwned>(row: &Row, column: usize) -> Result<T> {
    Ok(serde_json::from_value(serde_json::Value::String(
        row.get(column)?,
    ))?)
}

/// Reads the columns of [`LINE`] from `from` on.
fn line(row: &Row, from: usize) -> Result<MemoryLine> {
    Ok(MemoryLine {
        start_s: row.get(from)?,
        end_s: row.get(from + 1)?,
        is_lyric: row.get(from + 2)?,
        // Only `NO_CHUNK` is no index.
        chunk_idx: u32::try_from(row.get::<_, i64>(from + 3)?).ok(),
        after_song: row.get(from + 4)?,
        before_song: row.get(from + 5)?,
        text: row.get(from + 6)?,
        text_ko: row.get(from + 7)?,
    })
}

/// Reads the columns of [`MOMENT`] from `from` on.
fn moment(row: &Row, from: usize) -> Result<MemoryMoment> {
    Ok(MemoryMoment {
        kind: kind(row, from)?,
        t_s: row.get(from + 1)?,
        label: row.get(from + 2)?,
        quote: row.get(from + 3)?,
        quote_ko: row.get(from + 4)?,
        song_key: row.get(from + 5)?,
    })
}

fn put(tx: &Transaction, channel: &str, new: &MemoryItem, at: Timestamp) -> Result<()> {
    let id = new.item.to_string();
    let stamp = new.stamp.to_string();
    // The same stamp gives the same rows, so their vectors still fit.
    let model: Option<String> = tx
        .prepare_cached("SELECT embedded_model FROM memory_items WHERE item = ?1 AND stamp = ?2")?
        .query_row([&id, &stamp], |row| row.get(0))
        .optional()?
        .flatten();
    delete(tx, new.item)?;
    let songs: BTreeSet<&str> = new
        .songs
        .iter()
        .map(|song| song.song_key.as_str())
        .collect();
    let Talk { lines, chunks } = new.talk;
    tx.prepare_cached(
        "INSERT INTO memory_items (item, channel, stamp, source_kind, embedded_model, line_count,
             chunk_count, indexed_at, songs)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(params![
        id,
        channel,
        stamp,
        new.source_kind.key(),
        model,
        lines.len() as i64,
        chunks.len() as i64,
        at.to_string(),
        serde_json::to_string(&songs)?,
    ])?;
    put_lines(tx, &id, lines)?;
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_chunks (item, idx, start_s, end_s, first_line, last_line, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for (idx, chunk) in (0_i64..).zip(chunks) {
        put.execute(params![
            id,
            idx,
            chunk.start_s,
            chunk.end_s,
            chunk.first_line,
            chunk.last_line,
            chunk.text,
        ])?;
    }
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_moments (item, idx, kind, t_s, label, quote, quote_ko, song_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for (idx, moment) in (0_i64..).zip(&new.digest.moments) {
        put.execute(params![
            id,
            idx,
            moment.kind.key(),
            moment.t_s,
            moment.label,
            moment.quote,
            moment.quote_ko,
            moment.song_key,
        ])?;
    }
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_terms (item, term, count, first_s) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for term in &new.digest.terms {
        put.execute(params![id, term.term, term.count, term.first_s])?;
    }
    Ok(())
}

fn put_lines(tx: &Transaction, item: &str, lines: &[MemoryLine]) -> Result<()> {
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_lines (item, idx, chunk_idx, start_s, end_s, is_lyric, after_song,
             before_song, text, folded, text_ko)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    let mut index =
        tx.prepare_cached("INSERT INTO memory_lines_fts (rowid, grams) VALUES (?1, ?2)")?;
    let folded: Vec<String> = lines.iter().map(|line| fold(&line.text)).collect();
    for (at, line) in lines.iter().enumerate() {
        put.execute(params![
            item,
            at as i64,
            line.chunk_idx.map_or(NO_CHUNK, i64::from),
            line.start_s,
            line.end_s,
            line.is_lyric,
            line.after_song,
            line.before_song,
            line.text,
            folded[at],
            line.text_ko,
        ])?;
        if line.is_lyric {
            continue;
        }
        let rowid = tx.last_insert_rowid();
        let next = (lines.get(at + 1)).filter(|next| !next.is_lyric);
        let next = next.map_or("", |_| &folded[at + 1]);
        let mut text = grams(&[&folded[at], next].concat());
        if let Some(korean) = &line.text_ko {
            text.push(' ');
            text.push_str(&grams(&fold(korean)));
        }
        index.execute(params![rowid, text])?;
    }
    Ok(())
}

impl Workspace {
    /// Replaces everything kept of the item in one transaction. Vectors marked for the same stamp
    /// stay marked. Returns `false` and keeps nothing when the index no longer holds the item.
    pub fn put_memory_item(&mut self, new: &MemoryItem, at: Timestamp) -> Result<bool> {
        let tx = self.write()?;
        let channel: Option<String> = tx
            .prepare_cached("SELECT owner FROM items WHERE id = ?1")?
            .query_row([new.item.to_string()], |row| row.get(0))
            .optional()?;
        let Some(channel) = channel else {
            return Ok(false);
        };
        put(&tx, &channel, new, at)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn delete_memory_item(&mut self, item: ItemId) -> Result<()> {
        let tx = self.write()?;
        delete(&tx, item)?;
        Ok(tx.commit()?)
    }

    /// The [`MemoryStamp`] of each of the channel's items as text, hidden ones included.
    pub fn memory_stamps(&self, channel: ChannelId) -> Result<BTreeMap<ItemId, String>> {
        stamps(&self.db, Some(channel))
    }

    /// Records that the store holds the item's vectors of `model`. Returns `false` when the item
    /// was built from something other than `stamp` since, so the vectors do not fit it.
    pub fn mark_memory_embedded(
        &mut self,
        item: ItemId,
        stamp: impl Display,
        model: &str,
    ) -> Result<bool> {
        let marked = self.db.execute(
            "UPDATE memory_items SET embedded_model = ?3 WHERE item = ?1 AND stamp = ?2",
            params![item.to_string(), stamp.to_string(), model],
        )?;
        Ok(marked > 0)
    }

    /// Records that the store holds no vectors of the channel.
    pub fn forget_memory_vectors(&mut self, channel: ChannelId) -> Result<()> {
        self.db.execute(
            "UPDATE memory_items SET embedded_model = NULL
             WHERE channel = ?1 AND embedded_model IS NOT NULL",
            [channel.to_string()],
        )?;
        Ok(())
    }

    pub fn memory_texts(&self, item: ItemId) -> Result<Option<MemoryTexts>> {
        let id = item.to_string();
        // The rows must be of the stamp that is read with them.
        let _read = self.read()?;
        let stamp = self
            .db
            .prepare_cached("SELECT stamp FROM memory_items WHERE item = ?1")?
            .query_row([&id], |row| row.get(0))
            .optional()?;
        let Some(stamp) = stamp else {
            return Ok(None);
        };
        let texts = |select| -> Result<Vec<(u32, String)>> {
            Ok(self
                .db
                .prepare_cached(select)?
                .query_map([&id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?)
        };
        Ok(Some(MemoryTexts {
            stamp,
            chunks: texts("SELECT idx, text FROM memory_chunks WHERE item = ?1 ORDER BY idx")?,
            lines: texts(
                "SELECT idx, text FROM memory_lines WHERE item = ?1 AND NOT is_lyric ORDER BY idx",
            )?,
        }))
    }

    pub fn channel_memory_overview(&self, channel: ChannelId) -> Result<ChannelMemory> {
        let items = self.shown_memory(channel, None)?;
        let asked = serde_json::to_string(&items)?;
        let embedded = self
            .db
            .prepare_cached(
                "SELECT count(embedded_model) FROM memory_items
                 WHERE item IN (SELECT value FROM json_each(?1))",
            )?
            .query_row([&asked], |row| row.get(0))?;
        let mut moments = BTreeMap::new();
        for counts in self.moment_counts(&asked)?.into_values() {
            for (kind, count) in counts {
                *moments.entry(kind).or_default() += count;
            }
        }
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
            moments,
            terms,
        })
    }

    /// The channel's broadcasts of `period` that have memory, newest first, or only those with a
    /// moment of `kind`.
    pub fn channel_memory_streams(
        &self,
        channel: ChannelId,
        period: PeriodFilter,
        kind_filter: Option<MomentKind>,
        today: Today,
    ) -> Result<Vec<StreamMemory>> {
        let filter = SearchFilter {
            period,
            anchor: None,
        };
        let items = self.memory_scope(channel, &filter, today)?;
        let asked = serde_json::to_string(&items)?;
        let mut moments = self.moment_counts(&asked)?;
        let mut terms = self.standout_terms(channel, &asked)?;
        let mut found: HashMap<ItemId, StreamMemory> = self
            .db
            .prepare_cached(
                "SELECT item, source_kind, embedded_model, line_count, chunk_count
                 FROM memory_items WHERE item IN (SELECT value FROM json_each(?1))",
            )?
            .query_and_then([&asked], |row| {
                let item = id(row, 0)?;
                let stream = StreamMemory {
                    item,
                    source_kind: kind(row, 1)?,
                    embedded_model: row.get(2)?,
                    line_count: row.get(3)?,
                    chunk_count: row.get(4)?,
                    moments: moments.remove(&item).unwrap_or_default(),
                    terms: terms.remove(&item).unwrap_or_default(),
                };
                Ok((item, stream))
            })?
            .collect::<Result<_>>()?;
        Ok((items.iter())
            .filter_map(|item| found.remove(item))
            .filter(|stream| kind_filter.is_none_or(|kind| stream.moments.contains_key(&kind)))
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
        }))
    }

    /// The item's lines, lyrics included, that reach within `window_s` seconds of `center_s`.
    pub fn item_memory_context(
        &self,
        item: ItemId,
        center_s: f64,
        window_s: f64,
    ) -> Result<Vec<MemoryLine>> {
        self.db
            .prepare_cached(&format!(
                "SELECT {LINE} FROM memory_lines l
                 WHERE l.item = ?1 AND l.end_s >= ?2 AND l.start_s <= ?3 ORDER BY l.idx"
            ))?
            .query_and_then(
                params![item.to_string(), center_s - window_s, center_s + window_s],
                |row| line(row, 0),
            )?
            .collect()
    }

    /// Finds the chunks whose talk or its translation holds every word of `query`, as
    /// [`fold`] writes them.
    pub fn search_memory_lexical(
        &self,
        channel: ChannelId,
        query: &str,
        filter: &SearchFilter,
        today: Today,
        limit: usize,
    ) -> Result<MemorySearch> {
        self.search_chunks(channel, query, None, filter, today, limit)
    }

    /// Finds the chunks closest to `query` in meaning, where any of its words counts too. Items
    /// without vectors of the store's model are found by their words alone.
    pub fn search_memory(
        &self,
        channel: ChannelId,
        query: &str,
        meaning: Meaning,
        filter: &SearchFilter,
        today: Today,
        limit: usize,
    ) -> Result<MemorySearch> {
        self.search_chunks(channel, query, Some(meaning), filter, today, limit)
    }

    fn search_chunks(
        &self,
        channel: ChannelId,
        query: &str,
        meaning: Option<Meaning>,
        filter: &SearchFilter,
        today: Today,
        limit: usize,
    ) -> Result<MemorySearch> {
        let query = fold(query);
        let words = query_words(&query);
        if words.is_empty() && meaning.is_none() {
            return Ok(MemorySearch::default());
        }
        // The rows of a hit are read last, and must still be those that were ranked.
        let _read = self.read()?;
        let items = self.memory_scope(channel, filter, today)?;
        let model = meaning.as_ref().map(|meaning| meaning.vectors.model());
        let mut candidates = self.memory_candidates(&items, filter, model)?;
        let lines = self.lines_with(&items, &words)?;
        weigh(&mut candidates, &lines, words.len(), meaning.is_none());
        let (matches, streams) = rank(&candidates, meaning, limit).map_err(Error::Vectors)?;
        let hits = (matches.iter())
            .map(|found| self.memory_hit(&candidates[found.candidate], found))
            .collect::<Result<_>>()?;
        Ok(MemorySearch { hits, streams })
    }

    /// The channel's moments, or those of `kind`, of the newest broadcast first and then in time
    /// order.
    pub fn channel_memory_moments(
        &self,
        channel: ChannelId,
        kind: Option<MomentKind>,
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
                    kind.map(MomentKind::key),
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

    /// Every talk line of the channel that holds `term`, the oldest first.
    pub fn channel_memory_term_appearances(
        &self,
        channel: ChannelId,
        term: &str,
        filter: &SearchFilter,
        today: Today,
    ) -> Result<Vec<TermAppearance>> {
        let term = fold(term.trim());
        if term.is_empty() {
            return Ok(Vec::new());
        }
        let items = self.memory_scope(channel, filter, today)?;
        let mut found = Vec::new();
        for one in self.lines_with(&items, &[&term])? {
            if one.own == 0 {
                continue;
            }
            let near = filter.anchor.as_ref().is_none_or(|anchor| {
                let song = Some(&anchor.song_key);
                match anchor.relation {
                    SongRelation::SameStream => true,
                    SongRelation::AfterSong => one.line.after_song.as_ref() == song,
                    SongRelation::BeforeSong => one.line.before_song.as_ref() == song,
                }
            });
            if near {
                found.push(TermAppearance {
                    item: one.item,
                    line_idx: one.idx,
                    line: one.line,
                });
            }
        }
        let places = places(&items);
        found.sort_by_key(|one| (std::cmp::Reverse(places[&one.item]), one.line_idx));
        Ok(found)
    }

    /// The channel's items with memory that the person did not hide, or only those with `song`.
    fn shown_memory(&self, channel: ChannelId, song: Option<&str>) -> Result<Vec<ItemId>> {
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

    /// The shown items that `filter` allows, newest first and undated ones last.
    fn memory_scope(
        &self,
        channel: ChannelId,
        filter: &SearchFilter,
        today: Today,
    ) -> Result<Vec<ItemId>> {
        let song = (filter.anchor.as_ref()).map(|anchor| anchor.song_key.as_str());
        let items = self.shown_memory(channel, song)?;
        let dates = self.dates_of(&items)?;
        let mut dated: Vec<_> = (self.items_by_id(&items)?.into_iter())
            .map(|(item, entry)| (item, dates.of(&entry.record)))
            .filter(|(_, date)| {
                (filter.period).holds(stats::day(date.as_ref(), today.offset), today)
            })
            .map(|(item, date)| (date.as_ref().and_then(order::earliest), item))
            .collect();
        dated.sort_by(|a, b| b.cmp(a));
        Ok(dated.into_iter().map(|(_, item)| item).collect())
    }

    /// How many moments of each kind the items of the JSON list `asked` have.
    fn moment_counts(&self, asked: &str) -> Result<HashMap<ItemId, BTreeMap<MomentKind, u32>>> {
        let mut statement = self.db.prepare_cached(
            "SELECT item, kind, count(*) FROM memory_moments
             WHERE item IN (SELECT value FROM json_each(?1)) GROUP BY item, kind",
        )?;
        let mut rows = statement.query([asked])?;
        let mut found: HashMap<_, BTreeMap<_, _>> = HashMap::new();
        while let Some(row) = rows.next()? {
            (found.entry(id(row, 0)?).or_default()).insert(kind(row, 1)?, row.get(2)?);
        }
        Ok(found)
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

    /// The chunks of `items` that `filter` allows, in the order of `items`.
    fn memory_candidates(
        &self,
        items: &[ItemId],
        filter: &SearchFilter,
        model: Option<&str>,
    ) -> Result<Vec<Candidate>> {
        let (near, song) = near_song(filter, "l.idx BETWEEN m.first_line AND m.last_line", "m");
        let narrows = narrows(filter);
        let mut found = self
            .db
            .prepare_cached(&format!(
                "SELECT m.item, m.idx, m.start_s, m.first_line, m.last_line, {near},
                    i.embedded_model IS ?3 AND ?3 IS NOT NULL
                 FROM memory_chunks m JOIN memory_items i ON i.item = m.item
                 WHERE m.item IN (SELECT value FROM json_each(?1)) ORDER BY m.item, m.idx"
            ))?
            .query_and_then(params![serde_json::to_string(items)?, song, model], |row| {
                Ok(Candidate {
                    item: id(row, 0)?,
                    chunk_idx: row.get(1)?,
                    start_s: row.get(2)?,
                    first_line: row.get(3)?,
                    last_line: row.get(4)?,
                    near_song: row.get(5)?,
                    embedded: row.get(6)?,
                    lexical: 0.0,
                    lexical_line: None,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        found.retain(|one| one.near_song || !narrows);
        let places = places(items);
        found.sort_by_key(|one| places[&one.item]);
        Ok(found)
    }

    /// The talk lines of `items` that hold any of the folded `words`, in the order of their items'
    /// IDs and then in time.
    fn lines_with(&self, items: &[ItemId], words: &[&str]) -> Result<Vec<LineWords>> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        // A word without letters or digits is in no gram, so every line may hold it.
        let grams: Option<Vec<_>> = words.iter().map(|word| grams_query(&[word])).collect();
        let grams = grams.map(|grams| grams.join(" OR "));
        // The plus keeps SQLite from reading every line of the items instead of the grams' rows.
        let narrowed = match &grams {
            Some(_) => {
                "l.rowid IN (SELECT rowid FROM memory_lines_fts WHERE memory_lines_fts MATCH ?2)
                 AND +l.item"
            }
            None => "l.item",
        };
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT l.item, l.idx, l.folded, coalesce(n.folded, ''), {LINE} FROM memory_lines l
             LEFT JOIN memory_lines n ON n.item = l.item AND n.idx = l.idx + 1 AND NOT n.is_lyric
             WHERE NOT l.is_lyric AND {narrowed} IN (SELECT value FROM json_each(?1))
             ORDER BY l.item, l.idx"
        ))?;
        let bound = [serde_json::to_string(items)?].into_iter().chain(grams);
        let mut rows = statement.query(params_from_iter(bound))?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let (folded, next): (String, String) = (row.get(2)?, row.get(3)?);
            let line = line(row, 4)?;
            let korean = line.text_ko.as_deref().map(fold);
            let held = |held: &dyn Fn(&str) -> bool| {
                (words.iter().enumerate())
                    .filter(|(_, word)| held(word))
                    .fold(0, |bits, (at, _)| bits | 1 << at)
            };
            let own = held(&|word| {
                folded.contains(word) || korean.as_ref().is_some_and(|text| text.contains(word))
            });
            let both = [folded.as_str(), &next].concat();
            let joined = held(&|word| both.contains(word) && !next.contains(word)) & !own;
            if own | joined != 0 {
                found.push(LineWords {
                    item: id(row, 0)?,
                    idx: row.get(1)?,
                    own,
                    joined,
                    line,
                });
            }
        }
        Ok(found)
    }

    fn memory_line(&self, item: ItemId, idx: u32) -> Result<MemoryLine> {
        self.db
            .prepare_cached(&format!(
                "SELECT {LINE} FROM memory_lines l WHERE l.item = ?1 AND l.idx = ?2"
            ))?
            .query_row(params![item.to_string(), idx], |row| Ok(line(row, 0)))?
    }

    fn memory_hit(&self, of: &Candidate, found: &Match) -> Result<SearchHit> {
        let (end_s, text) = self
            .db
            .prepare_cached("SELECT end_s, text FROM memory_chunks WHERE item = ?1 AND idx = ?2")?
            .query_row(params![of.item.to_string(), of.chunk_idx], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        Ok(SearchHit {
            item: of.item,
            chunk_idx: of.chunk_idx,
            start_s: of.start_s,
            end_s,
            text,
            score: found.score,
            line_idx: found.line_idx,
            line: self.memory_line(of.item, found.line_idx)?,
        })
    }
}

fn term(row: &Row, from: usize) -> rusqlite::Result<TermCount> {
    Ok(TermCount {
        term: row.get(from)?,
        count: row.get(from + 1)?,
        first_s: row.get(from + 2)?,
    })
}

fn places(items: &[ItemId]) -> HashMap<ItemId, usize> {
    items.iter().copied().zip(0..).collect()
}

/// Whether `filter` leaves out rows of a broadcast with the song.
fn narrows(filter: &SearchFilter) -> bool {
    (filter.anchor.as_ref()).is_some_and(|anchor| anchor.relation != SongRelation::SameStream)
}

/// The SQL condition that a line of the row `of` at `place` is next to the filter's song, and the
/// song to bind at `?2`.
fn near_song<'a>(filter: &'a SearchFilter, place: &str, of: &str) -> (String, Option<&'a str>) {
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

/// Sets how well each candidate holds the words of `lines`: the share of the `words` it holds,
/// more with more of such lines, up to 1 for the best. With `every`, a chunk without all of them
/// holds none.
fn weigh(candidates: &mut [Candidate], lines: &[LineWords], words: usize, every: bool) {
    let mut by_item: HashMap<ItemId, &[LineWords]> = HashMap::new();
    for of in lines.chunk_by(|a, b| a.item == b.item) {
        by_item.insert(of[0].item, of);
    }
    let mut most = 0.0_f32;
    for one in candidates.iter_mut() {
        let Some(lines) = by_item.get(&one.item) else {
            continue;
        };
        let from = lines.partition_point(|line| line.idx < one.first_line);
        let to = lines.partition_point(|line| line.idx <= one.last_line);
        let held = |line: &LineWords| line.own | line.joined;
        let lines = &lines[from..to];
        let all = lines
            .iter()
            .fold(0, |all, line| all | held(line))
            .count_ones() as usize;
        if all == 0 || every && all < words {
            continue;
        }
        let often = lines.len() as f32 / (lines.len() + 1) as f32;
        one.lexical = all as f32 / words as f32 * often;
        // The last of equals wins in `max_by_key`, so the lines are read backwards.
        let best = lines
            .iter()
            .rev()
            .max_by_key(|line| held(line).count_ones());
        one.lexical_line = best.map(|line| line.idx);
        most = most.max(often);
    }
    for one in candidates.iter_mut().filter(|one| one.lexical > 0.0) {
        one.lexical /= most;
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
