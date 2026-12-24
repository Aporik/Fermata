//! What each item's `info.json` says of its category, kind and audience. Disposable: an item whose newest
//! `info.json` has another name is read again.

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use super::{Result, Transaction, Workspace};
use crate::archive::{ItemId, Tab};

pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS infos;
    CREATE TABLE infos (
        item TEXT PRIMARY KEY, file TEXT NOT NULL, gaming INTEGER NOT NULL, tab TEXT,
        members INTEGER NOT NULL
    ) STRICT;
";

/// What an `info.json` tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Info {
    /// YouTube files the video under gaming.
    pub gaming: bool,
    pub tab: Option<Tab>,
    /// The video was for members only when it was saved.
    pub members: bool,
}

/// Forgets items that left the catalog.
pub(super) fn rebuild(tx: &Transaction) -> Result<()> {
    tx.execute(
        "DELETE FROM infos WHERE item NOT IN (SELECT id FROM items)",
        [],
    )?;
    Ok(())
}

impl Workspace {
    /// The items that YouTube files under gaming.
    pub(crate) fn gaming(&self) -> Result<HashSet<ItemId>> {
        self.read_gaming(None)
    }

    /// Those of `items` that YouTube files under gaming.
    pub(crate) fn gaming_of(&self, items: &[ItemId]) -> Result<HashSet<ItemId>> {
        self.read_gaming(Some(&serde_json::to_string(items)?))
    }

    fn read_gaming(&self, asked: Option<&str>) -> Result<HashSet<ItemId>> {
        let select = "SELECT item AS key FROM infos WHERE gaming";
        self.read_rows(select, asked, |row| Ok(row.get::<_, String>(0)?.parse()?))
    }

    /// The tab of one item, as [`Marks::tab`](super::Marks::tab) holds it.
    pub(crate) fn said_tab(&self, item: ItemId) -> Result<Option<Tab>> {
        let tab: Option<String> = self.db.query_row(
            "SELECT COALESCE(
                (SELECT tab FROM infos WHERE item = ?1), (SELECT tab FROM marks WHERE item = ?1)
             )",
            [item.to_string()],
            |row| row.get(0),
        )?;
        Ok(tab.map(|tab| serde_json::from_str(&tab)).transpose()?)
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

    pub(crate) fn save_info(&mut self, item: ItemId, file: &str, info: Info) -> Result<()> {
        let tab = info
            .tab
            .map(|tab| serde_json::to_string(&tab))
            .transpose()?;
        self.db.execute(
            "INSERT INTO infos (item, file, gaming, tab, members) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (item) DO UPDATE SET
                file = excluded.file, gaming = excluded.gaming, tab = excluded.tab,
                members = excluded.members",
            params![item.to_string(), file, info.gaming, tab, info.members],
        )?;
        Ok(())
    }
}
