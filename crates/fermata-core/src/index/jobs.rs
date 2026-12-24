//! Rows of the job queue. [`crate::queue`] decides what they hold.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Rows, params};

use super::{Result, Workspace};
use crate::archive::ItemId;
use crate::queue::{Job, JobId, Purpose, State};

/// Added by schema 30. Ended jobs stay, so they outnumber the open ones that the runners read.
pub(super) const BY_STATE: &str =
    "CREATE INDEX IF NOT EXISTS jobs_by_state ON jobs (state, purpose);";

impl Workspace {
    pub fn job(&self, item: ItemId, purpose: Purpose) -> Result<Option<Job>> {
        let record: Option<String> = self
            .db
            .prepare_cached("SELECT record FROM jobs WHERE item = ?1 AND purpose = ?2")?
            .query_row(params![item.to_string(), purpose.as_str()], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(record
            .map(|record| serde_json::from_str(&record))
            .transpose()?)
    }

    /// Those of `items` that have a job for one of `purposes`, in any state.
    pub(crate) fn queued_among(
        &self,
        items: &[ItemId],
        purposes: &[Purpose],
    ) -> Result<HashSet<ItemId>> {
        let purposes: Vec<_> = purposes.iter().map(|purpose| purpose.as_str()).collect();
        let mut statement = self.db.prepare_cached(
            "SELECT asked.value FROM json_each(?1) AS asked WHERE EXISTS (
                 SELECT 1 FROM jobs WHERE item = asked.value
                 AND purpose IN (SELECT value FROM json_each(?2)))",
        )?;
        let asked = [
            serde_json::to_string(items)?,
            serde_json::to_string(&purposes)?,
        ];
        let rows = statement.query_map(asked, |row| row.get::<_, String>(0))?;
        rows.map(|item| Ok(item?.parse()?)).collect()
    }

    /// How many of `items` have a job for `purpose` in each state. An item named twice counts
    /// twice, and one without a job not at all.
    pub(crate) fn count_jobs(
        &self,
        items: &[ItemId],
        purpose: Purpose,
    ) -> Result<Vec<(State, u32)>> {
        let mut statement = self.db.prepare_cached(
            "SELECT jobs.state, count(*) FROM json_each(?1) AS asked
             JOIN jobs ON jobs.item = asked.value AND jobs.purpose = ?2 GROUP BY jobs.state",
        )?;
        let rows = statement.query_map(
            params![serde_json::to_string(items)?, purpose.as_str()],
            |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
        )?;
        rows.map(|row| {
            let (state, count) = row?;
            Ok((serde_json::from_value(state.into())?, count))
        })
        .collect()
    }

    /// Inserts `job` under a new ID, or replaces the job with its ID. A failure stores
    /// nothing and leaves `job` as it was.
    pub(crate) fn put_job(&mut self, job: &mut Job) -> Result<()> {
        let tx = self.write()?;
        let mut stored = job.clone();
        if stored.id == JobId::NEW {
            tx.execute(
                "INSERT INTO jobs (item, purpose, record, state) VALUES (?1, ?2, '', '')",
                params![stored.item.to_string(), stored.purpose.as_str()],
            )?;
            stored.id = JobId(tx.last_insert_rowid());
        }
        tx.execute(
            "UPDATE jobs SET record = ?2, state = ?3, at = ?4 WHERE id = ?1",
            params![
                stored.id.0,
                serde_json::to_string(&stored)?,
                stored.state.as_str(),
                stored.at.map(|at| at.to_string()),
            ],
        )?;
        tx.commit()?;
        job.id = stored.id;
        Ok(())
    }

    pub(crate) fn delete_job(&mut self, id: JobId) -> Result<()> {
        self.db.execute("DELETE FROM jobs WHERE id = ?1", [id.0])?;
        Ok(())
    }

    pub(crate) fn jobs_in(&self, states: &[State]) -> Result<Vec<Job>> {
        let mut jobs = Vec::new();
        let mut statement = self
            .db
            .prepare_cached("SELECT record FROM jobs WHERE state = ?1 ORDER BY id")?;
        for state in states {
            read_jobs(statement.query([state.as_str()])?, &mut jobs)?;
        }
        Ok(jobs)
    }

    /// [`Self::jobs_in`] for `purpose` alone.
    pub(crate) fn jobs_of(&self, purpose: Purpose, states: &[State]) -> Result<Vec<Job>> {
        let mut jobs = Vec::new();
        let mut statement = self.db.prepare_cached(
            "SELECT record FROM jobs WHERE state = ?1 AND purpose = ?2 ORDER BY id",
        )?;
        for state in states {
            let rows = statement.query([state.as_str(), purpose.as_str()])?;
            read_jobs(rows, &mut jobs)?;
        }
        Ok(jobs)
    }

    /// The waiting media saves of items whose discovery has a broadcast state.
    pub(crate) fn waiting_saves_of_airing(&self) -> Result<Vec<Job>> {
        // The join keeps this order, since few discoveries air and thousands of saves can wait.
        let mut statement = self.db.prepare_cached(
            "SELECT jobs.record FROM discoveries
             CROSS JOIN jobs ON jobs.item = discoveries.item AND jobs.purpose = ?1
             WHERE discoveries.broadcast IS NOT NULL AND jobs.state = ?2
             ORDER BY jobs.id",
        )?;
        let mut jobs = Vec::new();
        let asked = [Purpose::Media.as_str(), State::Waiting.as_str()];
        read_jobs(statement.query(asked)?, &mut jobs)?;
        Ok(jobs)
    }
}

fn read_jobs(mut rows: Rows<'_>, jobs: &mut Vec<Job>) -> Result<()> {
    while let Some(row) = rows.next()? {
        jobs.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
    }
    Ok(())
}
