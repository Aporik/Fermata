//! What the Archive's records tell of a picked file: whether its bytes are those of a saved
//! version, and which item misses a file.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::MediaKind;
use crate::archive::{
    Archive, Item, ItemEntry, ItemId, Version, VersionId, is_absent, names::folded,
};

/// What a record's hash describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hashed {
    /// The local file that an import copied into Matroska.
    Source,
    /// The file that a download saved.
    Saved,
}

/// The bytes of a version, as its item's record describes them.
#[derive(Clone, Debug)]
pub(super) struct Known {
    pub item: ItemId,
    pub version: VersionId,
    pub kind: MediaKind,
    pub hashed: Hashed,
    pub sha256: String,
    /// The name of an imported file.
    pub name: Option<String>,
    /// Where the item lists the version's file. `None` once it is discarded.
    file: Option<PathBuf>,
}

impl Known {
    /// The item lists the version, and nothing has its file name.
    pub fn is_missing(&self) -> bool {
        self.file.as_deref().is_some_and(is_absent)
    }
}

/// The versions whose bytes a record describes, by their size.
pub(super) type KnownFiles = HashMap<u64, Vec<Known>>;

pub(super) fn known_files(archive: &Archive) -> KnownFiles {
    let mut files = KnownFiles::new();
    for entry in archive.catalog().items.values() {
        let record = &entry.record;
        let imports = (record.imports.iter())
            .map(|i| (i.version, i.size, &i.sha256, Hashed::Source, Some(&i.name)));
        let downloads = (record.downloads().iter())
            .map(|d| (d.version, d.size, &d.sha256, Hashed::Saved, None));
        for (version, size, sha256, hashed, name) in imports.chain(downloads) {
            let listed = record.versions().iter().find(|one| one.id == version);
            files.entry(size).or_default().push(Known {
                item: record.id(),
                version,
                kind: listed.map_or(MediaKind::Video, |listed| listed.kind),
                hashed,
                sha256: sha256.clone(),
                name: name.cloned(),
                file: listed.map(|listed| {
                    let folder = archive.root().join(&entry.folder);
                    folder.join(listed.file_name())
                }),
            });
        }
    }
    files
}

/// Whether the folder of `entry` lacks the file of a version that its record lists.
pub(super) fn misses_media(archive: &Archive, entry: &ItemEntry) -> bool {
    let folder = archive.root().join(&entry.folder);
    (entry.record.versions().iter()).any(|version| is_absent(&folder.join(version.file_name())))
}

/// Whether `entry` takes another version by import: it has none, or misses the file of one.
pub(super) fn takes_media(archive: &Archive, entry: &ItemEntry) -> bool {
    entry.record.versions().is_empty() || misses_media(archive, entry)
}

/// The item that misses a file and holds `path`, an existing file that its record does not list.
pub(super) fn holder(archive: &Archive, path: &Path) -> Option<ItemId> {
    let (parent, name) = (path.parent()?, folded(&path.file_name()?.to_string_lossy()));
    let root = fs::canonicalize(archive.root()).ok()?;
    let below = fs::canonicalize(parent).ok()?;
    let below = folded(&below.strip_prefix(root).ok()?.to_string_lossy()).replace('\\', "/");
    let lists = |item: &Item| {
        let same = |version: &Version| folded(version.file_name()) == name;
        // The same name in another Unicode form is another file.
        let there = |version: &Version| !is_absent(&parent.join(version.file_name()));
        (item.versions().iter()).any(|version| same(version) && there(version))
            || (item.trash().iter()).any(|trashed| same(&trashed.version))
    };
    (archive.catalog().items.values())
        .find(|entry| folded(&entry.folder) == below)
        .filter(|entry| !lists(&entry.record) && misses_media(archive, entry))
        .map(|entry| entry.record.id())
}
