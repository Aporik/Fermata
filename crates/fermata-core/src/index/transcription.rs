//! Transcription requests. An item gets one automatic run, `held` from when a save, recording
//! or import brings its media until that save ends or the live item is ready for analysis, then
//! `queued`.
//! A run that ends any way but quitting leaves the row `spent`, which only a manual request
//! replaces. A `running` row stays runnable, so a run that quitting interrupted starts over.
use std::path::Path;

use jiff::Timestamp;
use rusqlite::params;

use super::{Result, Workspace};
use crate::archive::{Archive, AttachmentKind, ItemId};

/// Added by schema 19.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS transcript_jobs (
        item TEXT PRIMARY KEY,
        manual INTEGER NOT NULL,
        state TEXT NOT NULL,
        queued INTEGER NOT NULL
    ) STRICT;
";

/// The setting that holds whether saved media is transcribed: `off`, or anything else for on.
const SETTING: &str = "automatic_transcription";

/// A runnable request. `queued` tells a request apart from a later one for the same item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranscriptRequest {
    pub item: ItemId,
    pub manual: bool,
    /// Microseconds since the Unix epoch.
    pub queued: i64,
}

impl Workspace {
    /// `스크립트 자동 생성`, on in a fresh Workspace.
    pub fn automatic_transcription(&self) -> Result<bool> {
        Ok(self.setting(SETTING)?.as_deref() != Some("off"))
    }

    /// Turning it off drops waiting automatic runs and keeps results.
    pub fn set_automatic_transcription(&mut self, on: bool) -> Result<()> {
        self.atomically(|workspace| {
            workspace.set_setting(SETTING, if on { "on" } else { "off" })?;
            if !on {
                workspace.drop_automatic_transcripts()?;
            }
            Ok(())
        })
    }

    /// A running automatic run finishes.
    pub(super) fn drop_automatic_transcripts(&mut self) -> Result<()> {
        self.db.execute(
            "DELETE FROM transcript_jobs WHERE NOT manual AND state IN ('held', 'queued')",
            [],
        )?;
        Ok(())
    }

    /// Drops automatic runs, a quit-interrupted one included, unless both settings are on.
    /// Call only while no run is active.
    pub fn prune_transcripts(&mut self) -> Result<()> {
        if !(self.automation()? && self.automatic_transcription()?) {
            self.db.execute(
                "DELETE FROM transcript_jobs WHERE NOT manual AND state != 'spent'",
                [],
            )?;
        }
        Ok(())
    }

    /// Whether the Archive held a successful run when it was last indexed.
    pub fn has_generated_transcript(&self, item: ItemId) -> Result<bool> {
        Ok(self.db.query_one(
            "SELECT EXISTS(SELECT 1 FROM transcripts WHERE item = ?1 AND generated)",
            [item.to_string()],
            |row| row.get(0),
        )?)
    }

    /// A save, recording or import brought media to `item`. Called with the Archive's lock held,
    /// never from a scan or a metadata save. A manual run that ended without a transcript
    /// leaves the automatic run to come.
    pub fn transcript_media(&mut self, item: ItemId) -> Result<()> {
        if self.automatic_transcription()? && !self.has_generated_transcript(item)? {
            self.db.execute(
                "INSERT INTO transcript_jobs VALUES (?1, 0, 'held', 0)
                 ON CONFLICT (item) DO UPDATE SET manual = 0, state = 'held', queued = 0
                 WHERE state = 'spent' AND manual",
                [item.to_string()],
            )?;
        }
        Ok(())
    }

    /// The save that brought `item`'s media ended, or its promotion moved on. Queues its held
    /// run if automation and the setting are on, and its info.json names no spoken language
    /// other than Japanese, and drops it otherwise. A live item keeps holding until
    /// [`Self::analysis_ready`].
    pub fn transcript_due(&mut self, archive: &Archive, item: ItemId) -> Result<()> {
        let held: bool = self.db.query_one(
            "SELECT EXISTS(SELECT 1 FROM transcript_jobs WHERE item = ?1 AND state = 'held')",
            [item.to_string()],
            |row| row.get(0),
        )?;
        let Some(entry) = archive.catalog().items.get(&item) else {
            return Ok(());
        };
        if !held || !self.analysis_ready(&entry.record)? {
            return Ok(());
        }
        let info = (entry.record.attachments().iter().rev())
            .find(|attachment| attachment.kind == AttachmentKind::Info)
            .map(|attachment| archive.root().join(&entry.folder).join(&attachment.file));
        if self.automation()?
            && self.automatic_transcription()?
            && info.is_none_or(|path| japanese_or_unknown(&path))
        {
            self.db.execute(
                "UPDATE transcript_jobs SET state = 'queued', queued = ?1 WHERE item = ?2",
                params![Timestamp::now().as_microsecond(), item.to_string()],
            )?;
        } else {
            self.db.execute(
                "DELETE FROM transcript_jobs WHERE item = ?1",
                [item.to_string()],
            )?;
        }
        Ok(())
    }

    /// `스크립트 생성` or `다시 생성`. Takes the place of a held or waiting automatic run.
    /// `false` while a manual request waits or any run is running.
    pub fn request_transcript(&mut self, item: ItemId) -> Result<bool> {
        Ok(self.db.execute(
            "INSERT INTO transcript_jobs VALUES (?1, 1, 'queued', ?2)
             ON CONFLICT (item) DO UPDATE SET manual = 1, state = 'queued', queued = ?2
             WHERE state IN ('held', 'spent') OR (state = 'queued' AND NOT manual)",
            params![item.to_string(), Timestamp::now().as_microsecond()],
        )? == 1)
    }

    /// Waiting and running requests, manual first, then oldest first.
    pub fn pending_transcripts(&self) -> Result<Vec<TranscriptRequest>> {
        let mut statement = self.db.prepare_cached(
            "SELECT item, manual, queued FROM transcript_jobs
             WHERE state IN ('queued', 'running') ORDER BY manual DESC, queued, item",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
        })?;
        rows.map(|row| {
            let (item, manual, queued) = row?;
            Ok(TranscriptRequest {
                item: item.parse()?,
                manual,
                queued,
            })
        })
        .collect()
    }

    /// Marks `request` running. `false` when it was cancelled or replaced since it was read.
    pub fn claim_transcript(&mut self, request: TranscriptRequest) -> Result<bool> {
        Ok(self.db.execute(
            "UPDATE transcript_jobs SET state = 'running'
             WHERE item = ?1 AND manual = ?2 AND queued = ?3 AND state IN ('queued', 'running')",
            params![request.item.to_string(), request.manual, request.queued],
        )? == 1)
    }

    /// Ends the item's waiting or running request. `false` when none was.
    pub fn end_transcript(&mut self, item: ItemId) -> Result<bool> {
        Ok(self.db.execute(
            "UPDATE transcript_jobs SET state = 'spent'
             WHERE item = ?1 AND state IN ('queued', 'running')",
            [item.to_string()],
        )? == 1)
    }
}

/// An info.json without a readable `language` names none.
fn japanese_or_unknown(path: &Path) -> bool {
    #[derive(serde::Deserialize)]
    struct Info {
        language: Option<String>,
    }
    let language = (std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Info>(&bytes).ok())
        .and_then(|info| info.language)
        .unwrap_or_default();
    let primary = language.trim().split(['-', '_']).next().unwrap_or_default();
    ["", "ja", "jpn", "und"].contains(&primary.to_ascii_lowercase().as_str())
}

#[cfg(test)]
#[path = "transcription_tests.rs"]
mod tests;
