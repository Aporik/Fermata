//! Workspace persistence for post collection cadences and per-image retry jobs.
//!
//! Both tables survive index rebuilds so reindexing never resets post schedules or image retry
//! budgets.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use super::{Error, Result, Workspace, provider_key};
use crate::archive::{PostId, Provider, SourceId};
use crate::queue::{Failure, State};
use crate::youtube::catalog::Feed;

pub(super) const SCHEMA: &str = "
CREATE TABLE post_sources (
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    full_at TEXT,
    poll_at TEXT,
    members_full_at TEXT,
    members_poll_at TEXT,
    members_feed INTEGER,
    one_time INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (provider, source_id)
) STRICT;
CREATE TABLE post_image_jobs (
    post TEXT NOT NULL,
    url_base TEXT NOT NULL,
    url TEXT NOT NULL,
    state TEXT NOT NULL,
    at TEXT,
    round INTEGER NOT NULL DEFAULT 1,
    attempts INTEGER NOT NULL DEFAULT 0,
    first_failure TEXT,
    failure TEXT,
    detail TEXT,
    PRIMARY KEY (post, url_base)
) STRICT;
";

/// Completed post-collection times of one YouTube channel source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostsSchedule {
    pub full_at: Option<Timestamp>,
    pub poll_at: Option<Timestamp>,
    pub members_full_at: Option<Timestamp>,
    pub members_poll_at: Option<Timestamp>,
}

/// Retry state for one pending image of one post, under the `Retries` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostImageJob {
    pub post: PostId,
    /// Image URL without its size suffix (`=s0`, `=s1080-...`).
    pub url_base: String,
    /// Full URL to fetch (`=s0`).
    pub url: String,
    pub state: State,
    pub at: Option<Timestamp>,
    pub round: u32,
    pub attempts: u32,
    pub first_failure: Option<Timestamp>,
    pub failure: Option<Failure>,
    pub detail: Option<String>,
}

impl Workspace {
    pub fn posts_schedule(&self, source: &SourceId) -> Result<PostsSchedule> {
        let row = self
            .db
            .query_row(
                "SELECT full_at, poll_at, members_full_at, members_poll_at
                 FROM post_sources WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| {
                    Ok([
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ])
                },
            )
            .optional()?;
        let Some([full_at, poll_at, members_full_at, members_poll_at]) = row else {
            return Ok(PostsSchedule::default());
        };
        Ok(PostsSchedule {
            full_at: full_at.map(|s| s.parse()).transpose()?,
            poll_at: poll_at.map(|s| s.parse()).transpose()?,
            members_full_at: members_full_at.map(|s| s.parse()).transpose()?,
            members_poll_at: members_poll_at.map(|s| s.parse()).transpose()?,
        })
    }

    pub fn mark_posts_poll(
        &mut self,
        source: &SourceId,
        signed_in: bool,
        at: Timestamp,
    ) -> Result<()> {
        let col = if signed_in {
            "members_poll_at"
        } else {
            "poll_at"
        };
        self.db.execute(
            &format!(
                "INSERT INTO post_sources (provider, source_id, {col}) VALUES (?1, ?2, ?3)
                 ON CONFLICT (provider, source_id) DO UPDATE SET {col} = excluded.{col}"
            ),
            params![provider_key(source.provider), source.id, at.to_string()],
        )?;
        Ok(())
    }

    pub fn mark_posts_full(
        &mut self,
        source: &SourceId,
        signed_in: bool,
        at: Timestamp,
    ) -> Result<()> {
        let (full_col, poll_col) = if signed_in {
            ("members_full_at", "members_poll_at")
        } else {
            ("full_at", "poll_at")
        };
        self.db.execute(
            &format!(
                "INSERT INTO post_sources (provider, source_id, {full_col}, {poll_col})
                 VALUES (?1, ?2, ?3, ?3)
                 ON CONFLICT (provider, source_id) DO UPDATE SET
                     {full_col} = excluded.{full_col},
                     {poll_col} = excluded.{poll_col}"
            ),
            params![provider_key(source.provider), source.id, at.to_string()],
        )?;
        Ok(())
    }

    /// Records whether `source`'s members RSS feed exists (answered non-404).
    pub fn set_source_members_feed(&mut self, source: &SourceId, present: bool) -> Result<()> {
        self.db.execute(
            "INSERT INTO post_sources (provider, source_id, members_feed) VALUES (?1, ?2, ?3)
             ON CONFLICT (provider, source_id) DO UPDATE SET members_feed = excluded.members_feed",
            params![provider_key(source.provider), source.id, i64::from(present)],
        )?;
        Ok(())
    }

    /// Whether `source` is known to have a members feed.
    pub fn source_has_members_feed(&self, source: &SourceId) -> Result<bool> {
        let recorded: Option<Option<i64>> = self
            .db
            .query_row(
                "SELECT members_feed FROM post_sources WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(Some(flag)) = recorded {
            return Ok(flag != 0);
        }
        Ok(self
            .feed_checkpoint(source, Feed::Members)?
            .is_some_and(|videos| !videos.is_empty()))
    }

    /// Marks `source` for a one-time full Posts tab read (from a one-time batch condition).
    pub fn queue_posts_one_time(&mut self, source: &SourceId) -> Result<()> {
        self.db.execute(
            "INSERT INTO post_sources (provider, source_id, one_time) VALUES (?1, ?2, 1)
             ON CONFLICT (provider, source_id) DO UPDATE SET one_time = 1",
            params![provider_key(source.provider), source.id],
        )?;
        Ok(())
    }

    pub fn clear_posts_one_time(&mut self, source: &SourceId) -> Result<()> {
        self.db.execute(
            "UPDATE post_sources SET one_time = 0 WHERE provider = ?1 AND source_id = ?2",
            params![provider_key(source.provider), source.id],
        )?;
        Ok(())
    }

    pub fn pending_posts_one_time(&self) -> Result<Vec<SourceId>> {
        let mut stmt = self.db.prepare(
            "SELECT provider, source_id FROM post_sources WHERE one_time != 0
             ORDER BY provider, source_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut sources = Vec::new();
        for row in rows {
            let (provider, id) = row?;
            let provider = match provider.as_str() {
                "youtube" => Provider::Youtube,
                other => {
                    return Err(Error::InvalidRow(serde::de::Error::custom(format!(
                        "unknown provider {other}"
                    ))));
                }
            };
            sources.push(SourceId { provider, id });
        }
        Ok(sources)
    }

    pub fn post_image_job(&self, post: PostId, url_base: &str) -> Result<Option<PostImageJob>> {
        self.db
            .query_row(
                "SELECT post, url_base, url, state, at, round, attempts, first_failure, failure, detail
                 FROM post_image_jobs WHERE post = ?1 AND url_base = ?2",
                params![post.to_string(), url_base],
                read_image_job,
            )
            .optional()?
            .transpose()
    }

    pub fn post_image_jobs(&self, post: PostId) -> Result<Vec<PostImageJob>> {
        let mut stmt = self.db.prepare(
            "SELECT post, url_base, url, state, at, round, attempts, first_failure, failure, detail
             FROM post_image_jobs WHERE post = ?1 ORDER BY url_base",
        )?;
        let rows = stmt.query_map([post.to_string()], read_image_job)?;
        rows.map(|row| row?).collect()
    }

    /// Inserts a fresh waiting image job if none exists (or re-opens a previously `Done` row
    /// when a removed image URL is re-added), never resetting an active or ended budget.
    pub fn ensure_post_image_job(
        &mut self,
        post: PostId,
        url_base: &str,
        url: &str,
        now: Timestamp,
    ) -> Result<PostImageJob> {
        self.db.execute(
            "INSERT INTO post_image_jobs (post, url_base, url, state, at, round, attempts)
             VALUES (?1, ?2, ?3, 'waiting', ?4, 1, 0)
             ON CONFLICT (post, url_base) DO UPDATE SET
                 url = excluded.url,
                 state = 'waiting',
                 at = excluded.at,
                 round = round + 1,
                 attempts = 0,
                 first_failure = NULL,
                 failure = NULL,
                 detail = NULL
             WHERE post_image_jobs.state = 'done'",
            params![post.to_string(), url_base, url, now.to_string()],
        )?;
        Ok(self
            .post_image_job(post, url_base)?
            .expect("row was just inserted or already existed"))
    }

    /// Marks `(post, url_base)` as `running` while [`save_observed_post`] fetches it inline,
    /// preventing [`run_next_image_job`] from claiming it concurrently. Never resets an active or
    /// ended retry budget.
    pub fn claim_inline_post_image_job(
        &mut self,
        post: PostId,
        url_base: &str,
        url: &str,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO post_image_jobs (post, url_base, url, state, at, round, attempts)
             VALUES (?1, ?2, ?3, 'running', NULL, 1, 0)
             ON CONFLICT (post, url_base) DO UPDATE SET
                 url = excluded.url,
                 state = 'running',
                 at = NULL,
                 round = round + 1,
                 attempts = 0,
                 first_failure = NULL,
                 failure = NULL,
                 detail = NULL
             WHERE post_image_jobs.state = 'done'",
            params![post.to_string(), url_base, url],
        )?;
        Ok(())
    }

    /// Releases an inline-claimed image job (stopped or backed off before fetching) into `waiting`.
    pub fn release_inline_post_image_job(
        &mut self,
        post: PostId,
        url_base: &str,
        now: Timestamp,
    ) -> Result<()> {
        self.db.execute(
            "UPDATE post_image_jobs SET state = 'waiting', at = ?3
             WHERE post = ?1 AND url_base = ?2 AND state = 'running'",
            params![post.to_string(), url_base, now.to_string()],
        )?;
        Ok(())
    }

    pub fn put_post_image_job(&mut self, job: &PostImageJob) -> Result<()> {
        let failure = job.failure.map(|f| serde_json::to_string(&f)).transpose()?;
        self.db.execute(
            "INSERT INTO post_image_jobs
                 (post, url_base, url, state, at, round, attempts, first_failure, failure, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (post, url_base) DO UPDATE SET
                 url = excluded.url,
                 state = excluded.state,
                 at = excluded.at,
                 round = excluded.round,
                 attempts = excluded.attempts,
                 first_failure = excluded.first_failure,
                 failure = excluded.failure,
                 detail = excluded.detail",
            params![
                job.post.to_string(),
                job.url_base,
                job.url,
                job.state.as_str(),
                job.at.map(|at| at.to_string()),
                i64::from(job.round),
                i64::from(job.attempts),
                job.first_failure.map(|at| at.to_string()),
                failure,
                job.detail,
            ],
        )?;
        Ok(())
    }

    /// Starts a fresh round for ended image jobs of `post`, and runs waiting ones now (used when
    /// a person explicitly triggers a one-time posts batch).
    pub fn reopen_post_image_jobs(&mut self, post: PostId, now: Timestamp) -> Result<()> {
        self.db.execute(
            "UPDATE post_image_jobs
             SET state = 'waiting',
                 at = ?2,
                 round = CASE WHEN state = 'ended' THEN round + 1 ELSE round END,
                 attempts = CASE WHEN state = 'ended' THEN 0 ELSE attempts END,
                 first_failure = CASE WHEN state = 'ended' THEN NULL ELSE first_failure END,
                 failure = CASE WHEN state = 'ended' THEN NULL ELSE failure END,
                 detail = CASE WHEN state = 'ended' THEN NULL ELSE detail END
             WHERE post = ?1 AND state IN ('ended', 'waiting')",
            params![post.to_string(), now.to_string()],
        )?;
        Ok(())
    }

    /// Puts back every post-image job left running by a previous process. Its attempt stays spent.
    pub fn recover_post_image_jobs(&mut self, now: Timestamp) -> Result<()> {
        self.db.execute(
            "UPDATE post_image_jobs SET state = 'waiting', at = ?1 WHERE state = 'running'",
            [now.to_string()],
        )?;
        Ok(())
    }

    /// The waiting post-image job due earliest at `now`.
    pub fn due_post_image_job(&self, now: Timestamp) -> Result<Option<PostImageJob>> {
        self.db
            .query_row(
                "SELECT post, url_base, url, state, at, round, attempts, first_failure, failure, detail
                 FROM post_image_jobs
                 WHERE state = 'waiting' AND at IS NOT NULL AND at <= ?1
                 ORDER BY at, post, url_base
                 LIMIT 1",
                [now.to_string()],
                read_image_job,
            )
            .optional()?
            .transpose()
    }

    /// The earliest scheduled time among waiting post-image jobs.
    pub fn next_post_image_job_at(&self) -> Result<Option<Timestamp>> {
        let earliest: Option<String> = self
            .db
            .query_row(
                "SELECT MIN(at) FROM post_image_jobs WHERE state = 'waiting' AND at IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        Ok(earliest.map(|at| at.parse()).transpose()?)
    }
}

fn parse_state(text: &str) -> Result<State> {
    match text {
        "waiting" => Ok(State::Waiting),
        "running" => Ok(State::Running),
        "blocked" => Ok(State::Blocked),
        "done" => Ok(State::Done),
        "ended" => Ok(State::Ended),
        "cancelled" => Ok(State::Cancelled),
        other => Err(Error::InvalidRow(serde::de::Error::custom(format!(
            "unknown job state {other}"
        )))),
    }
}

fn read_image_job(row: &rusqlite::Row) -> rusqlite::Result<Result<PostImageJob>> {
    let post: String = row.get(0)?;
    let url_base: String = row.get(1)?;
    let url: String = row.get(2)?;
    let state: String = row.get(3)?;
    let at: Option<String> = row.get(4)?;
    let round: i64 = row.get(5)?;
    let attempts: i64 = row.get(6)?;
    let first_failure: Option<String> = row.get(7)?;
    let failure: Option<String> = row.get(8)?;
    let detail: Option<String> = row.get(9)?;
    Ok((|| {
        Ok(PostImageJob {
            post: post.parse()?,
            url_base,
            url,
            state: parse_state(&state)?,
            at: at.map(|s| s.parse()).transpose()?,
            round: u32::try_from(round).unwrap_or(u32::MAX),
            attempts: u32::try_from(attempts).unwrap_or(u32::MAX),
            first_failure: first_failure.map(|s| s.parse()).transpose()?,
            failure: failure
                .map(|s| serde_json::from_str::<Failure>(&s))
                .transpose()?,
            detail,
        })
    })())
}
