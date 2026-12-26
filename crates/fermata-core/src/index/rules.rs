//! Rows of rules and batches, and which new items wait for a rule. [`crate::rules`] decides
//! what they hold.

use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::archive::{ChannelId, ItemId};
use crate::rules::{Batch, BatchId, Rule, RuleId};

/// The setting that holds whether automation is on: `on`, or anything else for off.
const AUTOMATION: &str = "automation";

impl Workspace {
    /// Whether Fermata polls and queues by itself. A fresh Workspace starts with it off.
    pub fn automation(&self) -> Result<bool> {
        Ok(self.setting(AUTOMATION)?.is_some_and(|value| value == "on"))
    }

    /// Turning automation off also drops every item that waits for a rule, so time spent off
    /// queues nothing later.
    pub fn set_automation(&mut self, on: bool) -> Result<()> {
        self.atomically(|workspace| {
            workspace.set_setting(AUTOMATION, if on { "on" } else { "off" })?;
            if !on {
                workspace.drop_automatic_transcripts()?;
                workspace.drop_automatic_summaries()?;
                workspace
                    .db
                    .execute("UPDATE discoveries SET pending = 0 WHERE pending", [])?;
            }
            Ok(())
        })
    }

    /// New items that wait for their channel's rules, oldest first.
    pub(crate) fn pending_discoveries(&self) -> Result<Vec<ItemId>> {
        let mut statement = self
            .db
            .prepare("SELECT item FROM discoveries WHERE pending ORDER BY first_seen, item")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(row?.parse()?)).collect()
    }

    pub(crate) fn settle_discovery(&mut self, item: ItemId) -> Result<()> {
        self.db.execute(
            "UPDATE discoveries SET pending = 0 WHERE item = ?1",
            [item.to_string()],
        )?;
        Ok(())
    }

    pub(crate) fn playlist_rules(&self) -> Result<Vec<Rule>> {
        let mut statement=self.db.prepare("SELECT record FROM rules WHERE json_array_length(record, '$.condition.playlists') > 0 ORDER BY position, id")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|record| Ok(serde_json::from_str(&record?)?))
            .collect()
    }

    /// The rules of `channel`, first first.
    pub fn rules(&self, channel: ChannelId) -> Result<Vec<Rule>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT record FROM rules WHERE channel = ?1 ORDER BY position")?;
        let rows = statement.query_map([channel.to_string()], |row| row.get::<_, String>(0))?;
        rows.map(|record| Ok(serde_json::from_str(&record?)?))
            .collect()
    }

    /// Replaces the rules of `channel` with `rules`, in their order. A rule whose ID is 0 or
    /// unknown gets a new ID, which this writes into it.
    pub fn set_rules(&mut self, channel: ChannelId, rules: &mut [Rule]) -> Result<()> {
        self.atomically(|workspace| {
            let channel = channel.to_string();
            let mut kept = Vec::new();
            for (position, rule) in rules.iter_mut().enumerate() {
                let position = i64::try_from(position).expect("fewer rules than i64::MAX");
                let known = workspace
                    .db
                    .prepare_cached("SELECT 1 FROM rules WHERE id = ?1 AND channel = ?2")?
                    .exists(params![rule.id.0, channel])?;
                if !known {
                    workspace.db.execute(
                        "INSERT INTO rules (channel, position, record) VALUES (?1, ?2, '')",
                        params![channel, position],
                    )?;
                    rule.id = RuleId(workspace.db.last_insert_rowid());
                }
                workspace.db.execute(
                    "UPDATE rules SET position = ?2, record = ?3 WHERE id = ?1",
                    params![rule.id.0, position, serde_json::to_string(rule)?],
                )?;
                kept.push(rule.id.0);
            }
            workspace.db.execute(
                "DELETE FROM rules WHERE channel = ?1
                 AND id NOT IN (SELECT value FROM json_each(?2))",
                params![channel, serde_json::to_string(&kept)?],
            )?;
            Ok(())
        })
    }

    /// The batches of `channel`, newest first.
    pub fn batches(&self, channel: ChannelId) -> Result<Vec<Batch>> {
        let mut statement = self
            .db
            .prepare("SELECT record FROM batches WHERE channel = ?1 ORDER BY id DESC")?;
        let rows = statement.query_map([channel.to_string()], |row| row.get::<_, String>(0))?;
        rows.map(|record| Ok(serde_json::from_str(&record?)?))
            .collect()
    }

    pub fn batch(&self, id: BatchId) -> Result<Option<Batch>> {
        let record: Option<String> = self
            .db
            .query_row("SELECT record FROM batches WHERE id = ?1", [id.0], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(record
            .map(|record| serde_json::from_str(&record))
            .transpose()?)
    }

    /// Stores `batch` under a new ID, which this writes into it.
    pub(crate) fn insert_batch(&mut self, batch: &mut Batch) -> Result<()> {
        self.db.execute(
            "INSERT INTO batches (channel, record) VALUES (?1, '')",
            [batch.channel.to_string()],
        )?;
        batch.id = BatchId(self.db.last_insert_rowid());
        self.update_batch(batch)
    }

    /// Stores `batch` over the one with its ID.
    pub(crate) fn update_batch(&mut self, batch: &Batch) -> Result<()> {
        self.db.execute(
            "UPDATE batches SET record = ?2 WHERE id = ?1",
            params![batch.id.0, serde_json::to_string(batch)?],
        )?;
        Ok(())
    }

    /// The oldest batch that still reads a playlist.
    pub fn reading_batch(&self) -> Result<Option<Batch>> {
        let record: Option<String> = self
            .db
            .query_row(
                "SELECT record FROM batches WHERE json_array_length(record, '$.reading') > 0
                 ORDER BY id LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(record
            .map(|record| serde_json::from_str(&record))
            .transpose()?)
    }

    /// Forgets `batch`. Its jobs stay.
    pub fn remove_batch(&mut self, id: BatchId) -> Result<()> {
        self.db
            .execute("DELETE FROM batches WHERE id = ?1", [id.0])?;
        Ok(())
    }
}
