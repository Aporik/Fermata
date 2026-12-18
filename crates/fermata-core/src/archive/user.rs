//! The person's own work: `user.json` beside an item's `item.json`, and `collections/` in the
//! Archive root. Nothing Fermata fetches again lives here, and nothing but the person's edits
//! changes it.
//!
//! An edit of `user.json` keeps the replaced record in the item's `history/user/`, unless that
//! record was saved less than [`JOINED_EDITS`] before the edit, so a run of edits keeps one record
//! from before it. Collections keep no replaced records. As with `item.json`, replacing the
//! record commits an edit, so an interruption leaves the previous record or the new one.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use super::record::{
    ClipId, CollectionId, FolderRecord, Format, Item, ItemId, Record, RecordError, VersionId,
    parse, serialize,
};
use super::scan::{Problem, ProblemKind};
use super::{Archive, At, Error, Result, Saved, Step, ensure_dir, read_record, read_record_at};
use crate::index::Workspace;
use crate::library::fold;

pub(super) const COLLECTIONS: &str = "collections";

/// Edits less than this apart keep one replaced record between them.
pub const JOINED_EDITS: SignedDuration = SignedDuration::from_mins(10);

/// Contents of `user.json`: an item's notes, tags, favorite mark, and clips.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserWork {
    format: Format,
    item: ItemId,
    /// When Fermata last saved the record, in UTC.
    edited: Timestamp,
    /// Plain text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// As the person typed them, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// In the order they were made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clips: Vec<Clip>,
}

/// A named range of an item, which is a record and never a media file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(deny_unknown_fields)]
pub struct Clip {
    id: ClipId,
    pub name: String,
    /// The version the clip was made on.
    pub version: VersionId,
    /// Seconds on the item's clock: broadcast time on a live item, otherwise the time of the
    /// version the clip was made on.
    pub start: f64,
    pub end: f64,
}

impl Clip {
    pub fn new(name: impl Into<String>, version: VersionId, start: f64, end: f64) -> Self {
        Self {
            id: ClipId::generate(),
            name: name.into(),
            version,
            start,
            end,
        }
    }

    pub fn id(&self) -> ClipId {
        self.id
    }
}

impl UserWork {
    fn new(item: ItemId, edited: Timestamp) -> Self {
        Self {
            format: Format,
            item,
            edited,
            notes: String::new(),
            tags: Vec::new(),
            favorite: false,
            clips: Vec::new(),
        }
    }

    pub fn item(&self) -> ItemId {
        self.item
    }

    pub fn edited(&self) -> Timestamp {
        self.edited
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// Keeps each tag once, trimmed, in the given order, with control characters as spaces.
    /// Drops blank tags and tags that differ from an earlier one only in case, width, or kana
    /// script.
    pub fn set_tags(&mut self, tags: impl IntoIterator<Item = String>) {
        let mut seen = BTreeSet::new();
        self.tags = tags
            .into_iter()
            .map(|tag| tag.replace(char::is_control, " ").trim().to_owned())
            .filter(|tag| !tag.is_empty() && seen.insert(fold(tag)))
            .collect();
    }

    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    pub fn clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|clip| clip.id == id)
    }

    pub fn add_clip(&mut self, clip: Clip) {
        self.clips.push(clip);
    }

    /// Returns whether the clip was there.
    pub fn remove_clip(&mut self, id: ClipId) -> bool {
        let before = self.clips.len();
        self.clips.retain(|clip| clip.id != id);
        self.clips.len() != before
    }

    /// Whether it holds nothing the person made, as before their first edit.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.tags.is_empty() && !self.favorite && self.clips.is_empty()
    }

    /// The same work, ignoring when it was saved.
    fn same_work(&self, other: &Self) -> bool {
        Self {
            edited: other.edited,
            ..self.clone()
        } == *other
    }
}

impl FolderRecord for UserWork {
    const FILE: &str = "user.json";
    const HISTORY: &str = "history/user";
}

impl Record for UserWork {
    type Id = ItemId;

    fn id(&self) -> ItemId {
        self.item
    }

    fn validate(&self) -> std::result::Result<(), RecordError> {
        let mut tags = BTreeSet::new();
        let tags_valid = self.tags.iter().all(|tag| {
            !tag.is_empty()
                && tag.trim() == tag
                && !tag.contains(char::is_control)
                && tags.insert(tag)
        });
        let mut clips = BTreeSet::new();
        let clips_valid = self.clips.iter().all(|clip| {
            clip.start.is_finite()
                && clip.end.is_finite()
                && clip.start < clip.end
                && clips.insert(clip.id)
        });
        if tags_valid && clips_valid {
            Ok(())
        } else {
            Err(RecordError::UserWork)
        }
    }
}

/// Contents of `collections/<collection-id>.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    format: Format,
    id: CollectionId,
    pub name: String,
    /// In the person's order, each once. An item that leaves the Archive stays listed.
    pub items: Vec<ItemId>,
}

impl Collection {
    pub fn new(name: impl Into<String>, items: Vec<ItemId>) -> Self {
        Self {
            format: Format,
            id: CollectionId::generate(),
            name: name.into(),
            items,
        }
    }

    pub fn id(&self) -> CollectionId {
        self.id
    }

    fn file_name(id: CollectionId) -> String {
        format!("{id}.json")
    }
}

impl Record for Collection {
    type Id = CollectionId;

    fn id(&self) -> CollectionId {
        self.id
    }

    fn validate(&self) -> std::result::Result<(), RecordError> {
        let mut items = BTreeSet::new();
        if self.items.iter().all(|item| items.insert(item)) {
            Ok(())
        } else {
            Err(RecordError::Collection)
        }
    }
}

/// Reads every collection in `collections/`, reporting files that hold none.
pub(super) fn scan_collections(
    root: &Path,
    problems: &mut Vec<Problem>,
) -> io::Result<BTreeMap<CollectionId, Collection>> {
    let dir = root.join(COLLECTIONS);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort_unstable();
    let mut found = BTreeMap::new();
    for name in names {
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        let read = fs::read(dir.join(&name))
            .map_err(|error| ProblemKind::Unreadable(error.to_string()))
            .and_then(|bytes| {
                let collection = parse::<Collection>(&bytes)
                    .map_err(|error| ProblemKind::InvalidRecord(error.to_string()))?;
                if stem == collection.id.to_string() {
                    Ok(collection)
                } else {
                    let error = format!("its file is not named after its ID {}", collection.id);
                    Err(ProblemKind::InvalidRecord(error))
                }
            });
        match read {
            Ok(collection) => {
                found.insert(collection.id, collection);
            }
            Err(kind) => problems.push(Problem {
                kind,
                folders: vec![format!("{COLLECTIONS}/{name}")],
            }),
        }
    }
    Ok(found)
}

impl Archive {
    /// Edits the item's `user.json` as it is on disk, at `at`, and keeps the replaced record in
    /// `history/user/` unless it was saved within [`JOINED_EDITS`] of `at`. A clip that is new or
    /// moves to another version must name a version the item lists. An edit that changes nothing
    /// writes nothing. After an error, retry with the same arguments.
    pub fn edit_user_work(
        &mut self,
        id: ItemId,
        at: Timestamp,
        workspace: &mut Workspace,
        edit: impl FnOnce(&mut UserWork),
    ) -> Result<Saved> {
        let (_, folder, _, item) = self.read_item(id)?;
        let dir = self.root.join(&folder);
        let previous = read_record::<UserWork>(&dir, id)?;
        let mut record = previous
            .as_ref()
            .map_or_else(|| UserWork::new(id, at), |(_, work)| work.clone());
        edit(&mut record);
        if let Some(version) = unknown_clip_version(&item, previous.as_ref(), &record) {
            return Err(Error::UnknownVersion(version));
        }
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(UserWork::FILE),
            source,
        })?;
        let saved = match previous {
            Some((_, before)) if record.same_work(&before) => Some(before),
            None if record.is_empty() => None,
            previous => {
                record.edited = at;
                let kept = previous
                    .filter(|(_, before)| at.duration_since(before.edited).abs() >= JOINED_EDITS)
                    .map(|(bytes, _)| bytes);
                self.publish_record(&dir, &record, kept)?;
                Some(record)
            }
        };
        match saved {
            Some(work) => self.catalog.user_work.insert(id, work),
            None => self.catalog.user_work.remove(&id),
        };
        Ok(self.index(workspace, |workspace, archive| {
            match archive.catalog.user_work.get(&id) {
                Some(work) => workspace.save_user_work(archive.id, work),
                None => workspace.remove_user_work(archive.id, id),
            }
        }))
    }

    /// Saves a new collection. After an error, retry with the same `collection`, which passes
    /// once it is saved unchanged.
    pub fn create_collection(
        &mut self,
        collection: &Collection,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let id = collection.id;
        self.verify_root()?;
        let dir = self.root.join(COLLECTIONS);
        let file = Collection::file_name(id);
        collection
            .validate()
            .map_err(|source| Error::InvalidRecord {
                path: dir.join(&file),
                source,
            })?;
        ensure_dir(&dir)?;
        let bytes = serialize(collection);
        match read_record_at::<Collection>(dir.join(&file), id)? {
            // Published before an interruption.
            Some((previous, _)) if previous == bytes => {}
            Some(_) => return Err(Error::CollectionExists(id)),
            None => self.replace_record(&dir, &file, &bytes)?,
        }
        self.saved_collection(collection.clone(), workspace)
    }

    /// Edits the collection as it is on disk. After an error, retry with the same arguments.
    pub fn edit_collection(
        &mut self,
        id: CollectionId,
        workspace: &mut Workspace,
        edit: impl FnOnce(&mut Collection),
    ) -> Result<Saved> {
        if !self.catalog.collections.contains_key(&id) {
            return Err(Error::UnknownCollection(id));
        }
        self.verify_root()?;
        let dir = self.root.join(COLLECTIONS);
        let file = Collection::file_name(id);
        let path = dir.join(&file);
        let (previous, mut record) = read_record_at::<Collection>(path.clone(), id)?
            .ok_or_else(|| Error::Changed(path.clone()))?;
        edit(&mut record);
        if record.id != id {
            return Err(Error::Changed(path));
        }
        record
            .validate()
            .map_err(|source| Error::InvalidRecord { path, source })?;
        let bytes = serialize(&record);
        if bytes != previous {
            self.replace_record(&dir, &file, &bytes)?;
        }
        self.saved_collection(record, workspace)
    }

    /// Deletes the collection's record, as the person asks. Its items stay as they are.
    pub fn delete_collection(
        &mut self,
        id: CollectionId,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        if !self.catalog.collections.contains_key(&id) {
            return Err(Error::UnknownCollection(id));
        }
        self.verify_root()?;
        let path = self.root.join(COLLECTIONS).join(Collection::file_name(id));
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error).at(&path),
            _ => self.reached(Step::Deleted)?,
        }
        self.catalog.collections.remove(&id);
        Ok(self.index(workspace, |workspace, archive| {
            workspace.remove_collection(archive.id, id)
        }))
    }

    fn saved_collection(&mut self, record: Collection, workspace: &mut Workspace) -> Result<Saved> {
        let id = record.id;
        self.catalog.collections.insert(id, record);
        Ok(self.index(workspace, |workspace, archive| {
            workspace.save_collection(archive.id, &archive.catalog.collections[&id])
        }))
    }
}

/// A clip's version that the item does not list, when the clip is new or moved to it. A clip
/// keeps its version after the version leaves the item.
fn unknown_clip_version(
    item: &Item,
    previous: Option<&(Vec<u8>, UserWork)>,
    record: &UserWork,
) -> Option<VersionId> {
    let kept: BTreeSet<_> = (previous.into_iter())
        .flat_map(|(_, before)| before.clips.iter().map(|clip| (clip.id, clip.version)))
        .collect();
    let listed: BTreeSet<_> = item.versions().iter().map(|version| version.id).collect();
    (record.clips.iter())
        .find(|clip| !kept.contains(&(clip.id, clip.version)) && !listed.contains(&clip.version))
        .map(|clip| clip.version)
}
