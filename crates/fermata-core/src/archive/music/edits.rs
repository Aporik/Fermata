use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::super::record::{FolderRecord, Format, ItemId, Record, RecordError, VersionId};
use super::SetlistSources;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Timebase {
    Item,
    Version(VersionId),
    RemoteVod,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetlistTime {
    pub clock: Timebase,
    pub seconds: f64,
}

impl SetlistTime {
    fn valid(self) -> bool {
        self.seconds.is_finite() && self.seconds >= 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SongKind {
    Work,
    ArtistTitle,
    User,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SongLink {
    pub kind: SongKind,
    /// Work or user UUID, or artist MBID followed by ':' and the normalized base title.
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<Uuid>,
}

impl SongLink {
    fn valid(&self) -> bool {
        let id = match self.kind {
            SongKind::User | SongKind::Work => &self.id,
            SongKind::ArtistTitle => match self.id.split_once(':') {
                Some((artist, title)) if !title.trim().is_empty() => artist,
                _ => return false,
            },
        };
        Uuid::parse_str(id).is_ok()
            && !self.title.trim().is_empty()
            && !self.artist.trim().is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredList {
    pub id: Uuid,
    pub rows: Vec<AuthoredRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredRow {
    pub id: Uuid,
    pub start: Option<SetlistTime>,
    pub end: Option<SetlistTime>,
    pub title: String,
    pub artist: Option<String>,
    pub non_song: bool,
    pub links: Vec<SongLink>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub snapshot: String,
    /// One-based timestamp line, or the body line for an untimed entry.
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<SetlistTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub non_song: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// None leaves matching alone. Some([]) explicitly unlinks the line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<SongLink>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Choice {
    Snapshot(String),
    Authored(Uuid),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setlist {
    format: Format,
    item: ItemId,
    revision: u64,
    edited: Timestamp,
    pub singing: Option<bool>,
    pub choice: Option<Choice>,
    pub deleted: BTreeSet<String>,
    pub corrections: Vec<Correction>,
    pub authored: Vec<AuthoredList>,
}

impl Setlist {
    /// An unsaved first edit. For later edits clone the current record.
    pub fn new(item: ItemId) -> Self {
        Self {
            format: Format,
            item,
            revision: 0,
            edited: Timestamp::UNIX_EPOCH,
            singing: None,
            choice: None,
            deleted: BTreeSet::new(),
            corrections: Vec::new(),
            authored: Vec::new(),
        }
    }

    pub fn item(&self) -> ItemId {
        self.item
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn edited(&self) -> Timestamp {
        self.edited
    }

    pub(super) fn advance(&mut self, at: Timestamp) -> Result<(), RecordError> {
        self.revision = self.revision.checked_add(1).ok_or(RecordError::Setlist)?;
        self.edited = at;
        Ok(())
    }

    pub(super) fn versions(&self) -> impl Iterator<Item = VersionId> + '_ {
        let rows = self.authored.iter().flat_map(|list| &list.rows);
        rows.flat_map(|row| [row.start, row.end])
            .chain(self.corrections.iter().map(|c| c.start))
            .flatten()
            .filter_map(|time| match time.clock {
                Timebase::Version(id) => Some(id),
                _ => None,
            })
    }

    fn corrected(&self, hash: &str) -> bool {
        self.corrections.iter().any(|c| c.snapshot == hash)
    }

    /// Resolve only the explicit choice. Ranking the remaining candidates needs the parser.
    pub fn selected(&self, sources: Option<&SetlistSources>) -> Option<Choice> {
        match self.choice.as_ref()? {
            Choice::Authored(id) => self
                .authored
                .iter()
                .any(|list| list.id == *id)
                .then_some(Choice::Authored(*id)),
            Choice::Snapshot(hash) => {
                let source = sources.filter(|s| s.item == self.item)?.source(hash)?;
                let shown = if self.corrected(hash) {
                    hash
                } else {
                    &source.latest
                };
                (!self.deleted.contains(shown)).then(|| Choice::Snapshot(shown.clone()))
            }
        }
    }

    /// Recheck what the person saw against fresh evidence. A collected update does not
    /// advance the edit revision, but can invalidate a delete or a first correction.
    pub(super) fn prepare(&mut self, before: &Self, sources: Option<&SetlistSources>) -> bool {
        let available = |hash: &str| {
            sources
                .and_then(|s| s.source(hash))
                .is_some_and(|s| s.latest == hash || before.corrected(hash))
        };
        if !self
            .deleted
            .difference(&before.deleted)
            .all(|hash| available(hash))
        {
            return false;
        }
        for c in &self.corrections {
            if !available(&c.snapshot)
                || !sources.is_some_and(|s| c.line <= s.snapshots[&c.snapshot].text.lines().count())
            {
                return false;
            }
        }
        if self.choice == before.choice {
            if let Some(Choice::Snapshot(hash)) = before.selected(sources) {
                if self.deleted.contains(&hash) {
                    self.choice = None;
                } else if self.corrected(&hash) {
                    self.choice = Some(Choice::Snapshot(hash));
                }
            } else if let Some(Choice::Authored(id)) = self.choice
                && !self.authored.iter().any(|list| list.id == id)
            {
                self.choice = None;
            }
        } else if let Some(Choice::Snapshot(hash)) = &self.choice
            && (!available(hash) || self.deleted.contains(hash))
        {
            return false;
        }
        true
    }
}

impl FolderRecord for Setlist {
    const FILE: &str = "setlist.json";
    const HISTORY: &str = "history/setlist";
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Record for Setlist {
    type Id = ItemId;

    fn id(&self) -> ItemId {
        self.item
    }

    fn validate(&self) -> Result<(), RecordError> {
        let mut lists = BTreeSet::new();
        let mut rows = BTreeSet::new();
        for list in &self.authored {
            if !lists.insert(list.id)
                || !list.rows.iter().all(|row| {
                    rows.insert(row.id)
                        && row.start.is_none_or(SetlistTime::valid)
                        && row.end.is_none_or(SetlistTime::valid)
                        && row.start.zip(row.end).is_none_or(|(start, end)| {
                            start.clock != end.clock || start.seconds < end.seconds
                        })
                        && row.links.iter().all(SongLink::valid)
                })
            {
                return Err(RecordError::Setlist);
            }
        }
        let mut lines = BTreeSet::new();
        for c in &self.corrections {
            if !valid_hash(&c.snapshot)
                || c.line == 0
                || !lines.insert((&c.snapshot, c.line))
                || !c.start.is_none_or(SetlistTime::valid)
                || !c
                    .links
                    .as_ref()
                    .is_none_or(|links| links.iter().all(SongLink::valid))
                || (c.start.is_none() && c.non_song.is_none() && !c.removed && c.links.is_none())
            {
                return Err(RecordError::Setlist);
            }
        }
        let choice_valid = match &self.choice {
            None => true,
            Some(Choice::Snapshot(hash)) => valid_hash(hash) && !self.deleted.contains(hash),
            Some(Choice::Authored(id)) => lists.contains(id),
        };
        if self.revision == 0 || !choice_valid || !self.deleted.iter().all(|hash| valid_hash(hash))
        {
            return Err(RecordError::Setlist);
        }
        Ok(())
    }
}
