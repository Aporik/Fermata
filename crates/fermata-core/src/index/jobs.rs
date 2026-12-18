//! Rows of the job queue. [`crate::queue`] decides what they hold.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::archive::ItemId;
use crate::queue::{Job, JobId, Origin, Purpose, State};

impl Workspace {
    pub fn job(&self, item: ItemId, purpose: Purpose) -> Result<Option<Job>> {
        let record: Option<String> = self
            .db
            .query_row(
                "SELECT record FROM jobs WHERE item = ?1 AND purpose = ?2",
                params![item.to_string(), purpose.as_str()],
                |row| row.get(0),
            )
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

    /// The waiting save that is due first at `now` among those that `runnable` lets run. A
    /// batch's job runs only when nothing else is due, so a long batch never holds back a new
    /// item or a save by hand.
    pub(crate) fn due_job(
        &self,
        now: Timestamp,
        runnable: impl Fn(&Job) -> bool,
    ) -> Result<Option<Job>> {
        let waiting = self.jobs_in(&[State::Waiting])?;
        Ok(waiting
            .into_iter()
            .filter(|job| job.purpose.is_save() && job.at.is_some_and(|at| at <= now))
            .filter(|job| runnable(job))
            .min_by_key(|job| (matches!(job.origin, Origin::Batch(_)), job.at, job.id)))
    }

    pub(crate) fn jobs_in(&self, states: &[State]) -> Result<Vec<Job>> {
        let mut jobs = Vec::new();
        let mut statement = self
            .db
            .prepare_cached("SELECT record FROM jobs WHERE state = ?1 ORDER BY id")?;
        for state in states {
            let rows = statement.query_map([state.as_str()], |row| row.get::<_, String>(0))?;
            for record in rows {
                jobs.push(serde_json::from_str(&record?)?);
            }
        }
        Ok(jobs)
    }
}
