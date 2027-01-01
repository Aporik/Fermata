//! The caption files of an item, as the Workspace caches them.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::record::{Attachment, Item, ItemId};
use super::{Archive, scan::Catalog};
use crate::captions::{CaptionFile, caption_files, file};
use crate::index::Workspace;

/// Names how [`stamp`] reads caption files into the Workspace's cache. Change it too whenever other
/// attachments count as caption files or the same file gives other cues, since a scan keeps the
/// stamp of a folder whose listing stays the same.
pub(super) const DERIVATION: &str = "3";

/// A scan writes the captions of this many items to the index in one transaction, or fewer once
/// they hold this many cues.
const BATCH_ITEMS: usize = 64;
const BATCH_CUES: usize = 20_000;

/// The cues of an item's caption files in the item's order, as the Workspace caches them under
/// `stamp`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CachedCaptions {
    pub stamp: String,
    pub files: Vec<CaptionFile>,
}

/// A caption attachment whose file is there, with the file's size and modification time in
/// nanoseconds, which change when it does. `None` when they cannot be read.
type Found<'a> = (&'a Attachment, Option<(u64, u128)>);

/// The item's caption files in `dir`, whose file names are `names` if they are known. Their bytes
/// are not read, so a scan stays quick.
fn find<'a>(dir: &Path, item: &'a Item, names: Option<&BTreeSet<String>>) -> Vec<Found<'a>> {
    caption_files(item)
        .filter(|attachment| names.is_none_or(|names| names.contains(&attachment.file)))
        .filter_map(
            |attachment| match fs::metadata(dir.join(&attachment.file)) {
                Ok(found) => Some((attachment, Some(size_and_time(&found)))),
                Err(error) if error.kind() == ErrorKind::NotFound => None,
                Err(_) => Some((attachment, None)),
            },
        )
        .collect()
}

fn size_and_time(found: &fs::Metadata) -> (u64, u128) {
    let modified = (found.modified().ok())
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    (found.len(), modified)
}

/// The stamp of the item's caption files in `dir`, whose file names are `names`. `None` when the
/// item has none. And whether each of these files that `names` lists was there.
pub(super) fn read_stamp(
    dir: &Path,
    item: &Item,
    names: &BTreeSet<String>,
) -> (Option<String>, bool) {
    let found = find(dir, item, Some(names));
    let listed = caption_files(item).filter(|attachment| names.contains(&attachment.file));
    let there = found.iter().filter(|(_, file)| file.is_some());
    (stamp(&found), listed.count() == there.count())
}

/// Names the caption files by their names, kinds, sizes and modification times, so the Workspace
/// reads only items whose captions changed. `None` without any.
fn stamp(found: &[Found]) -> Option<String> {
    if found.is_empty() {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(DERIVATION.as_bytes());
    let mut part = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    };
    for (attachment, file) in found {
        part(attachment.file.as_bytes());
        part(
            serde_json::to_string(&attachment.kind)
                .unwrap_or_default()
                .as_bytes(),
        );
        match file {
            Some((size, modified)) => {
                part(&size.to_be_bytes());
                part(&modified.to_be_bytes());
            }
            None => part(&[]),
        }
    }
    Some(format!("{:x}", hash.finalize()))
}

/// What the Workspace caches of `item`, whose folder is `dir`. `None` when it has no caption file
/// or one cannot be read now.
fn read(dir: &Path, item: &Item) -> Option<CachedCaptions> {
    let found = find(dir, item, None);
    let stamp = stamp(&found)?;
    let files = (found.into_iter())
        .map(|(attachment, _)| {
            let bytes = fs::read(dir.join(&attachment.file)).ok()?;
            Some(CaptionFile {
                name: attachment.file.clone(),
                cues: file::cues(attachment, &bytes).unwrap_or_default(),
            })
        })
        .collect::<Option<_>>()?;
    Some(CachedCaptions { stamp, files })
}

impl Archive {
    /// Reads the item's caption files in `dir` and keeps their stamp in the catalog, or drops it
    /// when one cannot be read or the item has none.
    pub(super) fn cache_captions(&mut self, id: ItemId, dir: &Path) -> Option<CachedCaptions> {
        let Catalog {
            items, captions, ..
        } = &mut self.catalog;
        let cached = items.get(&id).and_then(|entry| read(dir, &entry.record));
        match &cached {
            Some(cached) => captions.insert(id, cached.stamp.clone()),
            None => captions.remove(&id),
        };
        cached
    }

    /// Reads the caption files of items whose cached cues are stale. An item with one that cannot
    /// be read now stays out of the index until the next scan finds it readable.
    pub(super) fn index_captions(&mut self, workspace: &mut Workspace) -> crate::index::Result<()> {
        let cached = workspace.caption_stamps()?;
        let stale: Vec<_> = (self.catalog.captions.iter())
            .filter(|(id, stamp)| cached.get(id) != Some(stamp))
            .map(|(id, _)| *id)
            .collect();
        let (mut batch, mut cues) = (Vec::new(), 0);
        for id in stale {
            let Some(entry) = self.catalog.items.get(&id) else {
                continue;
            };
            if let Some(read) = read(&self.root.join(&entry.folder), &entry.record) {
                cues += read.files.iter().map(|file| file.cues.len()).sum::<usize>();
                batch.push((id, read));
            }
            if batch.len() >= BATCH_ITEMS || cues >= BATCH_CUES {
                self.index_batch(std::mem::take(&mut batch), workspace)?;
                cues = 0;
            }
        }
        self.index_batch(batch, workspace)
    }

    fn index_batch(
        &mut self,
        batch: Vec<(ItemId, CachedCaptions)>,
        workspace: &mut Workspace,
    ) -> crate::index::Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        workspace.save_captions(self.id, batch.iter().map(|(id, read)| (*id, Some(read))))?;
        let stamps = batch.into_iter().map(|(id, read)| (id, read.stamp));
        self.catalog.captions.extend(stamps);
        Ok(())
    }
}
