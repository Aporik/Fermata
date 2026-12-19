//! Visible song lines of each item's shown setlist, derived with the catalog and kept until the
//! records or the catalog change. Search and first performances read them.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Result, Workspace};
use crate::archive::music::{Setlist, SetlistSources, SongLink};
use crate::archive::order::{self, Dates};
use crate::archive::{ChannelEntry, Item, ItemId, Record};
use crate::music::tracks::Bar;
use crate::music::{self, Catalog, On, Query, RowKey, Song};

/// Added by schema 16. Disposable: a row whose stamp differs is derived again.
pub(super) const SCHEMA: &str = "
    CREATE TABLE setlist_lines (item TEXT PRIMARY KEY, stamp TEXT NOT NULL, lines TEXT NOT NULL)
    STRICT;
";

/// Names the shape and derivation of [`SongLine`], including time placement and link
/// resolution.
const LINES: &str = "5";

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

/// An item with music records, as stored.
struct Stored {
    item: String,
    record: String,
    sources: Option<String>,
    setlist: Option<String>,
}

fn parse<R: Record + DeserializeOwned>(json: Option<&String>) -> Result<Option<R>> {
    let Some(json) = json else {
        return Ok(None);
    };
    let record: R = serde_json::from_str(json)?;
    record.validate()?;
    Ok(Some(record))
}

impl Workspace {
    /// Derives the lines of items whose records or catalog changed since. `stamp` names the
    /// catalog's contents. Only changed items are read in full.
    pub fn refresh_song_lines(&mut self, catalog: &dyn Catalog, stamp_of: &str) -> Result<()> {
        let stored: Vec<Stored> = {
            let mut statement = self.db.prepare_cached(
                "SELECT i.id, i.record, s.record, l.record FROM items i
                 LEFT JOIN music s ON s.kind = 'sources' AND s.id = i.id
                 LEFT JOIN music l ON l.kind = 'setlist' AND l.id = i.id
                 WHERE s.id IS NOT NULL OR l.id IS NOT NULL",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(Stored {
                    item: row.get(0)?,
                    record: row.get(1)?,
                    sources: row.get(2)?,
                    setlist: row.get(3)?,
                })
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let known: BTreeMap<String, String> = {
            let mut statement = self.db.prepare("SELECT item, stamp FROM setlist_lines")?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut fresh = Vec::new();
        for found in &stored {
            let stamp = stamp([
                Some(LINES),
                Some(stamp_of),
                Some(&found.record),
                found.sources.as_deref(),
                found.setlist.as_deref(),
            ]);
            if known.get(&found.item) == Some(&stamp) {
                continue;
            }
            let item: Item = serde_json::from_str(&found.record)?;
            let sources: Option<SetlistSources> = parse(found.sources.as_ref())?;
            let setlist: Option<Setlist> = parse(found.setlist.as_ref())?;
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
            fresh.push((&found.item, stamp, serde_json::to_string(&lines)?));
        }
        let ids: HashSet<&String> = stored.iter().map(|found| &found.item).collect();
        let gone: Vec<&String> = known.keys().filter(|key| !ids.contains(key)).collect();
        if fresh.is_empty() && gone.is_empty() {
            return Ok(());
        }
        let tx = self.write()?;
        for key in gone {
            tx.execute("DELETE FROM setlist_lines WHERE item = ?1", [key])?;
        }
        for (key, stamp, lines) in fresh {
            tx.execute(
                "INSERT INTO setlist_lines (item, stamp, lines) VALUES (?1, ?2, ?3)
                 ON CONFLICT (item) DO UPDATE SET stamp = excluded.stamp, lines = excluded.lines",
                params![key, stamp, lines],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// Every item's song lines as last derived.
    pub fn song_lines(&self) -> Result<BTreeMap<ItemId, Vec<SongLine>>> {
        let mut statement = self.db.prepare("SELECT item, lines FROM setlist_lines")?;
        let mut rows = statement.query([])?;
        let mut found = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let item: ItemId = row.get::<_, String>(0)?.parse()?;
            found.insert(item, serde_json::from_str(&row.get::<_, String>(1)?)?);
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
        let channels = self.channels()?;
        let Some(channel) = channels.get(&owner.parse()?) else {
            return Ok(HashSet::new());
        };
        let mut sung: Vec<(Item, Vec<SongLine>)> = {
            let mut statement = self.db.prepare_cached(
                "SELECT i.record, l.lines FROM setlist_lines l JOIN items i ON i.id = l.item
                 WHERE i.owner = ?1",
            )?;
            let mut rows = statement.query([&owner])?;
            let mut found = Vec::new();
            while let Some(row) = rows.next()? {
                found.push((
                    serde_json::from_str(&row.get::<_, String>(0)?)?,
                    serde_json::from_str(&row.get::<_, String>(1)?)?,
                ));
            }
            found
        };
        let dates = self.dates()?;
        broadcast_order(channel, &mut sung, &dates);
        let mut seen = HashSet::new();
        for (earlier, lines) in &sung {
            let mut first = HashSet::new();
            for line in lines {
                let mut new = false;
                for song in line.distinct() {
                    new |= seen.insert(song.key.clone());
                }
                if new {
                    first.insert(line.key.clone());
                }
            }
            if earlier.id() == item {
                return Ok(first);
            }
        }
        Ok(HashSet::new())
    }
}

/// Sorts the channel's items oldest first, undated ones last.
fn broadcast_order(channel: &ChannelEntry, sung: &mut [(Item, Vec<SongLine>)], dates: &Dates) {
    order::sort_newest_first(&channel.record, sung, |(item, _)| item, dates);
    sung.reverse();
    let dated = |item: &Item| (dates.of(item)).is_some_and(|date| order::earliest(&date).is_some());
    // Stable, so each part keeps its order.
    sung.sort_by_key(|(item, _)| !dated(item));
}

#[cfg(test)]
#[path = "songs_tests.rs"]
mod tests;
