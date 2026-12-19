//! Portable music evidence, edits and user songs. Only the evidence writer accepts observations.

mod edits;
mod sources;

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::record::{FolderRecord, Format, ItemId, Record, RecordError, serialize};
use super::{Archive, Error, JOINED_EDITS, Result, Saved, ensure_dir, read_record, read_record_at};
use crate::index::Workspace;

pub use super::record::{AuthoredListId, AuthoredRowId, UserSongId};
pub use edits::{
    AuthoredList, AuthoredRow, Choice, Correction, Setlist, SetlistTime, SongKind, SongLink,
    Timebase,
};
pub use sources::{Observation, SetlistSources, Snapshot, SourceKind, SourceState, Stamp};

pub(super) const SONGS: &str = "songs";

#[derive(Debug, Default, PartialEq)]
pub struct Music {
    pub sources: BTreeMap<ItemId, SetlistSources>,
    pub setlists: BTreeMap<ItemId, Setlist>,
    pub songs: BTreeMap<UserSongId, UserSong>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserSong {
    format: Format,
    id: UserSongId,
    pub title: String,
    pub artist: String,
    pub created: Timestamp,
}

impl UserSong {
    pub fn id(&self) -> UserSongId {
        self.id
    }

    pub fn new(title: String, artist: String, created: Timestamp) -> Self {
        Self {
            format: Format,
            id: UserSongId::generate(),
            title,
            artist,
            created,
        }
    }
}

impl Record for UserSong {
    type Id = UserSongId;

    fn id(&self) -> UserSongId {
        self.id
    }

    fn validate(&self) -> std::result::Result<(), RecordError> {
        if self.title.trim().is_empty() || self.artist.trim().is_empty() {
            return Err(RecordError::UserSong);
        }
        Ok(())
    }
}

impl Archive {
    /// Merge a batch into the latest record on disk. Missing observations change nothing.
    pub fn save_setlist_sources(
        &mut self,
        item: ItemId,
        observations: impl IntoIterator<Item = Observation>,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let (_, folder, _, _) = self.read_item(item)?;
        let dir = self.root.join(folder);
        let previous = read_record::<SetlistSources>(&dir, item)?;
        let mut record = previous
            .as_ref()
            .map_or_else(|| SetlistSources::new(item), |(_, r)| r.clone());
        let invalid = |source| Error::InvalidRecord {
            path: dir.join(SetlistSources::FILE),
            source,
        };
        for observation in observations {
            record.observe(observation).map_err(invalid)?;
        }
        record.validate().map_err(invalid)?;
        if record.sources().is_empty() && previous.is_none() {
            return Ok(self.index(workspace, |_, _| Ok(())));
        }
        if previous.is_none_or(|(_, old)| old != record) {
            self.publish_record(&dir, &record, None)?;
        }
        self.catalog.music.sources.insert(item, record);
        Ok(self.index(workspace, |w, a| {
            w.save_music(a.id, &a.catalog.music.sources[&item])
        }))
    }

    /// The draft's revision must still be current. Reload after a stale or interrupted edit.
    pub fn save_setlist(
        &mut self,
        mut draft: Setlist,
        at: Timestamp,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let item = draft.item();
        let (_, folder, _, owner) = self.read_item(item)?;
        let dir = self.root.join(folder);
        let path = dir.join(Setlist::FILE);
        let previous = read_record::<Setlist>(&dir, item)?;
        let empty = Setlist::new(item);
        let before = previous.as_ref().map_or(&empty, |(_, record)| record);
        if draft.revision() != before.revision() {
            return Err(Error::Changed(path));
        }
        let evidence = if draft.needs_sources(before) {
            let (_, sources) = read_record::<SetlistSources>(&dir, item)?
                .ok_or_else(|| Error::Changed(dir.join(SetlistSources::FILE)))?;
            Some(sources)
        } else {
            None
        };
        draft.reconcile_choice(before, evidence.as_ref());
        if draft == *before {
            return Ok(self.index(workspace, |_, _| Ok(())));
        }
        // A removed version may still be the only clock for a saved time.
        for id in draft.versions() {
            if !owner.versions().iter().any(|v| v.id == id)
                && !before.versions().any(|old| old == id)
            {
                return Err(Error::UnknownVersion(id));
            }
        }
        draft
            .advance(at)
            .and_then(|()| draft.validate())
            .map_err(|source| Error::InvalidRecord { path, source })?;
        if let Some(sources) = evidence {
            if !draft.current_targets(before, &sources) {
                return Err(Error::Changed(dir.join(SetlistSources::FILE)));
            }
            if !draft.valid_lines(&sources) {
                return Err(Error::InvalidRecord {
                    path: dir.join(Setlist::FILE),
                    source: RecordError::Setlist,
                });
            }
        }
        let kept = previous
            .filter(|(_, old)| at.duration_since(old.edited()).abs() >= JOINED_EDITS)
            .map(|(bytes, _)| bytes);
        self.publish_record(&dir, &draft, kept)?;
        self.catalog.music.setlists.insert(item, draft);
        Ok(self.index(workspace, |w, a| {
            w.save_music(a.id, &a.catalog.music.setlists[&item])
        }))
    }

    /// A retry can reuse the same ID. Unlinking a song never removes it.
    pub fn create_user_song(
        &mut self,
        song: &UserSong,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        self.verify_root()?;
        let dir = self.root.join(SONGS);
        let name = format!("{}.json", song.id);
        let path = dir.join(&name);
        song.validate().map_err(|source| Error::InvalidRecord {
            path: path.clone(),
            source,
        })?;
        ensure_dir(&dir)?;
        match read_record_at::<UserSong>(path.clone(), song.id)? {
            Some((_, old)) if old == *song => {}
            Some(_) => return Err(Error::Changed(path)),
            None => self.replace_record(&dir, &name, &serialize(song))?,
        }
        self.catalog.music.songs.insert(song.id, song.clone());
        Ok(self.index(workspace, |w, a| w.save_music(a.id, song)))
    }
}
