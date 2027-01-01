//! The local Workspace database. It belongs on a local disk, outside the Archive.
//!
//! Settings, subscriptions, scan completion, discoveries, broadcast times, watched sources, jobs,
//! promotions, setlist checks, rules, batches, resume positions, loudness, screenshot links, audio
//! analyses, derived song lines, and the names and playlists of linked sources survive index
//! rebuilds. Cached caption cues, and the channel memory built from them, survive while their
//! stamps do. Saved translations stay until newer ones replace them, and captions fetched for the
//! memory of an item without any stay while the item does. So do asks for recognition, and the
//! captions that it made stay while their version is in the item or its trash.
//! Channels, items, user work, collections, music, posts, and playlists are copies of Archive
//! records that a rebuild replaces. A rebuild leaves the scanned item folders to the scans.

mod captions;
mod channel_playlists;
mod detection;
mod infos;
pub use detection::{AudioInput, AudioResult, AudioResults};
mod jobs;
mod marks;
mod memory;
mod monitor;
mod music;
mod playback;
pub(crate) use marks::Seen;
pub use memory::{
    ChannelMemory, ChannelTerm, ItemMemory, MemoryEmbeddingState, MemoryItem, MemorySearch,
    MemoryTexts, StreamMemory, StreamMoment, TermAppearance,
};
pub use playback::{ItemFacts, length, resume_at};
pub mod posts;
mod promotions;
#[cfg(test)]
mod rebuild_tests;
mod recognized;
mod records;
pub(crate) mod rooms;
mod rules;
mod scanned_folders;
mod screenshots;
pub(crate) use infos::Info;
pub(crate) use scanned_folders::{ScanChanges, ScannedFolder};
pub use screenshots::{Moment, Screenshot};
mod setlists;
mod songs;
mod source_names;
#[cfg(test)]
mod tests;
mod translations;
mod watch_modes;
pub use watch_modes::{CaptionMode, ChatMode, WatchModes};

use jiff::Timestamp;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Deref;
use std::path::Path;
use std::time::Duration;

use rusqlite::{
    Connection, OptionalExtension, Row, Savepoint, TransactionBehavior, params, params_from_iter,
};

pub use channel_playlists::ChannelPlaylist;
pub use songs::{FreshLines, SongLine, StaleLines};
pub use source_names::SourceName;

use crate::archive::{
    ArchiveId, Catalog, ChannelEntry, ChannelId, Collection, CollectionId, ItemEntry, ItemId,
    Provider, RecordError, SourceId, UserWork,
};

const SCHEMA_VERSION: i64 = 40;
/// Added by schema 10.
const PLAYBACK: &str = "
    CREATE TABLE positions (item TEXT PRIMARY KEY, seconds REAL NOT NULL) STRICT;
    CREATE TABLE loudness (version TEXT PRIMARY KEY, lufs REAL) STRICT;
";
/// Added by schema 9. The next rebuild fills them.
const USER_WORK: &str = "
    CREATE TABLE user_work (item TEXT PRIMARY KEY, record TEXT NOT NULL) STRICT;
    CREATE TABLE collections (id TEXT PRIMARY KEY, record TEXT NOT NULL) STRICT;
";
/// Added by schema 7.
const PROMOTIONS: &str = "
    CREATE TABLE promotions (
        item TEXT PRIMARY KEY,
        record TEXT NOT NULL,
        probe TEXT
    ) STRICT;
";
const SCHEMA: &str = "
    CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
    CREATE TABLE subscriptions (channel TEXT PRIMARY KEY, subscribed_at TEXT NOT NULL) STRICT;
    CREATE TABLE scanned_sources (
        provider TEXT NOT NULL, source_id TEXT NOT NULL, completed_at TEXT NOT NULL,
        PRIMARY KEY (provider, source_id)
    ) STRICT;
    CREATE TABLE indexed_archive (id TEXT NOT NULL) STRICT;
    CREATE TABLE discoveries (
        item TEXT PRIMARY KEY,
        channel TEXT NOT NULL,
        class TEXT NOT NULL,
        first_seen TEXT NOT NULL,
        broadcast TEXT,
        pending INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE INDEX pending_discoveries ON discoveries (item) WHERE pending;
    CREATE TABLE rules (
        id INTEGER PRIMARY KEY,
        channel TEXT NOT NULL,
        position INTEGER NOT NULL,
        record TEXT NOT NULL
    ) STRICT;
    CREATE TABLE batches (
        id INTEGER PRIMARY KEY,
        channel TEXT NOT NULL,
        record TEXT NOT NULL
    ) STRICT;
    CREATE TABLE watched_sources (
        provider TEXT NOT NULL,
        source_id TEXT NOT NULL,
        since TEXT NOT NULL,
        recent_at TEXT,
        feed TEXT,
        members_feed TEXT,
        PRIMARY KEY (provider, source_id)
    ) STRICT;
    CREATE TABLE jobs (
        id INTEGER PRIMARY KEY,
        item TEXT NOT NULL,
        purpose TEXT NOT NULL,
        record TEXT NOT NULL,
        state TEXT NOT NULL,
        at TEXT,
        UNIQUE (item, purpose)
    ) STRICT;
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

/// Added by schema 32. With the ID, finding the song lines of a channel reads no item.
const BY_OWNER: &str = "CREATE INDEX IF NOT EXISTS items_by_owner ON items (owner, id);";
/// What the provider calls an item. Schema 33 indexes it, and SQLite uses the index only for this
/// very expression. A record that is not JSON has none, so that a rebuild can still replace it.
const SOURCE: &str = "CASE WHEN json_valid(record) THEN record ->> '$.source.id' END";

const CHANNELS: &str = "SELECT id AS key, folder, record FROM channels";
const ITEMS: &str = "SELECT id AS key, owner, folder, record, missing FROM items";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
    #[error("the Workspace uses schema {0}, which this version cannot open")]
    UnsupportedSchema(i64),
    #[error("the Workspace does not index this Archive")]
    DifferentArchive,
    #[error("the index contains an unreadable row: {0}")]
    InvalidId(#[from] uuid::Error),
    #[error("the index contains an unreadable row: {0}")]
    InvalidRow(#[from] serde_json::Error),
    #[error("the index contains an unreadable row: {0}")]
    InvalidRecord(#[from] RecordError),
    #[error("the Workspace contains an unreadable time: {0}")]
    InvalidTime(#[from] jiff::Error),
    #[error("could not read the vectors of a channel's memory: {0}")]
    Vectors(#[source] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Settings, subscriptions, discoveries, jobs, rules, and the rebuildable index of one Archive.
/// Readable while the Archive is disconnected.
pub struct Workspace {
    db: Connection,
    /// `None` when any song line may be stale.
    checked: Option<songs::Checked>,
    song_line_checks: u64,
    song_lines_written: u64,
}

impl Workspace {
    /// Opens or creates the database file. Its folder must exist.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.pragma_update(None, "foreign_keys", true)?;
        // A save that gives up here is repaired by the next one, so a long wait gains nothing.
        db.busy_timeout(Duration::from_secs(1))?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => tx.execute_batch(SCHEMA)?,
            5..=SCHEMA_VERSION => {}
            other => return Err(Error::UnsupportedSchema(other)),
        }
        if version < 7 {
            tx.execute_batch(PROMOTIONS)?;
        }
        if matches!(version, 5..=7) {
            upgrade_jobs(&tx)?;
        }
        if version < 9 {
            tx.execute_batch(USER_WORK)?;
        }
        if version < 10 {
            tx.execute_batch(PLAYBACK)?;
        }
        if version < 11 {
            tx.execute_batch(records::SCHEMA)?;
        }
        if version < 12 {
            tx.execute_batch(posts::SCHEMA)?;
        }
        if version < 13 {
            tx.execute_batch(music::SCHEMA)?;
        }
        if version < 14 {
            tx.execute_batch(monitor::SCHEMA)?;
        }
        if version < 15 {
            tx.execute_batch(setlists::SCHEMA)?;
        }
        if version < 16 {
            tx.execute_batch(songs::SCHEMA)?;
        }
        if version < 17 {
            tx.execute_batch(detection::SCHEMA)?;
        }
        if version < 22 {
            tx.execute_batch(screenshots::SCHEMA)?;
        }
        if version < 23 {
            tx.execute_batch(translations::SCHEMA)?;
        }
        if version < 26 {
            tx.execute_batch(marks::SCHEMA)?;
        } else if version < 28 {
            tx.execute_batch(marks::TAB)?;
        }
        if version < 27 {
            tx.execute_batch(infos::SCHEMA)?;
            // Rows of Archive format 1 have no file names. The next opening indexes them again.
            tx.execute("DELETE FROM indexed_archive", [])?;
        }
        if version < 29 {
            tx.execute_batch(source_names::SCHEMA)?;
        }
        if version < 30 {
            tx.execute_batch(jobs::BY_STATE)?;
        }
        if version < 31 {
            tx.execute_batch(monitor::AIRING)?;
        }
        if version < 32 {
            tx.execute_batch(BY_OWNER)?;
            songs::upgrade(&tx)?;
        }
        if version < 33 {
            tx.execute_batch(&format!(
                "CREATE INDEX IF NOT EXISTS items_by_source ON items ({SOURCE});"
            ))?;
        }
        if version < 36 {
            tx.execute_batch(memory::REMOTE)?;
        }
        if version < 37 {
            tx.execute_batch(channel_playlists::SCHEMA)?;
        }
        if version < 38 {
            tx.execute_batch(rooms::SCHEMA)?;
        }
        if version < 39 {
            tx.execute_batch(
                "DROP TABLE IF EXISTS transcript_jobs;
                 DROP TABLE IF EXISTS summary_jobs;
                 DROP TABLE IF EXISTS transcript_grams;
                 DROP TABLE IF EXISTS transcript_segments;
                 DROP TABLE IF EXISTS transcripts;
                 DELETE FROM settings
                 WHERE key IN ('automatic_transcription', 'automatic_summary');",
            )?;
            tx.execute_batch(captions::SCHEMA)?;
            tx.execute_batch(scanned_folders::SCHEMA)?;
            tx.execute_batch(memory::SCHEMA)?;
        }
        if version < 40 {
            tx.execute_batch(recognized::SCHEMA)?;
        }
        if version != SCHEMA_VERSION {
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
        Ok(Self {
            db,
            checked: None,
            song_line_checks: 0,
            song_lines_written: 0,
        })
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

    pub fn subscribe(&mut self, channel: ChannelId, at: Timestamp) -> Result<()> {
        self.db.execute(
            "INSERT INTO subscriptions VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            [channel.to_string(), at.to_string()],
        )?;
        Ok(())
    }

    pub fn unsubscribe(&mut self, channel: ChannelId) -> Result<()> {
        self.db.execute(
            "DELETE FROM subscriptions WHERE channel = ?1",
            [channel.to_string()],
        )?;
        Ok(())
    }

    pub fn is_subscribed(&self, channel: ChannelId) -> Result<bool> {
        Ok(self
            .db
            .prepare("SELECT 1 FROM subscriptions WHERE channel = ?1")?
            .exists([channel.to_string()])?)
    }

    pub fn subscribed_channels(&self) -> Result<BTreeSet<ChannelId>> {
        let mut statement = self.db.prepare("SELECT channel FROM subscriptions")?;
        let mut rows = statement.query([])?;
        let mut ids = BTreeSet::new();
        while let Some(row) = rows.next()? {
            ids.insert(row.get::<_, String>(0)?.parse()?);
        }
        Ok(ids)
    }

    pub fn mark_source_scanned(&mut self, source: &SourceId, at: Timestamp) -> Result<()> {
        self.db.execute(
            "INSERT INTO scanned_sources VALUES (?1, ?2, ?3)
            ON CONFLICT (provider, source_id) DO UPDATE SET completed_at = excluded.completed_at",
            params![provider_key(source.provider), source.id, at.to_string()],
        )?;
        Ok(())
    }

    pub fn is_source_scanned(&self, source: &SourceId) -> Result<bool> {
        Ok(self
            .db
            .prepare("SELECT 1 FROM scanned_sources WHERE provider = ?1 AND source_id = ?2")?
            .exists([provider_key(source.provider), &source.id])?)
    }

    /// The Archive whose catalog the index holds.
    pub(crate) fn indexed_archive(&self) -> Result<Option<ArchiveId>> {
        let id: Option<String> = self
            .db
            .query_row("SELECT id FROM indexed_archive", [], |row| row.get(0))
            .optional()?;
        Ok(id.map(|id| id.parse()).transpose()?)
    }

    pub fn channels(&self) -> Result<BTreeMap<ChannelId, ChannelEntry>> {
        self.read_rows(CHANNELS, None, channel_entry)
    }

    /// The channels of `ids` that the index holds.
    pub fn channels_by_id(
        &self,
        ids: &BTreeSet<ChannelId>,
    ) -> Result<BTreeMap<ChannelId, ChannelEntry>> {
        self.read_rows(CHANNELS, Some(&serde_json::to_string(ids)?), channel_entry)
    }

    pub fn items(&self) -> Result<BTreeMap<ItemId, ItemEntry>> {
        self.read_rows(ITEMS, None, item_entry)
    }

    /// The items of `ids` that the index holds.
    pub fn items_by_id(&self, ids: &[ItemId]) -> Result<BTreeMap<ItemId, ItemEntry>> {
        self.read_rows(ITEMS, Some(&serde_json::to_string(ids)?), item_entry)
    }

    /// Every item whose provider knows it by one of `videos`. Two items can claim one video.
    pub(crate) fn items_by_source(&self, videos: &[&str]) -> Result<BTreeMap<ItemId, ItemEntry>> {
        let select = format!("SELECT {SOURCE} AS key, owner, folder, record, missing FROM items");
        self.read_rows(&select, Some(&serde_json::to_string(videos)?), item_entry)
    }

    /// The items of `channel`.
    pub fn items_of(&self, channel: ChannelId) -> Result<BTreeMap<ItemId, ItemEntry>> {
        (self.db.prepare(&format!("{ITEMS} WHERE owner = ?1"))?)
            .query_and_then([channel.to_string()], item_entry)?
            .collect()
    }

    /// Reads every row of `select`, or only those whose `key` is in the JSON list `asked`.
    fn read_rows<T, C: FromIterator<T>>(
        &self,
        select: &str,
        asked: Option<&str>,
        read: impl FnMut(&Row) -> Result<T>,
    ) -> Result<C> {
        // SQLite moves the condition into `select`, so it searches the tables by their keys.
        let narrowed = asked.map_or("", |_| "WHERE key IN (SELECT value FROM json_each(?1))");
        let mut statement = (self.db).prepare(&format!("SELECT * FROM ({select}) {narrowed}"))?;
        statement
            .query_and_then(params_from_iter(asked), read)?
            .collect()
    }

    /// The `user.json` of each indexed item that has one.
    pub fn user_work(&self) -> Result<BTreeMap<ItemId, UserWork>> {
        let mut statement = self.db.prepare("SELECT record FROM user_work")?;
        let mut rows = statement.query([])?;
        let mut found = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let work: UserWork = serde_json::from_str(&row.get::<_, String>(0)?)?;
            found.insert(work.item(), work);
        }
        Ok(found)
    }

    pub fn collections(&self) -> Result<BTreeMap<CollectionId, Collection>> {
        let mut statement = self.db.prepare("SELECT record FROM collections")?;
        let mut rows = statement.query([])?;
        let mut found = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let collection: Collection = serde_json::from_str(&row.get::<_, String>(0)?)?;
            found.insert(collection.id(), collection);
        }
        Ok(found)
    }

    /// Makes the index hold `catalog` alone. SQLite writes no page for a row that stays the same,
    /// so an unchanged Archive writes nothing.
    pub(crate) fn rebuild(&mut self, archive: ArchiveId, catalog: &Catalog) -> Result<()> {
        self.checked = None;
        let tx = self.write()?;
        match indexed_archive(&tx)? {
            Some(id) if id != archive.to_string() => return Err(Error::DifferentArchive),
            Some(_) => {}
            None => {
                let id = archive.to_string();
                tx.execute("INSERT INTO indexed_archive (id) VALUES (?1)", [id])?;
            }
        }
        records::rebuild(&tx, catalog)?;
        music::rebuild(&tx, &catalog.music)?;
        captions::rebuild(&tx, catalog)?;
        for entry in catalog.channels.values() {
            put_channel(&tx, entry)?;
        }
        for entry in catalog.items.values() {
            put_item(&tx, entry)?;
        }
        // An item may have moved out of a channel that is gone, so its new owner is stored first.
        prune(&tx, "items", "id", catalog.items.keys())?;
        prune(&tx, "channels", "id", catalog.channels.keys())?;
        memory::rebuild(&tx, catalog)?;
        recognized::rebuild(&tx, catalog)?;
        infos::rebuild(&tx)?;
        marks::rebuild(&tx)?;
        source_names::rebuild(&tx)?;
        channel_playlists::rebuild(&tx)?;
        for work in catalog.user_work.values() {
            put_user_work(&tx, work)?;
        }
        prune(&tx, "user_work", "item", catalog.user_work.keys())?;
        for collection in catalog.collections.values() {
            put_collection(&tx, collection)?;
        }
        prune(&tx, "collections", "id", catalog.collections.keys())?;
        Ok(tx.commit()?)
    }

    pub(crate) fn save_user_work(&mut self, archive: ArchiveId, work: &UserWork) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_user_work(&tx, work)?;
        Ok(tx.commit()?)
    }

    /// The items that the person hid.
    pub fn hidden(&self) -> Result<HashSet<ItemId>> {
        self.read_hidden(None)
    }

    /// Those of `items` that the person hid.
    pub fn hidden_of(&self, items: &[ItemId]) -> Result<HashSet<ItemId>> {
        self.read_hidden(Some(&serde_json::to_string(items)?))
    }

    fn read_hidden(&self, asked: Option<&str>) -> Result<HashSet<ItemId>> {
        let select = "SELECT item AS key FROM user_work WHERE record ->> '$.hidden'";
        self.read_rows(select, asked, |row| Ok(row.get::<_, String>(0)?.parse()?))
    }

    /// Whether [`Self::hidden`] holds `item`.
    pub fn is_hidden(&self, item: ItemId) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM user_work WHERE item = ?1 AND record ->> '$.hidden'")?
            .exists([item.to_string()])?)
    }

    pub(crate) fn remove_user_work(&mut self, archive: ArchiveId, item: ItemId) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        tx.execute("DELETE FROM user_work WHERE item = ?1", [item.to_string()])?;
        Ok(tx.commit()?)
    }

    pub(crate) fn save_collection(
        &mut self,
        archive: ArchiveId,
        collection: &Collection,
    ) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_collection(&tx, collection)?;
        Ok(tx.commit()?)
    }

    pub(crate) fn remove_collection(&mut self, archive: ArchiveId, id: CollectionId) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        tx.execute("DELETE FROM collections WHERE id = ?1", [id.to_string()])?;
        Ok(tx.commit()?)
    }

    pub(crate) fn save_channel(&mut self, archive: ArchiveId, entry: &ChannelEntry) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_channel(&tx, entry)?;
        Ok(tx.commit()?)
    }

    pub(crate) fn save_item(&mut self, archive: ArchiveId, entry: &ItemEntry) -> Result<()> {
        self.touch_song_lines(entry.record.id());
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_item(&tx, entry)?;
        Ok(tx.commit()?)
    }

    /// Runs `change` in one transaction, which rolls back when it or the commit fails. Not for use
    /// inside another transaction.
    pub(crate) fn atomically<T, E: From<Error>>(
        &mut self,
        change: impl FnOnce(&mut Self) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        self.db
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(Error::from)?;
        let result = change(self).and_then(|value| {
            self.db.execute_batch("COMMIT").map_err(Error::from)?;
            Ok(value)
        });
        if result.is_err() && self.in_transaction() {
            let _ = self.db.execute_batch("ROLLBACK");
        }
        result
    }

    /// Holds one read transaction until the result drops, so reads that follow one another take
    /// the file lock once. Not for use inside another transaction.
    pub(crate) fn read(&self) -> Result<rusqlite::Transaction<'_>> {
        Ok(self.db.unchecked_transaction()?)
    }

    /// Whether a surrounding [`Self::atomically`] can still commit.
    pub(crate) fn in_transaction(&self) -> bool {
        !self.db.is_autocommit()
    }

    /// Begins a write, which joins the transaction of a surrounding [`Self::atomically`].
    fn write(&mut self) -> Result<Transaction<'_>> {
        Ok(if self.in_transaction() {
            Transaction::Nested(self.db.savepoint()?)
        } else {
            let immediate = TransactionBehavior::Immediate;
            Transaction::Outermost(self.db.transaction_with_behavior(immediate)?)
        })
    }
}

/// One write, which rolls back unless it commits. The commit of a nested one lasts only once the
/// transaction around it commits.
enum Transaction<'a> {
    Outermost(rusqlite::Transaction<'a>),
    Nested(Savepoint<'a>),
}

impl Transaction<'_> {
    fn commit(self) -> rusqlite::Result<()> {
        match self {
            Self::Outermost(tx) => tx.commit(),
            Self::Nested(savepoint) => savepoint.commit(),
        }
    }
}

impl Deref for Transaction<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            Self::Outermost(tx) => tx,
            Self::Nested(savepoint) => savepoint,
        }
    }
}

/// Schema 8 reads job records that name the context of their next attempt and the sign-in of
/// their last one. Older jobs start anonymous, as each of their attempts did.
fn upgrade_jobs(tx: &Connection) -> Result<()> {
    let rows = tx
        .prepare("SELECT id, record FROM jobs")?
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, record) in rows {
        let mut record: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&record)?;
        record.insert("context".into(), "anonymous".into());
        record.insert("sign_in".into(), serde_json::Value::Null);
        tx.execute(
            "UPDATE jobs SET record = ?2 WHERE id = ?1",
            params![id, serde_json::to_string(&record)?],
        )?;
    }
    Ok(())
}

fn provider_key(provider: Provider) -> &'static str {
    match provider {
        Provider::Youtube => "youtube",
    }
}

fn channel_entry(row: &Row) -> Result<(ChannelId, ChannelEntry)> {
    let entry = ChannelEntry {
        folder: row.get(1)?,
        record: serde_json::from_str(&row.get::<_, String>(2)?)?,
        avatar: None,
    };
    Ok((entry.record.id(), entry))
}

fn item_entry(row: &Row) -> Result<(ItemId, ItemEntry)> {
    let entry = ItemEntry {
        owner: row.get::<_, String>(1)?.parse()?,
        folder: row.get(2)?,
        record: serde_json::from_str(&row.get::<_, String>(3)?)?,
        missing: serde_json::from_str(&row.get::<_, String>(4)?)?,
    };
    Ok((entry.record.id(), entry))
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

/// Deletes the rows of `table` whose `key` is not in `kept`.
fn prune<'a, K: ToString + 'a>(
    tx: &Transaction,
    table: &str,
    key: &str,
    kept: impl Iterator<Item = &'a K>,
) -> Result<()> {
    let kept: Vec<_> = kept.map(K::to_string).collect();
    // The inner SELECT reads the index of the keys alone. A DELETE on `key` would read every row.
    tx.execute(
        &format!(
            "DELETE FROM {table} WHERE rowid IN (
                 SELECT rowid FROM {table} WHERE {key} NOT IN (SELECT value FROM json_each(?1))
             )"
        ),
        [serde_json::to_string(&kept)?],
    )?;
    Ok(())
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
    // An update that sets `owner` writes its entry in `items_by_owner` even when it stays the same.
    tx.prepare_cached(
        "INSERT INTO items (id, owner, folder, record, missing) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET owner = excluded.owner, folder = excluded.folder,
             record = excluded.record, missing = excluded.missing
         WHERE (owner, folder, record, missing)
             <> (excluded.owner, excluded.folder, excluded.record, excluded.missing)",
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

fn put_user_work(tx: &Transaction, work: &UserWork) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO user_work (item, record) VALUES (?1, ?2)
         ON CONFLICT (item) DO UPDATE SET record = excluded.record",
    )?
    .execute([work.item().to_string(), serde_json::to_string(work)?])?;
    Ok(())
}

fn put_collection(tx: &Transaction, collection: &Collection) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO collections (id, record) VALUES (?1, ?2)
         ON CONFLICT (id) DO UPDATE SET record = excluded.record",
    )?
    .execute([
        collection.id().to_string(),
        serde_json::to_string(collection)?,
    ])?;
    Ok(())
}
