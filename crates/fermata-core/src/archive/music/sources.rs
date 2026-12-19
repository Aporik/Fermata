use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::super::record::{FolderRecord, Format, ItemId, Record, RecordError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Chapters,
    Comment,
}

/// A half-open range of UTF-16 code units in the original text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub kind: SourceKind,
    pub id: String,
    pub text: String,
    pub stamps: Vec<Stamp>,
    pub author_handle: Option<String>,
    pub author_channel_id: Option<String>,
    pub observed: Timestamp,
}

impl Snapshot {
    pub fn hash(&self) -> String {
        let kind = match self.kind {
            SourceKind::Chapters => "chapters",
            SourceKind::Comment => "comment",
        };
        let mut hash = Sha256::new();
        for field in [kind, &self.id, &self.text] {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field.as_bytes());
        }
        format!("{:x}", hash.finalize())
    }

    fn valid(&self) -> bool {
        let len = self.text.encode_utf16().count();
        !self.text.trim().is_empty()
            && !self.id.trim().is_empty()
            && (self.kind != SourceKind::Chapters || self.id == "chapters")
            && self.stamps.iter().all(|s| s.start < s.end && s.end <= len)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceState {
    /// The snapshot also identifies the source.
    pub latest: String,
    pub pinned: bool,
    pub uploader: bool,
    pub absent: bool,
}

/// Only confirmed chapter absence changes a source without a fresh snapshot.
pub enum Observation {
    Seen {
        snapshot: Snapshot,
        pinned: bool,
        uploader: bool,
    },
    ChaptersAbsent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetlistSources {
    format: Format,
    item: ItemId,
    snapshots: BTreeMap<String, Snapshot>,
    sources: Vec<SourceState>,
}

impl SetlistSources {
    pub(super) fn new(item: ItemId) -> Self {
        Self {
            format: Format,
            item,
            snapshots: BTreeMap::new(),
            sources: Vec::new(),
        }
    }

    pub fn item(&self) -> ItemId {
        self.item
    }

    pub fn snapshots(&self) -> &BTreeMap<String, Snapshot> {
        &self.snapshots
    }

    pub fn sources(&self) -> &[SourceState] {
        &self.sources
    }

    fn position(&self, kind: SourceKind, id: &str) -> Option<usize> {
        self.sources.iter().position(|state| {
            self.snapshots
                .get(&state.latest)
                .is_some_and(|latest| latest.kind == kind && latest.id == id)
        })
    }

    pub fn source(&self, hash: &str) -> Option<&SourceState> {
        let snapshot = self.snapshots.get(hash)?;
        self.sources
            .get(self.position(snapshot.kind, &snapshot.id)?)
    }

    pub(super) fn observe(&mut self, observation: Observation) -> Result<(), RecordError> {
        match observation {
            Observation::ChaptersAbsent => {
                if let Some(index) = self.position(SourceKind::Chapters, "chapters") {
                    self.sources[index].absent = true;
                }
            }
            Observation::Seen {
                snapshot,
                pinned,
                uploader,
            } => {
                if !snapshot.valid() {
                    return Err(RecordError::SetlistSources);
                }
                let latest = snapshot.hash();
                let state = self.position(snapshot.kind, &snapshot.id);
                self.snapshots.entry(latest.clone()).or_insert(snapshot);
                let next = SourceState {
                    latest,
                    pinned,
                    uploader,
                    absent: false,
                };
                match state {
                    Some(index) => self.sources[index] = next,
                    None => self.sources.push(next),
                }
            }
        }
        Ok(())
    }
}

impl FolderRecord for SetlistSources {
    const FILE: &str = "setlist-sources.json";
}

impl Record for SetlistSources {
    type Id = ItemId;

    fn id(&self) -> ItemId {
        self.item
    }

    fn validate(&self) -> Result<(), RecordError> {
        let mut seen = BTreeSet::new();
        for state in &self.sources {
            let latest = self
                .snapshots
                .get(&state.latest)
                .ok_or(RecordError::SetlistSources)?;
            if !seen.insert((latest.kind, &latest.id))
                || (state.absent && latest.kind != SourceKind::Chapters)
            {
                return Err(RecordError::SetlistSources);
            }
        }
        for (hash, snapshot) in &self.snapshots {
            if *hash != snapshot.hash()
                || !snapshot.valid()
                || !seen.contains(&(snapshot.kind, &snapshot.id))
            {
                return Err(RecordError::SetlistSources);
            }
        }
        Ok(())
    }
}
