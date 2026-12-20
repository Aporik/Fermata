//! A complete Korean summary and the exact transcript rows it cites, in `summary-generated.json`.
//! Only an explicit regeneration can replace a readable result, and nothing keeps history.

mod record;
mod segment;
mod snapshot;
mod sound;

use sha2::{Digest, Sha256};

pub use record::{
    Content, Decoding, Device, Evidence, Model, Row, RowId, Runtime, Segment, Sentence, Source,
    Summary, Topic,
};
pub use snapshot::{Passage, Snapshot, Timeline};
pub use sound::{Audio, Seek};

use super::{Archive, Error, FolderRecord, ItemId, Record, Result, read_record, serialize};
use crate::music::tracks::Track;

/// The edits hash of a transcript without the person's segments: SHA-256 of `[]`.
const EMPTY_EDITS: &str = "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Save {
    First,
    Regenerate,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub record: Summary,
    pub stale: bool,
    /// One target per sentence. None when no saved version holds the whole range.
    pub seeks: Vec<Option<Seek>>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Archive {
    /// Model-free view before generation. Supply R6 tracks on the item clock only.
    pub fn talk_timeline(
        &self,
        id: ItemId,
        audio: &[Audio],
        tracks: &[Track],
    ) -> Result<Option<Timeline>> {
        let (_, folder, _, item) = self.read_item(id)?;
        snapshot::original(&self.root.join(folder), &item, audio, tracks)
    }

    pub fn summary_snapshot(
        &self,
        id: ItemId,
        audio: &[Audio],
        tracks: &[Track],
    ) -> Result<Option<Snapshot>> {
        Ok(self
            .talk_timeline(id, audio, tracks)?
            .map(|t| t.snapshot)
            .filter(|s| !s.passages.is_empty()))
    }

    /// Rechecks the run against the current item, the source it read and the available sound
    /// before publication. Showing another source meanwhile does not discard it.
    pub fn save_summary(
        &mut self,
        record: &Summary,
        frozen: &Snapshot,
        mode: Save,
        audio: &[Audio],
        tracks: &[Track],
    ) -> Result<()> {
        let id = record.item;
        let (_, folder, _, item) = self.read_item(id)?;
        let dir = self.root.join(folder);
        let path = dir.join(Summary::FILE);
        let previous = read_record::<Summary>(&dir, id)?;
        record.validate().map_err(|source| Error::InvalidRecord {
            path: path.clone(),
            source,
        })?;
        let read = snapshot::of(&dir, &item, &record.source.name(), audio, tracks)?;
        if !read.is_some_and(|snapshot| snapshot.matches(record, frozen)) {
            return Err(Error::Changed(path));
        }
        let bytes = serialize(record);
        match previous {
            Some((old, _)) if old == bytes => Ok(()),
            Some(_) if mode == Save::First => Err(Error::Changed(path)),
            _ => self.replace_record(&dir, Summary::FILE, &bytes),
        }
    }

    /// A changed or unreadable source never hides the saved quotations. A new representative
    /// changes where to seek, independently of whether the transcript changed.
    pub fn read_summary(&self, id: ItemId, audio: &[Audio]) -> Result<Option<Reading>> {
        let (_, folder, _, item) = self.read_item(id)?;
        let dir = self.root.join(folder);
        let Some((_, record)) = read_record::<Summary>(&dir, id)? else {
            return Ok(None);
        };
        let stale = !snapshot::current(&dir, &item, &record.source);
        let sound = sound::Sound::new(&dir, &item, audio);
        let seeks = record
            .segments
            .iter()
            .flat_map(|s| &s.sentences)
            .map(|sentence| sound.resolve(&sentence.evidence))
            .collect();
        Ok(Some(Reading {
            record,
            stale,
            seeks,
        }))
    }
}
