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
use std::io::ErrorKind;

use jiff::{SignedDuration, Timestamp};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use super::record::{
    ClipId, CollectionId, FolderRecord, Format, Item, ItemId, Record, RecordError, VersionId,
    serialize,
};

use super::{Archive, At, Error, Result, Saved, Step, ensure_dir, read_record, read_record_at};
use crate::index::Workspace;
use crate::library::fold;
use crate::tags;

pub(super) const COLLECTIONS: &str = "collections";

/// Edits less than this apart keep one replaced record between them.
pub const JOINED_EDITS: SignedDuration = SignedDuration::from_mins(10);

/// Contents of `user.json`: an item's notes, tags, and clips, and whether the person hid it.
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
    /// As the person typed them, in their order. A built-in tag goes by its key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    /// Keys of the built-in tags the person took off, which stay off whatever suggests them.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    removed_tags: BTreeSet<String>,
    /// The person took the item out of lists.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// A mark that earlier builds saved. Read so their records stay valid, and never written.
    #[serde(default, rename = "favorite", skip_serializing)]
    _favorite: IgnoredAny,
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
    /// Seconds on the item's bar where the player plays one, otherwise the time of the version
    /// the clip was made on.
    pub start: f64,
    pub end: f64,
    /// When the clip was made, in UTC. `None` on one that an earlier build saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    created: Option<Timestamp>,
}

impl Clip {
    /// A new clip, made at `at`.
    pub fn new(
        name: impl Into<String>,
        version: VersionId,
        start: f64,
        end: f64,
        at: Timestamp,
    ) -> Self {
        Self {
            id: ClipId::generate(),
            name: name.into(),
            version,
            start,
            end,
            created: Some(at),
        }
    }

    pub fn id(&self) -> ClipId {
        self.id
    }

    pub fn created(&self) -> Option<Timestamp> {
        self.created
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
            removed_tags: BTreeSet::new(),
            hidden: false,
            _favorite: IgnoredAny,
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

    /// Whether the person put the built-in tag `key` on or took it off, as putting on one that
    /// excludes it does. `None` leaves it to what suggests it.
    pub(crate) fn choice(&self, key: &str) -> Option<bool> {
        let holds = |key| {
            self.tags
                .iter()
                .any(|kept| tags::built_in(kept) == Some(key))
        };
        if holds(key) {
            return Some(true);
        }
        let off = self.removed_tags.contains(key) || tags::excluded(key).is_some_and(holds);
        off.then_some(false)
    }

    /// Puts the tag on the item or takes it off, trimmed, with control characters as spaces. Tags
    /// that differ only in case, width, or kana script are one. A built-in tag takes the place
    /// of the one it excludes. Does nothing for a blank tag or `singing`, which the setlist holds,
    /// and drops one that an earlier build saved.
    pub fn set_tag(&mut self, tag: &str, on: bool) {
        let tag = tag.replace(char::is_control, " ").trim().to_owned();
        if tag.is_empty() {
            return;
        }
        let key = tags::built_in(&tag);
        self.tags
            .retain(|kept| tags::built_in(kept) != Some(tags::SINGING));
        if key == Some(tags::SINGING) {
            return;
        }
        let folded = fold(&tag);
        let same = |kept: &String| match key {
            Some(_) => tags::built_in(kept) == key,
            None => fold(kept) == folded,
        };
        if on {
            if !self.tags.iter().any(same) {
                self.tags.push(key.map_or(tag, str::to_owned));
            }
            if let Some(key) = key {
                self.removed_tags.remove(key);
                if let Some(other) = tags::excluded(key) {
                    self.set_tag(other, false);
                }
            }
        } else {
            self.tags.retain(|kept| !same(kept));
            self.removed_tags.extend(key.map(str::to_owned));
        }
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
        self.notes.is_empty()
            && self.tags.is_empty()
            && self.removed_tags.is_empty()
            && !self.hidden
            && self.clips.is_empty()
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
    /// `favorite` ignores its value, which only a JSON value checks.
    const DIRECT: bool = false;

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

/// `format` of a collection without an `added` time, as every earlier build saved.
const UNDATED: u32 = 1;
/// `format` of a collection that knows when some item was added.
const DATED: u32 = 2;

/// Contents of `collections/<collection-id>.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    format: u32,
    id: CollectionId,
    pub name: String,
    /// In the person's order, each once. An item that leaves the Archive stays listed.
    items: Vec<ItemId>,
    /// When the person added each item, in UTC. Lacks the items that an earlier build added.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    added: BTreeMap<ItemId, Timestamp>,
}

impl Collection {
    /// A new collection of `items`, all added at `at`.
    pub fn new(name: impl Into<String>, items: Vec<ItemId>, at: Timestamp) -> Self {
        let added = items.iter().map(|item| (*item, at)).collect();
        let mut collection = Self {
            format: UNDATED,
            id: CollectionId::generate(),
            name: name.into(),
            items: Vec::new(),
            added: BTreeMap::new(),
        };
        collection.set_items(items, added);
        collection
    }

    pub fn id(&self) -> CollectionId {
        self.id
    }

    pub fn items(&self) -> &[ItemId] {
        &self.items
    }

    pub fn added(&self) -> &BTreeMap<ItemId, Timestamp> {
        &self.added
    }

    /// Replaces the items and their times. Drops the times of items that are not among them.
    pub fn set_items(&mut self, items: Vec<ItemId>, mut added: BTreeMap<ItemId, Timestamp>) {
        let held: BTreeSet<_> = items.iter().collect();
        added.retain(|item, _| held.contains(item));
        self.format = Self::format_of(&added);
        self.items = items;
        self.added = added;
    }

    fn format_of(added: &BTreeMap<ItemId, Timestamp>) -> u32 {
        if added.is_empty() { UNDATED } else { DATED }
    }

    fn file_name(id: CollectionId) -> String {
        format!("{id}.json")
    }
}

impl Record for Collection {
    type Id = CollectionId;
    const FORMAT: u64 = DATED as u64;
    /// `added` can spell one item ID in two ways, and which time counts depends on their order.
    const DIRECT: bool = false;

    fn id(&self) -> CollectionId {
        self.id
    }

    fn validate(&self) -> std::result::Result<(), RecordError> {
        let mut items = BTreeSet::new();
        if self.format == Self::format_of(&self.added)
            && self.items.iter().all(|item| items.insert(item))
            && self.added.keys().all(|item| items.contains(item))
        {
            Ok(())
        } else {
            Err(RecordError::Collection)
        }
    }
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
