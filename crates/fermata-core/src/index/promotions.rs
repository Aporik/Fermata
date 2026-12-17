//! Rows of live items' promotions. [`crate::promotion`] decides what they hold.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::archive::ItemId;
use crate::promotion::Progress;

impl Workspace {
    pub fn promotion(&self, item: ItemId) -> Result<Option<Progress>> {
        let record: Option<String> = self
            .db
            .query_row(
                "SELECT record FROM promotions WHERE item = ?1",
                [item.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(record
            .map(|record| serde_json::from_str(&record))
            .transpose()?)
    }

    /// Every promotion, settled or not, in no particular order.
    pub fn promotions(&self) -> Result<Vec<Progress>> {
        let mut statement = self.db.prepare("SELECT record FROM promotions")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut promotions = Vec::new();
        for record in rows {
            promotions.push(serde_json::from_str(&record?)?);
        }
        Ok(promotions)
    }

    pub(crate) fn put_promotion(&mut self, progress: &Progress) -> Result<()> {
        self.db.execute(
            "INSERT INTO promotions (item, record, probe) VALUES (?1, ?2, ?3)
             ON CONFLICT (item) DO UPDATE SET record = excluded.record, probe = excluded.probe",
            params![
                progress.item.to_string(),
                serde_json::to_string(progress)?,
                progress.probe.map(|at| at.to_string()),
            ],
        )?;
        Ok(())
    }

    /// Each promotion's next watch page probe: the item, its YouTube video ID, and when.
    pub(crate) fn probes(&self) -> Result<Vec<(ItemId, String, Timestamp)>> {
        let mut statement = self
            .db
            .prepare("SELECT record FROM promotions WHERE probe IS NOT NULL")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut probes = Vec::new();
        for record in rows {
            let progress: Progress = serde_json::from_str(&record?)?;
            if let Some(at) = progress.probe {
                probes.push((progress.item, progress.video, at));
            }
        }
        Ok(probes)
    }
}
