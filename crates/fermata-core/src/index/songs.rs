//! Visible song lines of each item's shown setlist, derived with the catalog and kept until the
//! records or the catalog change. Search and first performances read them.

use std::collections::{BTreeMap, HashSet};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Result, Workspace};
use crate::archive::order::{self, Dates};
use crate::archive::{ChannelEntry, ItemEntry, ItemId};
use crate::music::{self, Catalog, RowKey, Song};

/// Added by schema 16. Disposable: a row whose stamp differs is derived again.
pub(super) const SCHEMA: &str = "
    CREATE TABLE setlist_lines (item TEXT PRIMARY KEY, stamp TEXT NOT NULL, lines TEXT NOT NULL)
    STRICT;
";

/// One visible song line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SongLine {
    pub key: RowKey,
    /// On the item's clock, where placed.
    pub start: Option<f64>,
    pub raw: String,
    pub songs: Vec<Song>,
    /// One per song, for first performances.
    pub keys: Vec<String>,
}

fn stamp(catalog: &str, entry: &ItemEntry, records: [Option<&String>; 2]) -> String {
    let mut hash = Sha256::new();
    let item = serde_json::to_string(&entry.record).unwrap_or_default();
    for part in [
        Some(&catalog.to_owned()),
        Some(&item),
        records[0],
        records[1],
    ] {
        let part = part.map_or("", String::as_str);
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

impl Workspace {
    /// Derives the lines of items whose records, media or catalog changed since. `stamp` names
    /// the catalog's contents.
    pub fn refresh_song_lines(&mut self, catalog: &dyn Catalog, stamp_of: &str) -> Result<()> {
        let music = self.music()?;
        let items = self.items()?;
        let raw = |kind: &str| -> Result<BTreeMap<String, String>> {
            let mut statement = self
                .db
                .prepare_cached("SELECT id, record FROM music WHERE kind = ?1")?;
            let rows = statement.query_map([kind], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let (sources_json, setlists_json) = (raw("sources")?, raw("setlist")?);
        let known: BTreeMap<String, String> = {
            let mut statement = self.db.prepare("SELECT item, stamp FROM setlist_lines")?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let ids: std::collections::BTreeSet<ItemId> = (music.sources.keys())
            .chain(music.setlists.keys())
            .copied()
            .filter(|id| items.contains_key(id))
            .collect();
        let mut fresh = Vec::new();
        for id in &ids {
            let key = id.to_string();
            let records = [sources_json.get(&key), setlists_json.get(&key)];
            let stamp = stamp(stamp_of, &items[id], records);
            if known.get(&key) == Some(&stamp) {
                continue;
            }
            let view = music::view(
                &items[id].record,
                music.sources.get(id),
                music.setlists.get(id),
                catalog,
            )?;
            let lines: Vec<SongLine> = (view.rows.iter())
                .filter(|row| row.visible_song())
                .map(|row| SongLine {
                    key: row.key.clone(),
                    start: row.start.and_then(|time| time.at),
                    raw: row.raw.clone(),
                    songs: row.songs.clone(),
                    keys: row.song_keys(),
                })
                .collect();
            fresh.push((key, stamp, serde_json::to_string(&lines)?));
        }
        let gone: Vec<&String> = (known.keys())
            .filter(|key| key.parse().is_ok_and(|id: ItemId| !ids.contains(&id)))
            .collect();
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

    /// The item's lines that hold a song its channel sings for the first time, in broadcast
    /// order. An undated broadcast goes last.
    pub fn first_performances(&self, item: ItemId) -> Result<HashSet<RowKey>> {
        let items = self.items()?;
        let Some(entry) = items.get(&item) else {
            return Ok(HashSet::new());
        };
        let channels = self.channels()?;
        let Some(channel) = channels.get(&entry.owner) else {
            return Ok(HashSet::new());
        };
        let lines = self.song_lines()?;
        let dates = self.dates()?;
        let mut seen = HashSet::new();
        for earlier in broadcast_order(channel, &items, &lines, &dates) {
            let mut first = HashSet::new();
            for line in &lines[&earlier.record.id()] {
                let mut new = false;
                for key in &line.keys {
                    new |= seen.insert(key.clone());
                }
                if new {
                    first.insert(line.key.clone());
                }
            }
            if earlier.record.id() == item {
                return Ok(first);
            }
        }
        Ok(HashSet::new())
    }
}

/// The channel's items that have lines, oldest first.
fn broadcast_order<'a>(
    channel: &ChannelEntry,
    items: &'a BTreeMap<ItemId, ItemEntry>,
    lines: &BTreeMap<ItemId, Vec<SongLine>>,
    dates: &Dates,
) -> Vec<&'a ItemEntry> {
    let owner = channel.record.id();
    let mut found: Vec<&ItemEntry> = (lines.keys())
        .filter_map(|id| items.get(id))
        .filter(|entry| entry.owner == owner)
        .collect();
    order::sort_newest_first(&channel.record, &mut found, |entry| &entry.record, dates);
    let (dated, undated): (Vec<_>, Vec<_>) = (found.into_iter().rev()).partition(|entry| {
        (dates.of(&entry.record)).is_some_and(|date| order::earliest(&date).is_some())
    });
    dated.into_iter().chain(undated).collect()
}

#[cfg(test)]
#[path = "songs_tests.rs"]
mod tests;
