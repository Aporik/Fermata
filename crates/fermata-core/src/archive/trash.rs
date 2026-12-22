//! Discarded versions in `trash/` at the Archive root.
//!
//! An item's `trash` list records each discarded version, why, and when. A discard saves the
//! record before it moves the file to `trash/<version-id>.<ext>`, and a restore moves the file back
//! before it saves the record, so an interruption leaves a file that the record still names, in
//! the item folder or in `trash/`, listed and restorable. A deletion deletes the file before the
//! record forgets it. Fermata deletes a discarded version [`TRASH_KEPT`] after its discard was saved.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use jiff::{SignedDuration, Timestamp};

use super::record::{
    DiscardError, FolderRecord, Item, ItemId, Reason, Record, Trashed, Version, VersionId,
};
use super::scan::Catalog;
use super::staging::size;
use super::{Archive, At, Error, Result, Saved, Step, ensure_dir, publish};
use crate::index::Workspace;

pub(super) const TRASH: &str = "trash";

/// A path to delete, and the trashed version of an item that it holds, if an item names it.
type Doomed = (Option<(ItemId, VersionId)>, String);

/// How long a discarded version stays restorable.
pub const TRASH_KEPT: SignedDuration = SignedDuration::from_hours(7 * 24);

/// A discarded version's file, or another entry of `trash/`.
#[derive(Clone, Debug, PartialEq)]
pub struct TrashEntry {
    /// Relative to the Archive root, separated by `/`. In the item folder after an interrupted
    /// discard or restore.
    pub path: String,
    /// Bytes. Every file in a folder counts.
    pub size: u64,
    /// `None` for an entry of `trash/` that no item names, which only the person deletes.
    pub origin: Option<TrashOrigin>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrashOrigin {
    pub item: ItemId,
    pub trashed: Trashed,
}

impl TrashEntry {
    /// When Fermata deletes it. `None` for an entry that no item names.
    pub fn expires(&self) -> Option<Timestamp> {
        let origin = self.origin.as_ref()?;
        origin.trashed.at.checked_add(TRASH_KEPT).ok()
    }
}

impl Catalog {
    /// Bytes in `trash/` and in discarded files that are still in item folders.
    pub fn trash_size(&self) -> u64 {
        self.trash.iter().map(|entry| entry.size).sum()
    }
}

/// Whether `version`, which `item` lists as trashed, still lies in the item folder, as after an
/// interrupted discard. A person can give another file its readable name, so a file there counts
/// only while `trash/` has none and no listed version misses its own. A discard or a deletion
/// would otherwise take that file.
pub(super) fn left_behind(root: &Path, folder: &str, item: &Item, version: &Version) -> bool {
    let has = |version: &Version| {
        let path = root.join(folder).join(version.file_name());
        path.try_exists().unwrap_or(false)
    };
    let trashed = root.join(TRASH).join(version.id_name()).try_exists();
    has(version) && matches!(trashed, Ok(false)) && item.versions().iter().all(has)
}

/// Reads names and sizes only. A trashed version whose file is gone is left out.
pub(super) fn list(root: &Path, catalog: &Catalog) -> io::Result<Vec<TrashEntry>> {
    let dir = root.join(TRASH);
    let mut found = BTreeMap::new();
    match fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                let size = size(&entry.path(), entry.file_type()?)?;
                found.insert(entry.file_name().to_string_lossy().into_owned(), size);
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut listed = Vec::new();
    for (id, item) in &catalog.items {
        for trashed in item.record.trash() {
            let name = trashed.version.id_name();
            let file = trashed.version.file_name();
            let (path, size) = match found.remove(&name) {
                Some(size) => (format!("{TRASH}/{name}"), size),
                None if !left_behind(root, &item.folder, &item.record, &trashed.version) => {
                    continue;
                }
                None => match fs::symlink_metadata(root.join(&item.folder).join(file)) {
                    Ok(metadata) => (format!("{}/{file}", item.folder), metadata.len()),
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(error) => return Err(error),
                },
            };
            let origin = TrashOrigin {
                item: *id,
                trashed: trashed.clone(),
            };
            listed.push(TrashEntry {
                path,
                size,
                origin: Some(origin),
            });
        }
    }
    for (name, size) in found {
        if !catalog.unresolved_trash.contains(&name) {
            listed.push(TrashEntry {
                path: format!("{TRASH}/{name}"),
                size,
                origin: None,
            });
        }
    }
    listed.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(listed)
}

impl Archive {
    /// Saves the item with `versions` under its `trash` list, then moves their files to `trash/`.
    /// `edit` runs first, so it can name another representative. Only [`Reason::Requested`]
    /// discards a download or an import. After an error, retry with the same arguments.
    pub fn discard(
        &mut self,
        id: ItemId,
        versions: &[VersionId],
        reason: Reason,
        workspace: &mut Workspace,
        edit: impl FnOnce(&mut Item),
    ) -> Result<Saved> {
        let (owner, folder, previous, mut record) = self.read_item(id)?;
        let dir = self.root.join(&folder);
        edit(&mut record);
        let at = Timestamp::now();
        for &version in versions {
            record
                .discard(version, reason, at)
                .map_err(|error| match error {
                    DiscardError::Unknown => Error::UnknownVersion(version),
                    DiscardError::Representative => Error::Representative(version),
                    DiscardError::Protected => Error::Protected(version),
                })?;
        }
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Item::FILE),
            source,
        })?;
        self.publish_record(&dir, &record, Some(previous))?;
        let names: Vec<_> = (record.trash().iter())
            .filter(|trashed| versions.contains(&trashed.version.id))
            .filter(|trashed| left_behind(&self.root, &folder, &record, &trashed.version))
            .map(|trashed| {
                (
                    trashed.version.file_name().to_owned(),
                    trashed.version.id_name(),
                )
            })
            .collect();
        // The catalog follows the saved record even when a move below fails.
        let saved = self.saved_item(owner, folder, record, workspace);
        let trash = self.root.join(TRASH);
        let moved = ensure_dir(&trash).and_then(|()| {
            names
                .iter()
                .try_for_each(|(file, name)| self.move_file(&dir.join(file), &trash.join(name)))
        });
        self.relist_trash();
        moved.map(|()| saved)
    }

    /// Moves a discarded version's file back to its item folder, then lists it under `versions`
    /// again. It becomes the representative only of an item without one. After an error, retry
    /// with the same arguments.
    pub fn restore(
        &mut self,
        id: ItemId,
        version: VersionId,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let (owner, folder, previous, mut record) = self.read_item(id)?;
        let dir = self.root.join(&folder);
        let Some(trashed) = record.trash().iter().find(|t| t.version.id == version) else {
            if record.versions().iter().any(|listed| listed.id == version) {
                let saved = self.saved_item(owner, folder, record, workspace);
                self.relist_trash();
                return Ok(saved);
            }
            return Err(Error::NotInTrash(version));
        };
        let (name, file) = (
            trashed.version.id_name(),
            trashed.version.file_name().to_owned(),
        );
        let left = left_behind(&self.root, &folder, &record, &trashed.version);
        // Nothing moves for a record that could not be read back.
        record.restore(version);
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Item::FILE),
            source,
        })?;
        let (source, target) = (self.root.join(TRASH).join(&name), dir.join(&file));
        match (
            source.try_exists().at(&source)?,
            target.try_exists().at(&target)?,
        ) {
            (true, true) => return Err(Error::Changed(target)),
            (false, false) => return Err(Error::NotInTrash(version)),
            (true, false) => self.move_file(&source, &target)?,
            // Moved before an interruption.
            (false, true) if left => {}
            (false, true) => return Err(Error::NotInTrash(version)),
        }
        self.publish_record(&dir, &record, Some(previous))?;
        let saved = self.saved_item(owner, folder, record, workspace);
        self.relist_trash();
        Ok(saved)
    }

    /// Deletes every discarded version whose discard was saved [`TRASH_KEPT`] or longer before `now`,
    /// then removes it from its item. Entries of `trash/` that no item names stay.
    pub fn delete_expired_trash(
        &mut self,
        now: Timestamp,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        self.verify_root()?;
        let expired = |trashed: &Trashed| {
            trashed
                .at
                .checked_add(TRASH_KEPT)
                .is_ok_and(|end| end <= now)
        };
        let mut chosen = Vec::new();
        for (id, entry) in &self.catalog.items {
            for trashed in entry.record.trash().iter().filter(|t| expired(t)) {
                let version = &trashed.version;
                let path = if left_behind(&self.root, &entry.folder, &entry.record, version) {
                    format!("{}/{}", entry.folder, version.file_name())
                } else {
                    format!("{TRASH}/{}", version.id_name())
                };
                chosen.push((Some((*id, version.id)), path));
            }
        }
        self.delete_chosen(chosen, &expired, workspace)
    }

    /// Deletes the [`Catalog::trash`] entries at `paths` now, as the person asks, and removes each
    /// discarded version from its item. Skips a path that the list does not hold.
    pub fn delete_trash(&mut self, paths: &[String], workspace: &mut Workspace) -> Result<Saved> {
        self.verify_root()?;
        let chosen = (self.catalog.trash.iter())
            .filter(|entry| paths.contains(&entry.path))
            .map(|entry| {
                let origin = entry.origin.as_ref();
                let named = origin.map(|o| (o.item, o.trashed.version.id));
                (named, entry.path.clone())
            })
            .collect();
        self.delete_chosen(chosen, &|_| true, workspace)
    }

    /// Deletes each entry's path, then forgets the version it names. Skips a version that the
    /// item on disk no longer lists under `trash` with `still`, so a catalog behind the record
    /// never deletes a listed version's file. Lists the trash again even after an error.
    fn delete_chosen(
        &mut self,
        chosen: Vec<Doomed>,
        still: &dyn Fn(&Trashed) -> bool,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let mut saved = Saved::Indexed;
        let delete = |archive: &mut Self| {
            for (named, path) in chosen {
                if let Some((item, version)) = named {
                    let (.., record) = archive.read_item(item)?;
                    let trashed = record.trash().iter().find(|t| t.version.id == version);
                    if !trashed.is_some_and(still) {
                        continue;
                    }
                }
                archive.delete(&path)?;
                if let Some((item, version)) = named {
                    saved = archive.forget(item, version, workspace)?;
                }
            }
            Ok(())
        };
        let result = delete(self);
        self.relist_trash();
        result.map(|()| saved)
    }

    /// Removes a deleted version from its item's `trash` list.
    fn forget(
        &mut self,
        id: ItemId,
        version: VersionId,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let (owner, folder, previous, mut record) = self.read_item(id)?;
        if record.forget(version) {
            let dir = self.root.join(&folder);
            self.publish_record(&dir, &record, Some(previous))?;
        }
        Ok(self.saved_item(owner, folder, record, workspace))
    }

    /// Deletes a file or folder relative to the root. One already gone is not an error.
    fn delete(&self, path: &str) -> Result<()> {
        let path = self.root.join(path);
        let result = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(error) => Err(error),
        };
        if let Err(error) = result
            && error.kind() != ErrorKind::NotFound
        {
            return Err(error).at(&path);
        }
        self.reached(Step::Deleted)
    }

    /// Moves a file within the Archive's volume. Nothing to move is not an error, so a retry
    /// after an interruption passes.
    fn move_file(&self, from: &Path, to: &Path) -> Result<()> {
        if !from.try_exists().at(from)? {
            return Ok(());
        }
        if to.try_exists().at(to)? {
            return Err(Error::Changed(to.to_owned()));
        }
        publish(from, to)?;
        self.reached(Step::Moved)
    }

    /// Keeps the earlier list when `trash/` cannot be read, since the write itself completed.
    /// The next scan reports it.
    fn relist_trash(&mut self) {
        if let Ok(trash) = list(&self.root, &self.catalog) {
            self.catalog.trash = trash;
        }
    }
}
