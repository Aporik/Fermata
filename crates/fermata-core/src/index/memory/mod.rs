//! What each channel said, built from its items' captions by [`crate::memory`].
//! An item without any can be built from captions that [`remote`] keeps.
//! Disposable: an item whose stamp differs is built again. Hidden items stay out of every list.
//!
//! `memory_lines_fts` indexes each talk line's folded text joined with the next one's as overlapping
//! pairs of letters and digits, with the line's Korean translation after it, so a word of any
//! length narrows a search to the lines that may hold it before `instr` checks them. A single
//! character finds the pairs it starts, and each line's last character stands alone for it. Lyrics are
//! kept for reading around a moment and never searched.

mod read;
mod remote;
mod search;
#[cfg(test)]
mod tests;
use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, Row, params};
use serde::de::DeserializeOwned;

use super::{Catalog, Result, Transaction, Workspace, prune};
use crate::archive::{ChannelId, ItemId};
use crate::library::fold;
use crate::memory::chunk::Talk;
use crate::memory::l0::StreamDigest;
use crate::memory::stamps::RemoteSong;
use crate::memory::{
    MemoryLine, MemoryMoment, MemorySourceKind, MemoryStamp, ReadAloudMatch, SongSpan,
};

pub use read::{ChannelMemory, ChannelTerm, ItemMemory, StreamMemory, StreamMoment};
pub use search::{MemorySearch, TermAppearance};

/// Added by schema 39, in place of tables of any earlier shape. Everything in them can be built
/// again.
pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS memory_read_aloud;
    DROP TABLE IF EXISTS memory_moments;
    DROP TABLE IF EXISTS memory_terms;
    DROP TABLE IF EXISTS memory_chunks;
    DROP TABLE IF EXISTS memory_lines_fts;
    DROP TABLE IF EXISTS memory_lines;
    DROP TABLE IF EXISTS memory_items;
    CREATE TABLE memory_items (
        item TEXT PRIMARY KEY,
        channel TEXT NOT NULL,
        rules INTEGER NOT NULL,
        captions TEXT NOT NULL,
        inputs TEXT NOT NULL,
        korean TEXT,
        source_kind TEXT NOT NULL,
        embedded_model TEXT,
        line_count INTEGER NOT NULL,
        chunk_count INTEGER NOT NULL,
        songs TEXT NOT NULL,
        remote_songs TEXT NOT NULL
    ) STRICT;
    CREATE INDEX memory_items_by_channel ON memory_items (channel);
    CREATE TABLE memory_lines (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        idx INTEGER NOT NULL,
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
    CREATE VIRTUAL TABLE memory_lines_fts USING fts5(
        grams,
        content = '',
        contentless_delete = 1,
        tokenize = 'unicode61 remove_diacritics 0 categories ''L* N* M* So Co''',
        prefix = '1'
    );
    CREATE TABLE memory_chunks (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        idx INTEGER NOT NULL,
        start_s REAL NOT NULL,
        end_s REAL NOT NULL,
        first_line INTEGER NOT NULL,
        last_line INTEGER NOT NULL,
        text TEXT NOT NULL,
        PRIMARY KEY (item, idx)
    ) STRICT;
    CREATE TABLE memory_moments (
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
    CREATE INDEX memory_moments_by_kind ON memory_moments (kind, item);
    CREATE TABLE memory_terms (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        term TEXT NOT NULL,
        count INTEGER NOT NULL,
        first_s REAL NOT NULL,
        PRIMARY KEY (item, term)
    ) STRICT;
    CREATE INDEX memory_terms_by_term ON memory_terms (term);
    CREATE TABLE memory_read_aloud (
        item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
        idx INTEGER NOT NULL,
        line_idx INTEGER NOT NULL,
        end_line_idx INTEGER NOT NULL,
        spoken_t_s REAL NOT NULL,
        chat_text TEXT NOT NULL,
        paid INTEGER NOT NULL,
        is_question INTEGER NOT NULL,
        PRIMARY KEY (item, idx)
    ) STRICT;
";
/// Added by schema 36. It alone keeps what was fetched, so no later step drops it.
pub(super) const REMOTE: &str = "
    CREATE TABLE IF NOT EXISTS memory_remote_cache (
        item TEXT PRIMARY KEY,
        status TEXT NOT NULL,
        source_kind TEXT,
        captions_json TEXT NOT NULL,
        comments_json TEXT NOT NULL,
        stamp TEXT NOT NULL
    ) STRICT;
";

/// The columns that [`line`] reads.
const LINE: &str = "l.start_s, l.end_s, l.is_lyric, l.after_song, l.before_song, l.text,
    l.text_ko";
/// The columns that [`stamp`] reads.
const STAMP: &str = "rules, captions, inputs, korean";
/// Holds for the item `?1` while it is built from the stamp that `?2` to `?5` give.
const SAME_STAMP: &str =
    "item = ?1 AND rules = ?2 AND captions = ?3 AND inputs = ?4 AND korean IS ?5";
/// The columns that [`moment`] reads.
const MOMENT: &str = "m.kind, m.t_s, m.label, m.quote, m.quote_ko, m.song_key";
/// The columns that [`read_aloud`] reads.
const READ_ALOUD: &str = "r.line_idx, r.end_line_idx, r.spoken_t_s, r.chat_text, r.paid,
    r.is_question";

/// Everything to keep of one item.
#[derive(Clone, Copy, Debug)]
pub struct MemoryItem<'a> {
    pub item: ItemId,
    pub stamp: &'a MemoryStamp,
    pub source_kind: MemorySourceKind,
    pub songs: &'a [SongSpan],
    /// Those of `songs` that fetched chapters and comments list, on the item's clock. Empty for an
    /// item with a setlist.
    pub remote_songs: &'a [RemoteSong],
    pub talk: &'a Talk,
    pub digest: &'a StreamDigest,
    pub read_aloud: &'a [ReadAloudMatch],
}

/// What an item's vectors are made of, each text by its index. Lyrics are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryTexts {
    /// To mark the vectors with.
    pub stamp: MemoryStamp,
    pub chunks: Vec<(u32, String)>,
    pub lines: Vec<(u32, String)>,
}

/// Which vectors an item has, and how many it needs at most.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryEmbeddingState {
    pub item: ItemId,
    pub stamp: MemoryStamp,
    pub embedded_model: Option<String>,
    pub chunk_count: u32,
    pub line_count: u32,
}

/// Drops items that left the catalog or whose captions changed, and follows moved ones. An item
/// built from fetched captions stays until the catalog has captions of it.
pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    prune(tx, "memory_remote_cache", "item", catalog.items.keys())?;
    let remote = remote::captions(tx)?;
    for (item, stamp) in stamps(tx, None)? {
        let current = (catalog.captions.get(&item))
            .or_else(|| remote.get(&item))
            .filter(|_| catalog.items.contains_key(&item))
            .is_some_and(|captions| stamp.matches_captions(captions));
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
) -> Result<BTreeMap<ItemId, MemoryStamp>> {
    let channel = channel.map(|channel| channel.to_string());
    db.prepare_cached(&format!(
        "SELECT item, {STAMP} FROM memory_items WHERE channel = ?1 OR ?1 IS NULL"
    ))?
    .query_and_then([channel], |row| Ok((id(row, 0)?, stamp(row, 1)?)))?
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

/// Reads the columns of [`STAMP`] from `from` on.
fn stamp(row: &Row, from: usize) -> rusqlite::Result<MemoryStamp> {
    Ok(MemoryStamp {
        rules: row.get(from)?,
        captions: row.get(from + 1)?,
        inputs: row.get(from + 2)?,
        korean: row.get(from + 3)?,
    })
}

/// Reads the columns of [`LINE`] from `from` on.
fn line(row: &Row, from: usize) -> Result<MemoryLine> {
    Ok(MemoryLine {
        start_s: row.get(from)?,
        end_s: row.get(from + 1)?,
        is_lyric: row.get(from + 2)?,
        after_song: row.get(from + 3)?,
        before_song: row.get(from + 4)?,
        text: row.get(from + 5)?,
        text_ko: row.get(from + 6)?,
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

/// Reads the columns of [`READ_ALOUD`].
fn read_aloud(row: &Row) -> rusqlite::Result<ReadAloudMatch> {
    Ok(ReadAloudMatch {
        line_idx: row.get(0)?,
        end_line_idx: row.get(1)?,
        spoken_t_s: row.get(2)?,
        chat_text: row.get(3)?,
        paid: row.get(4)?,
        is_question: row.get(5)?,
    })
}

fn put(tx: &Transaction, channel: &str, new: &MemoryItem) -> Result<()> {
    let id = new.item.to_string();
    let stamp = new.stamp;
    // The same stamp gives the same rows, so their vectors still fit.
    let model: Option<String> = tx
        .prepare_cached(&format!(
            "SELECT embedded_model FROM memory_items WHERE {SAME_STAMP}"
        ))?
        .query_row(
            params![id, stamp.rules, stamp.captions, stamp.inputs, stamp.korean],
            |row| row.get(0),
        )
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
        "INSERT INTO memory_items (item, channel, rules, captions, inputs, korean, source_kind,
             embedded_model, line_count, chunk_count, songs, remote_songs)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?
    .execute(params![
        id,
        channel,
        stamp.rules,
        stamp.captions,
        stamp.inputs,
        stamp.korean,
        new.source_kind.key(),
        model,
        lines.len() as i64,
        chunks.len() as i64,
        serde_json::to_string(&songs)?,
        serde_json::to_string(new.remote_songs)?,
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
    put_moments(tx, &id, &new.digest.moments)?;
    put_read_aloud(tx, &id, new.read_aloud)?;
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_terms (item, term, count, first_s) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for term in &new.digest.terms {
        put.execute(params![id, term.term, term.count, term.first_s])?;
    }
    Ok(())
}

fn put_moments(tx: &Transaction, item: &str, moments: &[MemoryMoment]) -> Result<()> {
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_moments (item, idx, kind, t_s, label, quote, quote_ko, song_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for (idx, moment) in (0_i64..).zip(moments) {
        put.execute(params![
            item,
            idx,
            moment.kind.key(),
            moment.t_s,
            moment.label,
            moment.quote,
            moment.quote_ko,
            moment.song_key,
        ])?;
    }
    Ok(())
}

fn put_read_aloud(tx: &Transaction, item: &str, matches: &[ReadAloudMatch]) -> Result<()> {
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_read_aloud (item, idx, line_idx, end_line_idx, spoken_t_s, chat_text,
             paid, is_question)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for (idx, one) in (0_i64..).zip(matches) {
        put.execute(params![
            item,
            idx,
            one.line_idx,
            one.end_line_idx,
            one.spoken_t_s,
            one.chat_text,
            one.paid,
            one.is_question,
        ])?;
    }
    Ok(())
}

/// Letters and digits of `text` in overlapping pairs, then its last one alone, as
/// `memory_lines_fts` holds them.
fn grams(text: &str) -> String {
    let kept: Vec<char> = text.chars().filter(|c| c.is_alphanumeric()).collect();
    let mut grams = pairs(&kept);
    if let Some(last) = kept.last() {
        grams.push(' ');
        grams.push(*last);
    }
    grams
}

fn pairs(kept: &[char]) -> String {
    let mut pairs = String::new();
    for pair in kept.windows(2) {
        if !pairs.is_empty() {
            pairs.push(' ');
        }
        pairs.extend(pair);
    }
    pairs
}

/// A `memory_lines_fts` query for lines that may hold `word`: a phrase of its pairs, or a prefix for
/// one letter or digit. `None` when it has neither, so the index narrows nothing.
fn grams_query(word: &str) -> Option<String> {
    let kept: Vec<char> = word.chars().filter(|c| c.is_alphanumeric()).collect();
    match kept.as_slice() {
        [] => None,
        [single] => Some(format!("\"{single}\"*")),
        _ => Some(format!("\"{}\"", pairs(&kept))),
    }
}

fn put_lines(tx: &Transaction, item: &str, lines: &[MemoryLine]) -> Result<()> {
    let mut put = tx.prepare_cached(
        "INSERT INTO memory_lines (item, idx, start_s, end_s, is_lyric, after_song, before_song,
             text, folded, text_ko)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    let mut index =
        tx.prepare_cached("INSERT INTO memory_lines_fts (rowid, grams) VALUES (?1, ?2)")?;
    let folded: Vec<String> = lines.iter().map(|line| fold(&line.text)).collect();
    for (at, line) in lines.iter().enumerate() {
        put.execute(params![
            item,
            at as i64,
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
    pub fn put_memory_item(&mut self, new: &MemoryItem) -> Result<bool> {
        let tx = self.write()?;
        let channel: Option<String> = tx
            .prepare_cached("SELECT owner FROM items WHERE id = ?1")?
            .query_row([new.item.to_string()], |row| row.get(0))
            .optional()?;
        let Some(channel) = channel else {
            return Ok(false);
        };
        put(&tx, &channel, new)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn delete_memory_item(&mut self, item: ItemId) -> Result<()> {
        let tx = self.write()?;
        delete(&tx, item)?;
        Ok(tx.commit()?)
    }

    /// Of each of the channel's items, hidden ones included.
    pub fn memory_stamps(&self, channel: ChannelId) -> Result<BTreeMap<ItemId, MemoryStamp>> {
        stamps(&self.db, Some(channel))
    }

    pub fn memory_stamp(&self, item: ItemId) -> Result<Option<MemoryStamp>> {
        Ok(self
            .db
            .prepare_cached(&format!("SELECT {STAMP} FROM memory_items WHERE item = ?1"))?
            .query_row([item.to_string()], |row| stamp(row, 0))
            .optional()?)
    }

    /// Of each of the channel's shown items, newest first.
    pub fn memory_embedding_state(&self, channel: ChannelId) -> Result<Vec<MemoryEmbeddingState>> {
        let items = self.newest_first(self.shown_memory(channel, None)?, |_| true)?;
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT embedded_model, chunk_count, line_count, {STAMP} FROM memory_items
             WHERE item = ?1"
        ))?;
        (items.into_iter())
            .map(|item| {
                Ok(statement.query_row([item.to_string()], |row| {
                    Ok(MemoryEmbeddingState {
                        item,
                        embedded_model: row.get(0)?,
                        chunk_count: row.get(1)?,
                        line_count: row.get(2)?,
                        stamp: stamp(row, 3)?,
                    })
                })?)
            })
            .collect()
    }

    /// Records that the store holds the item's vectors of `model`. Returns `false` when the item
    /// was built from something other than `stamp` since, so the vectors do not fit it.
    pub fn mark_memory_embedded(
        &mut self,
        item: ItemId,
        stamp: &MemoryStamp,
        model: &str,
    ) -> Result<bool> {
        let marked = self.db.execute(
            &format!("UPDATE memory_items SET embedded_model = ?6 WHERE {SAME_STAMP}"),
            params![
                item.to_string(),
                stamp.rules,
                stamp.captions,
                stamp.inputs,
                stamp.korean,
                model
            ],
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
        let Some(stamp) = self.memory_stamp(item)? else {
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
}
