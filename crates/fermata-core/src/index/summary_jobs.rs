//! A successful transcription is the only source of automatic demand. Keep spent
//! requests so a later transcription never retries a cancelled or failed run.
use super::{Result, Workspace};
use crate::archive::{Archive, ItemId, VersionId};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS summary_jobs (
        item TEXT PRIMARY KEY,
        manual INTEGER NOT NULL,
        regenerate INTEGER NOT NULL,
        state TEXT NOT NULL,
        queued INTEGER NOT NULL
    ) STRICT;
";

const SETTING: &str = "automatic_summary";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SummaryRequest {
    pub item: ItemId,
    pub manual: bool,
    pub regenerate: bool,
    /// Microseconds since the Unix epoch.
    pub queued: i64,
}

impl Workspace {
    pub fn automatic_summary(&self) -> Result<bool> {
        Ok(self.setting(SETTING)?.as_deref() != Some("off"))
    }

    pub fn set_automatic_summary(&mut self, on: bool) -> Result<()> {
        self.atomically(|workspace| {
            workspace.set_setting(SETTING, if on { "on" } else { "off" })?;
            if !on {
                workspace.drop_automatic_summaries()?;
            }
            Ok(())
        })
    }

    pub(super) fn drop_automatic_summaries(&mut self) -> Result<()> {
        self.db.execute(
            "DELETE FROM summary_jobs WHERE NOT manual AND state = 'queued'",
            [],
        )?;
        Ok(())
    }

    /// Call once on launch, before any run can start. Quitting leaves a running request.
    pub fn resume_summaries(&mut self, accepted: bool) -> Result<()> {
        self.atomically(|workspace| {
            workspace.db.execute(
                "UPDATE summary_jobs SET state = 'queued' WHERE state = 'running'",
                [],
            )?;
            if !(accepted && workspace.automation()? && workspace.automatic_summary()?) {
                workspace.drop_automatic_summaries()?;
            }
            Ok(())
        })
    }

    /// Called under the Archive lock after either kind of transcription succeeds.
    pub fn summary_due(&mut self, archive: &Archive, item: ItemId, input: VersionId) -> Result<()> {
        let current = archive
            .catalog()
            .items
            .get(&item)
            .and_then(|entry| entry.record.representative());
        if self.automation()?
            && self.automatic_summary()?
            && current.is_some_and(|version| version.id == input)
            && matches!(archive.read_summary(item, &[]), Ok(None))
        {
            // Silence or skipped singing can produce a successful empty transcript.
            // Keep demand when the person's edits or a caption file still supply text.
            self.db.execute(
                "INSERT INTO summary_jobs
                 SELECT item, 0, 0, 'queued', ?2 FROM transcripts
                 WHERE item = ?1 AND (fermata OR captions != '[]')
                 ON CONFLICT DO NOTHING",
                params![item.to_string(), Timestamp::now().as_microsecond()],
            )?;
        }
        Ok(())
    }

    pub fn request_summary(&mut self, item: ItemId, regenerate: bool) -> Result<bool> {
        Ok(self.db.execute(
            "INSERT INTO summary_jobs VALUES (?1, 1, ?2, 'queued', ?3)
             ON CONFLICT (item) DO UPDATE SET manual = 1, regenerate = ?2, state = 'queued', queued = ?3
             WHERE state = 'spent' OR (state = 'queued' AND NOT manual)",
            params![item.to_string(), regenerate, Timestamp::now().as_microsecond()],
        )? == 1)
    }

    pub fn pending_summaries(&self) -> Result<Vec<SummaryRequest>> {
        self.summary_requests(true)
    }

    /// The lane must not select a running row, even if a previous finish failed to write.
    pub fn queued_summaries(&self) -> Result<Vec<SummaryRequest>> {
        self.summary_requests(false)
    }

    fn summary_requests(&self, include_running: bool) -> Result<Vec<SummaryRequest>> {
        let mut statement = self.db.prepare_cached(
            "SELECT item, manual, regenerate, queued FROM summary_jobs
             WHERE state = 'queued' OR (?1 AND state = 'running')
             ORDER BY manual DESC, queued, item",
        )?;
        let rows = statement.query_map([include_running], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
            ))
        })?;
        rows.map(|row| {
            let (item, manual, regenerate, queued) = row?;
            Ok(SummaryRequest {
                item: item.parse()?,
                manual,
                regenerate,
                queued,
            })
        })
        .collect()
    }

    pub fn claim_summary(&mut self, request: SummaryRequest) -> Result<bool> {
        Ok(self.db.execute(
            "UPDATE summary_jobs SET state = 'running'
             WHERE item = ?1 AND manual = ?2 AND queued = ?3 AND state = 'queued'",
            params![request.item.to_string(), request.manual, request.queued],
        )? == 1)
    }

    /// Return the request that was spent, including its replacement permission for retry.
    pub fn end_summary(&mut self, item: ItemId) -> Result<Option<SummaryRequest>> {
        Ok(self
            .db
            .query_row(
                "UPDATE summary_jobs SET state = 'spent' WHERE item = ?1 AND state != 'spent'
             RETURNING manual, regenerate, queued",
                [item.to_string()],
                |row| {
                    Ok(SummaryRequest {
                        item,
                        manual: row.get(0)?,
                        regenerate: row.get(1)?,
                        queued: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }
}
