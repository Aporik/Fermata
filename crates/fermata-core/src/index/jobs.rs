//! Rows of the job queue. [`crate::queue`] decides what they hold.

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

    /// Inserts `job` under a new ID, or replaces the job with its ID.
    pub(crate) fn put_job(&mut self, job: &mut Job) -> Result<()> {
        if job.id == JobId::NEW {
            self.db.execute(
                "INSERT INTO jobs (item, purpose, record, state) VALUES (?1, ?2, '', '')",
                params![job.item.to_string(), job.purpose.as_str()],
            )?;
            job.id = JobId(self.db.last_insert_rowid());
        }
        self.db.execute(
            "UPDATE jobs SET record = ?2, state = ?3, at = ?4 WHERE id = ?1",
            params![
                job.id.0,
                serde_json::to_string(&job)?,
                job.state.as_str(),
                job.at.map(|at| at.to_string()),
            ],
        )?;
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
