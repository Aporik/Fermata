//! The local Workspace database. It belongs on a local disk, outside the Archive.
//!
//! `settings` holds user data. Every other table mirrors one Archive and can be rebuilt from it.

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::archive::{ArchiveId, Catalog, ChannelEntry, ChannelId, ItemEntry, ItemId};

const SCHEMA_VERSION: i64 = 1;
const SCHEMA: &str = "
    CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
    CREATE TABLE indexed_archive (id TEXT NOT NULL) STRICT;
    CREATE TABLE channels (
        id TEXT PRIMARY KEY,
        folder TEXT NOT NULL,
        record TEXT NOT NULL
    ) STRICT;
    CREATE TABLE items (
        id TEXT PRIMARY KEY,
        owner TEXT NOT NULL REFERENCES channels (id),
        folder TEXT NOT NULL,
        record TEXT NOT NULL,
        missing TEXT NOT NULL
    ) STRICT;
";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
    #[error("the Workspace uses schema {0}, which this version cannot open")]
    UnsupportedSchema(i64),
    #[error("the Workspace does not index this Archive")]
    DifferentArchive,
    #[error("the index contains an unreadable row: {0}")]
    InvalidRow(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Settings and the rebuildable index of one Archive. Readable while the Archive is disconnected.
pub struct Workspace {
    db: Connection,
}

impl Workspace {
    /// Opens or creates the database file. Its folder must exist.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.pragma_update(None, "foreign_keys", true)?;
        // A save that gives up here is repaired by the next one, so a long wait gains nothing.
        db.busy_timeout(Duration::from_secs(1))?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match tx.pragma_query_value(None, "user_version", |row| row.get(0))? {
            0 => {
                tx.execute_batch(SCHEMA)?;
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            SCHEMA_VERSION => {}
            other => return Err(Error::UnsupportedSchema(other)),
        }
        tx.commit()?;
        Ok(Self { db })
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn channels(&self) -> Result<BTreeMap<ChannelId, ChannelEntry>> {
        let mut statement = self.db.prepare("SELECT folder, record FROM channels")?;
        let mut rows = statement.query([])?;
        let mut channels = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let entry = ChannelEntry {
                folder: row.get(0)?,
                record: serde_json::from_str(&row.get::<_, String>(1)?)?,
            };
            channels.insert(entry.record.id(), entry);
        }
        Ok(channels)
    }

    pub fn items(&self) -> Result<BTreeMap<ItemId, ItemEntry>> {
        let mut statement = self
            .db
            .prepare("SELECT owner, folder, record, missing FROM items")?;
        let mut rows = statement.query([])?;
        let mut items = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let entry = ItemEntry {
                owner: serde_json::from_value(row.get::<_, String>(0)?.into())?,
                folder: row.get(1)?,
                record: serde_json::from_str(&row.get::<_, String>(2)?)?,
                missing: serde_json::from_str(&row.get::<_, String>(3)?)?,
            };
            items.insert(entry.record.id(), entry);
        }
        Ok(items)
    }

    pub(crate) fn rebuild(&mut self, archive: ArchiveId, catalog: &Catalog) -> Result<()> {
        let tx = self.write()?;
        match indexed_archive(&tx)? {
            Some(id) if id != archive.to_string() => return Err(Error::DifferentArchive),
            Some(_) => {}
            None => {
                let id = archive.to_string();
                tx.execute("INSERT INTO indexed_archive (id) VALUES (?1)", [id])?;
            }
        }
        tx.execute("DELETE FROM items", [])?;
        tx.execute("DELETE FROM channels", [])?;
        for entry in catalog.channels.values() {
            put_channel(&tx, entry)?;
        }
        for entry in catalog.items.values() {
            put_item(&tx, entry)?;
        }
        Ok(tx.commit()?)
    }

    pub(crate) fn save_channel(&mut self, archive: ArchiveId, entry: &ChannelEntry) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_channel(&tx, entry)?;
        Ok(tx.commit()?)
    }

    pub(crate) fn save_item(&mut self, archive: ArchiveId, entry: &ItemEntry) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_item(&tx, entry)?;
        Ok(tx.commit()?)
    }

    fn write(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }
}

fn indexed_archive(tx: &Transaction) -> Result<Option<String>> {
    Ok(tx
        .query_row("SELECT id FROM indexed_archive", [], |row| row.get(0))
        .optional()?)
}

fn require_archive(tx: &Transaction, archive: ArchiveId) -> Result<()> {
    if indexed_archive(tx)? == Some(archive.to_string()) {
        Ok(())
    } else {
        Err(Error::DifferentArchive)
    }
}

fn put_channel(tx: &Transaction, entry: &ChannelEntry) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO channels (id, folder, record) VALUES (?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE SET folder = excluded.folder, record = excluded.record",
    )?
    .execute(params![
        entry.record.id().to_string(),
        entry.folder,
        serde_json::to_string(&entry.record)?,
    ])?;
    Ok(())
}

fn put_item(tx: &Transaction, entry: &ItemEntry) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO items (id, owner, folder, record, missing) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET owner = excluded.owner, folder = excluded.folder,
             record = excluded.record, missing = excluded.missing",
    )?
    .execute(params![
        entry.record.id().to_string(),
        entry.owner.to_string(),
        entry.folder,
        serde_json::to_string(&entry.record)?,
        serde_json::to_string(&entry.missing)?,
    ])?;
    Ok(())
}
