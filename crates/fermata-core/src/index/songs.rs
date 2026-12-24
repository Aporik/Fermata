//! Visible song lines of each item's shown setlist, derived with the catalog and kept until the
//! records or the catalog change. Search and first performances read them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Params, Row, Transaction, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Result, Workspace};
use crate::archive::music::{Setlist, SetlistSources, SongLink};
use crate::archive::order::{self, Dates};
use crate::archive::{Channel, ChannelId, Item, ItemId, Record};
use crate::library::fold;
use crate::music::tracks::Bar;
use crate::music::{self, Catalog, On, Query, RowKey, Song};

/// Added by schema 16. Disposable: a row whose stamp differs is derived again.
pub(super) const SCHEMA: &str = "
    CREATE TABLE setlist_lines (item TEXT PRIMARY KEY, stamp TEXT NOT NULL, lines TEXT NOT NULL)
    STRICT;
";

/// Added by schema 32. SQLite reads a row from its start, so the columns that searches filter by
/// stand before the long one.
const FILTERED: &str = "
    ALTER TABLE setlist_lines RENAME TO unfiltered_lines;
    CREATE TABLE setlist_lines (
        item TEXT PRIMARY KEY,
        stamp TEXT NOT NULL,
        keys TEXT NOT NULL,
        folded TEXT NOT NULL,
        lines TEXT NOT NULL
    ) STRICT;
";

/// Fills the columns of schema 32 from the stored lines, which keep their stamps.
pub(super) fn upgrade(tx: &Transaction) -> Result<()> {
    tx.execute_batch(FILTERED)?;
    {
        let mut statement = tx.prepare("SELECT item, stamp, lines FROM unfiltered_lines")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            // An older shape has an older stamp too. Without its row, the item is derived again.
            let lines = serde_json::from_str::<Vec<SongLine>>(text(row, 2)?);
            if let Ok(lines) = lines {
                Derived::new(row.get(0)?, row.get(1)?, &lines)?.put(tx)?;
            }
        }
    }
    Ok(tx.execute_batch("DROP TABLE unfiltered_lines")?)
}

fn text<'a>(row: &'a Row, column: usize) -> rusqlite::Result<&'a str> {
    Ok(row.get_ref(column)?.as_str()?)
}

/// Names the shape and derivation of [`SongLine`] and its row, including time placement, link
/// resolution and [`fold`].
const LINES: &str = "6";

/// One visible song line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SongLine {
    pub key: RowKey,
    /// On the item's clock, where placed.
    pub start: Option<f64>,
    /// On the online video's own seconds, where placed.
    pub remote: Option<f64>,
    pub raw: String,
    pub songs: Vec<Song>,
    /// As the catalog resolves them, so their keys are the songs'. The recordings among them
    /// give a song's original length.
    pub links: Vec<SongLink>,
    /// No catalog layer matched it and the person never set its links.
    pub missed: bool,
}

impl SongLine {
    /// Each distinct song of the line once, as counts go.
    pub fn distinct(&self) -> impl Iterator<Item = &Song> {
        let mut seen = HashSet::new();
        (self.songs.iter()).filter(move |song| seen.insert(&song.key))
    }

    /// The raw text, titles and artists that a search reads, folded and on one line. No word of a
    /// search holds a line break, so a space in its place changes no match.
    fn folded(&self) -> String {
        let mut text = fold(&self.raw);
        for song in &self.songs {
            for part in [Some(&song.title), song.artist.as_ref()] {
                let Some(part) = part else { continue };
                text.push(' ');
                text.push_str(&fold(part));
            }
        }
        text.replace('\n', " ")
    }
}

/// An item's lines as stored.
struct Derived {
    item: String,
    stamp: String,
    /// The distinct song keys as a JSON list. It holds the JSON text of each of them.
    keys: String,
    /// One [`SongLine::folded`] per line, in their order.
    folded: String,
    lines: String,
}

impl Derived {
    fn new(item: String, stamp: String, lines: &[SongLine]) -> Result<Self> {
        let songs = lines.iter().flat_map(|line| &line.songs);
        let keys: BTreeSet<&str> = songs.map(|song| song.key.as_str()).collect();
        let folded: Vec<String> = lines.iter().map(SongLine::folded).collect();
        Ok(Self {
            item,
            stamp,
            keys: serde_json::to_string(&keys)?,
            folded: folded.join("\n"),
            lines: serde_json::to_string(lines)?,
        })
    }

    fn put(&self, tx: &Connection) -> Result<()> {
        tx.prepare_cached(
            "INSERT INTO setlist_lines (item, stamp, keys, folded, lines)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (item) DO UPDATE SET stamp = excluded.stamp, keys = excluded.keys,
                 folded = excluded.folded, lines = excluded.lines",
        )?
        .execute(params![
            self.item,
            self.stamp,
            self.keys,
            self.folded,
            self.lines
        ])?;
        Ok(())
    }
}

/// The part of a [`SongLine`] that first performances read.
#[derive(Deserialize)]
struct SungKeys {
    key: RowKey,
    songs: Vec<SungKey>,
}

#[derive(Deserialize)]
struct SungKey {
    key: String,
}

fn stamp(parts: [Option<&str>; 5]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        let part = part.unwrap_or("");
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// What the derived lines last matched, so that a refresh reads only what was written since. Kept
/// in memory alone, so the first refresh of each run checks every item.
pub(super) struct Checked {
    /// The `stamp_of` of that refresh.
    catalog: String,
    /// SQLite's `data_version` before it read, which moves when another connection commits.
    version: i64,
    /// Names the check, for [`Workspace::save_song_lines`].
    number: u64,
    /// The items it found stale, until their lines are saved.
    stale: BTreeSet<String>,
    /// The items this connection may have written since.
    touched: BTreeSet<String>,
}

/// An item whose lines no longer match its records or the catalog, as stored.
struct Stored {
    item: String,
    stamp: String,
    record: String,
    sources: Option<String>,
    setlist: Option<String>,
}

/// Items to derive again, read from a Workspace that [`Self::derive`] no longer needs.
pub struct StaleLines {
    /// The [`Checked::number`] of the check that found them.
    check: u64,
    changed: Vec<Stored>,
    /// Items with lines and without the records to derive them from.
    gone: Vec<String>,
}

/// Lines for [`Workspace::save_song_lines`], each with the stamp of what it was derived from.
pub struct FreshLines {
    check: u64,
    rows: Vec<Derived>,
    gone: Vec<String>,
}

fn parse<R: Record + DeserializeOwned>(json: Option<&str>) -> Result<Option<R>> {
    let Some(json) = json else {
        return Ok(None);
    };
    let record: R = serde_json::from_str(json)?;
    record.validate()?;
    Ok(Some(record))
}

impl StaleLines {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.gone.is_empty()
    }

    /// `catalog` must be the one whose stamp found these items stale.
    pub fn derive(self, catalog: &dyn Catalog) -> Result<FreshLines> {
        let mut rows = Vec::with_capacity(self.changed.len());
        for found in self.changed {
            let item: Item = serde_json::from_str(&found.record)?;
            let sources: Option<SetlistSources> = parse(found.sources.as_deref())?;
            let setlist: Option<Setlist> = parse(found.setlist.as_deref())?;
            let bar = Bar::clock(On::Item);
            let view = music::view(&item, sources.as_ref(), setlist.as_ref(), catalog, &bar)?;
            let lines: Vec<SongLine> = (view.rows.iter())
                .filter(|row| row.visible_song())
                .map(|row| {
                    Ok(SongLine {
                        key: row.key.clone(),
                        start: row.start.and_then(|time| time.at),
                        remote: row.start_on(&item, On::Remote),
                        raw: row.raw.clone(),
                        songs: row.songs.clone(),
                        links: (row.links.iter())
                            .map(|link| music::resolve(catalog, link))
                            .collect::<rusqlite::Result<_>>()?,
                        missed: row.missed,
                    })
                })
                .collect::<Result<_>>()?;
            rows.push(Derived::new(found.item, found.stamp, &lines)?);
        }
        Ok(FreshLines {
            check: self.check,
            rows,
            gone: self.gone,
        })
    }
}

impl Workspace {
    /// Derives the lines of items whose records or catalog changed since. `stamp_of` names the
    /// catalog's contents.
    pub fn refresh_song_lines(&mut self, catalog: &dyn Catalog, stamp_of: &str) -> Result<()> {
        let stale = self.stale_song_lines(stamp_of)?;
        if stale.is_empty() {
            return Ok(());
        }
        self.save_song_lines(&stale.derive(catalog)?)
    }

    /// The items whose lines [`Self::refresh_song_lines`] would derive again. To derive many
    /// without holding the Workspace, derive and save these, then ask again for what changed
    /// meanwhile.
    pub fn stale_song_lines(&mut self, stamp_of: &str) -> Result<StaleLines> {
        let version = (self.db).pragma_query_value(None, "data_version", |row| row.get(0))?;
        let known = (self.checked.as_ref())
            .filter(|checked| checked.catalog == stamp_of && checked.version == version);
        let items: Vec<String> = match known {
            Some(checked) => checked.stale.union(&checked.touched).cloned().collect(),
            None => {
                let mut statement = self.db.prepare_cached(
                    "SELECT id FROM music WHERE kind IN ('sources', 'setlist')
                     UNION SELECT item FROM setlist_lines",
                )?;
                let rows = statement.query_map([], |row| row.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            }
        };
        self.song_line_checks += 1;
        // Outside a transaction, SQLite locks the file again for each item.
        let read = self.db.unchecked_transaction()?;
        let mut stale = StaleLines {
            check: self.song_line_checks,
            changed: Vec::new(),
            gone: Vec::new(),
        };
        let mut statement = read.prepare_cached(
            "SELECT k.stamp, i.record, s.record, l.record FROM (SELECT ?1 AS id) w
             LEFT JOIN setlist_lines k ON k.item = w.id
             LEFT JOIN items i ON i.id = w.id
             LEFT JOIN music s ON s.kind = 'sources' AND s.id = w.id
             LEFT JOIN music l ON l.kind = 'setlist' AND l.id = w.id",
        )?;
        for item in items {
            let mut rows = statement.query([&item])?;
            let Some(row) = rows.next()? else { continue };
            let text = |column| -> rusqlite::Result<Option<&str>> {
                Ok(row.get_ref(column)?.as_str_or_null()?)
            };
            let (known, record) = (text(0)?, text(1)?);
            let (sources, setlist) = (text(2)?, text(3)?);
            let Some(record) = record.filter(|_| sources.or(setlist).is_some()) else {
                if known.is_some() {
                    stale.gone.push(item);
                }
                continue;
            };
            let stamp = stamp([Some(LINES), Some(stamp_of), Some(record), sources, setlist]);
            if known != Some(&stamp) {
                stale.changed.push(Stored {
                    stamp,
                    record: record.to_owned(),
                    sources: sources.map(str::to_owned),
                    setlist: setlist.map(str::to_owned),
                    item,
                });
            }
        }
        self.checked = Some(Checked {
            catalog: stamp_of.to_owned(),
            version,
            number: stale.check,
            stale: (stale.changed.iter().map(|found| &found.item))
                .chain(&stale.gone)
                .cloned()
                .collect(),
            touched: BTreeSet::new(),
        });
        Ok(stale)
    }

    /// Writes derived lines with their stamps. The next refresh checks the items written since
    /// they were read, and all of these if another check ran since.
    pub fn save_song_lines(&mut self, fresh: &FreshLines) -> Result<()> {
        let latest = (self.checked.as_ref()).is_some_and(|checked| checked.number == fresh.check);
        if !latest {
            for item in (fresh.rows.iter().map(|row| &row.item)).chain(&fresh.gone) {
                self.touch_song_lines(item);
            }
        }
        self.song_lines_written += 1;
        let tx = self.write()?;
        for item in &fresh.gone {
            tx.execute("DELETE FROM setlist_lines WHERE item = ?1", [item])?;
        }
        for row in &fresh.rows {
            row.put(&tx)?;
        }
        tx.commit()?;
        if let Some(checked) = self.checked.as_mut().filter(|_| latest) {
            checked.stale.clear();
        }
        Ok(())
    }

    /// Every write that song lines derive from calls this first or drops [`Checked`]. A write
    /// that then fails costs one needless check.
    pub(super) fn touch_song_lines(&mut self, item: impl ToString) {
        if let Some(checked) = &mut self.checked {
            checked.touched.insert(item.to_string());
        }
    }

    /// Moves with each [`Self::save_song_lines`], so equal values mean equal lines in one run.
    pub fn song_lines_written(&self) -> u64 {
        self.song_lines_written
    }

    /// Every item's song lines as last derived.
    pub fn song_lines(&self) -> Result<BTreeMap<ItemId, Vec<SongLine>>> {
        self.read_song_lines("", [])
    }

    /// The song lines of `items`.
    pub fn song_lines_by_id(&self, items: &[ItemId]) -> Result<BTreeMap<ItemId, Vec<SongLine>>> {
        self.read_song_lines(
            "WHERE item IN (SELECT value FROM json_each(?1))",
            [serde_json::to_string(items)?],
        )
    }

    /// The song lines of the channel's items.
    pub fn song_lines_of(&self, channel: ChannelId) -> Result<BTreeMap<ItemId, Vec<SongLine>>> {
        self.read_song_lines(
            "WHERE item IN (SELECT id FROM items WHERE owner = ?1)",
            [channel.to_string()],
        )
    }

    /// Every song line of each item with a line that holds the song `key`.
    pub fn song_lines_with(&self, key: &str) -> Result<BTreeMap<ItemId, Vec<SongLine>>> {
        self.read_song_lines("WHERE instr(keys, ?1) > 0", [serde_json::to_string(key)?])
    }

    fn read_song_lines(
        &self,
        condition: &str,
        asked: impl Params,
    ) -> Result<BTreeMap<ItemId, Vec<SongLine>>> {
        let select = format!("SELECT item, lines FROM setlist_lines {condition}");
        let mut statement = self.db.prepare(&select)?;
        let mut rows = statement.query(asked)?;
        let mut found = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let item: ItemId = text(row, 0)?.parse()?;
            found.insert(item, serde_json::from_str(text(row, 1)?)?);
        }
        Ok(found)
    }

    /// Which lines of each item hold every one of `words`, folded and without whitespace, in
    /// their raw text, titles or artists. Items without such a line are left out, and no words find
    /// nothing.
    pub fn song_places(&self, words: &[&str]) -> Result<HashMap<ItemId, Vec<usize>>> {
        let mut found = HashMap::new();
        if words.is_empty() {
            return Ok(found);
        }
        let mut statement = self.db.prepare(
            "SELECT item, folded FROM setlist_lines
             WHERE NOT EXISTS (SELECT 1 FROM json_each(?1) WHERE instr(folded, value) = 0)",
        )?;
        let mut rows = statement.query([serde_json::to_string(words)?])?;
        while let Some(row) = rows.next()? {
            // The words may stand on different lines.
            let places: Vec<usize> = (text(row, 1)?.split('\n').enumerate())
                .filter(|(_, line)| words.iter().all(|word| line.contains(word)))
                .map(|(place, _)| place)
                .collect();
            if !places.is_empty() {
                found.insert(text(row, 0)?.parse()?, places);
            }
        }
        Ok(found)
    }

    /// The title and artist of each line that missed every catalog layer, once each, in item
    /// order, for the online lookup. Ambiguous, linked, unlinked by hand and authored lines never
    /// count. Reads the lines as last derived.
    pub fn song_misses(&self) -> Result<Vec<Query>> {
        let mut seen = HashSet::new();
        Ok((self.song_lines()?.into_values().flatten())
            .filter(|line| line.missed)
            .filter_map(|line| {
                // An unlinked song line holds just its own title and artist.
                let song = line.songs.into_iter().next()?;
                Some(Query {
                    title: song.title,
                    artist: song.artist?,
                })
            })
            .filter(|query| query.key().is_some_and(|key| seen.insert(key)))
            .collect())
    }

    /// The item's lines that hold a song its channel sings for the first time, in broadcast
    /// order. An undated broadcast goes last.
    pub fn first_performances(&self, item: ItemId) -> Result<HashSet<RowKey>> {
        let owner: Option<String> = self
            .db
            .query_row(
                "SELECT owner FROM items WHERE id = ?1",
                [item.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(owner) = owner else {
            return Ok(HashSet::new());
        };
        let channel: Option<String> = (self.db)
            .prepare_cached("SELECT record FROM channels WHERE id = ?1")?
            .query_row([&owner], |row| row.get(0))
            .optional()?;
        let Some(channel) = channel else {
            return Ok(HashSet::new());
        };
        let channel: Channel = serde_json::from_str(&channel)?;
        let mut sung: Vec<(Item, String)> = Vec::new();
        let mut schedules = Vec::new();
        {
            let mut statement = self.db.prepare_cached(
                "SELECT i.record, l.keys, b.scheduled FROM items i
                 JOIN setlist_lines l ON l.item = i.id
                 LEFT JOIN broadcast_times b ON b.item = i.id
                 WHERE i.owner = ?1",
            )?;
            let mut rows = statement.query([&owner])?;
            while let Some(row) = rows.next()? {
                let item: Item = serde_json::from_str(&row.get::<_, String>(0)?)?;
                if let Some(at) = row.get::<_, Option<String>>(2)? {
                    schedules.push((item.id(), at.parse()?));
                }
                sung.push((item, row.get(1)?));
            }
        }
        broadcast_order(&channel, &mut sung, &Dates::new(schedules));
        let mut seen: HashSet<String> = HashSet::new();
        for (earlier, keys) in &sung {
            if earlier.id() != item {
                seen.extend(serde_json::from_str::<Vec<String>>(keys)?);
                continue;
            }
            let lines: String = (self.db)
                .prepare_cached("SELECT lines FROM setlist_lines WHERE item = ?1")?
                .query_row([item.to_string()], |row| row.get(0))?;
            let mut first = HashSet::new();
            for line in serde_json::from_str::<Vec<SungKeys>>(&lines)? {
                let mut new = false;
                for song in line.songs {
                    new |= seen.insert(song.key);
                }
                if new {
                    first.insert(line.key);
                }
            }
            return Ok(first);
        }
        Ok(HashSet::new())
    }
}

/// Sorts the channel's items oldest first, undated ones last.
fn broadcast_order(channel: &Channel, sung: &mut [(Item, String)], dates: &Dates) {
    order::sort_newest_first(channel, sung, |(item, _)| item, dates);
    sung.reverse();
    let dated = |item: &Item| (dates.of(item)).is_some_and(|date| order::earliest(&date).is_some());
    // Stable, so each part keeps its order.
    sung.sort_by_key(|(item, _)| !dated(item));
}

#[cfg(test)]
#[path = "songs_tests.rs"]
mod tests;
