//! Which items YouTube files under gaming, as each one's `info.json` says. Disposable: an item
//! whose newest `info.json` has another name is read again.

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use super::{Result, Transaction, Workspace};
use crate::archive::ItemId;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS infos (
        item TEXT PRIMARY KEY, file TEXT NOT NULL, gaming INTEGER NOT NULL
    ) STRICT;
";

/// Forgets items that left the catalog.
pub(super) fn rebuild(tx: &Transaction) -> Result<()> {
    tx.execute(
        "DELETE FROM infos WHERE item NOT IN (SELECT id FROM items)",
        [],
    )?;
    Ok(())
}

impl Workspace {
    pub(crate) fn gaming(&self) -> Result<HashSet<ItemId>> {
        let mut statement = (self.db).prepare_cached("SELECT item FROM infos WHERE gaming")?;
        let mut rows = statement.query([])?;
        let mut found = HashSet::new();
        while let Some(row) = rows.next()? {
            found.insert(row.get::<_, String>(0)?.parse()?);
        }
        Ok(found)
    }

    /// The name of the `info.json` last read for each item.
    pub(crate) fn info_files(&self) -> Result<HashMap<ItemId, String>> {
        let mut statement = self.db.prepare_cached("SELECT item, file FROM infos")?;
        let mut rows = statement.query([])?;
        let mut found = HashMap::new();
        while let Some(row) = rows.next()? {
            found.insert(row.get::<_, String>(0)?.parse()?, row.get(1)?);
        }
        Ok(found)
    }

    pub(crate) fn save_info(&mut self, item: ItemId, file: &str, gaming: bool) -> Result<()> {
        self.db.execute(
            "INSERT INTO infos (item, file, gaming) VALUES (?1, ?2, ?3)
             ON CONFLICT (item) DO UPDATE SET file = excluded.file, gaming = excluded.gaming",
            params![item.to_string(), file, gaming],
        )?;
        Ok(())
    }
}
