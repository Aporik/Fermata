//! The `captions` cache: every cue of each item's caption files, as the Archive last held them.
//! Disposable: an item whose stamp differs is read again. Placement applies when the cues are read,
//! since it follows the item's record.

use rusqlite::{Connection, OptionalExtension, params};

use super::{BTreeMap, Catalog, Result, Transaction, Workspace, require_archive};
use crate::archive::{ArchiveId, CachedCaptions, ItemId};
use crate::captions::CaptionFile;

/// Added by schema 39.
pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS captions;
    CREATE TABLE captions (
        item TEXT PRIMARY KEY,
        stamp TEXT NOT NULL,
        files TEXT NOT NULL
    ) STRICT;
";

/// Drops the captions of items whose files changed or left the catalog since they were cached.
pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    for (item, stamp) in stamps(tx)? {
        if catalog.captions.get(&item) != Some(&stamp) {
            put(tx, item, None)?;
        }
    }
    Ok(())
}

fn stamps(db: &Connection) -> Result<BTreeMap<ItemId, String>> {
    db.prepare_cached("SELECT item, stamp FROM captions")?
        .query_and_then([], |row| {
            Ok((row.get::<_, String>(0)?.parse()?, row.get(1)?))
        })?
        .collect()
}

/// Makes the item's cached captions those of `read`, or drops them.
fn put(tx: &Transaction, item: ItemId, read: Option<&CachedCaptions>) -> Result<()> {
    let item = item.to_string();
    match read {
        Some(read) => tx
            .prepare_cached(
                "INSERT OR REPLACE INTO captions (item, stamp, files) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![
                item,
                read.stamp,
                serde_json::to_string(&read.files)?
            ])?,
        None => tx
            .prepare_cached("DELETE FROM captions WHERE item = ?1")?
            .execute([item])?,
    };
    Ok(())
}

impl Workspace {
    /// The stamp of each item's cached captions.
    pub(crate) fn caption_stamps(&self) -> Result<BTreeMap<ItemId, String>> {
        stamps(&self.db)
    }

    /// Makes the cached captions of each item those of what was read with it, or drops them, in
    /// one transaction.
    pub(crate) fn save_captions<'a>(
        &mut self,
        archive: ArchiveId,
        read: impl IntoIterator<Item = (ItemId, Option<&'a CachedCaptions>)>,
    ) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        for (item, read) in read {
            put(&tx, item, read)?;
        }
        Ok(tx.commit()?)
    }

    /// The item's caption files in its order, read without the Archive. Empty when the Archive
    /// held none that could be read.
    pub fn captions(&self, item: ItemId) -> Result<Vec<CaptionFile>> {
        let files: Option<String> = self
            .db
            .prepare_cached("SELECT files FROM captions WHERE item = ?1")?
            .query_row([item.to_string()], |row| row.get(0))
            .optional()?;
        Ok(files.map_or_else(|| Ok(Vec::new()), |files| serde_json::from_str(&files))?)
    }
}
