//! Where a channel, a playlist, an item, and its media go, under the names that [`names`] makes.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::names;
use super::staging::Hold;
use super::*;

impl Archive {
    /// Moves items whose first save could not move them, as while a program had a file open.
    /// Where only another scan can tell what they changed, `kept` is for that one.
    pub(super) fn place_with(&mut self, kept: Option<Kept>) -> Result<()> {
        let waiting: Vec<_> = (self.catalog.items.iter())
            .filter(|(id, entry)| {
                unplaced(&entry.folder, **id) && !entry.record.versions().is_empty()
            })
            .map(|(id, entry)| (*id, entry.folder.clone(), entry.record.clone()))
            .collect();
        let mut moves = Vec::new();
        for (id, from, record) in waiting {
            let to = self.place(id, &record, &[])?;
            if to != from {
                moves.push((from, to));
            }
        }
        if moves.is_empty() {
            return Ok(());
        }
        if !self.follow(&moves) {
            return self.scan_again(kept);
        }
        // A disconnection looks like an empty trash.
        self.verify_root()
    }

    #[cfg(test)]
    pub(super) fn place_saved(&mut self) -> Result<()> {
        self.place_with(None)
    }

    /// Names the moved item folders in the last scan's problems and lists the trash again, as
    /// another scan would. Changes nothing and returns false where only a scan can tell.
    fn follow(&mut self, moves: &[(String, String)]) -> bool {
        // A move can take the place of an empty folder, which the scan reported as one without a
        // record, and the trash may be readable now.
        let taken: HashSet<_> = moves.iter().map(|(_, to)| names::folded(to)).collect();
        let gone = (self.catalog.problems.iter())
            .flat_map(|problem| &problem.folders)
            .any(|folder| folder == trash::TRASH || taken.contains(&names::folded(folder)));
        // Where the file system ignores case, the kind's folder can have another spelling.
        let spelled = moves.iter().all(|(_, to)| {
            let mut parts = to.rsplitn(3, '/').skip(1);
            let (Some(shelf), Some(channel)) = (parts.next(), parts.next()) else {
                return false;
            };
            scan::file_names(&self.root.join(channel)).is_ok_and(|names| names.contains(shelf))
        });
        if gone || !spelled {
            return false;
        }
        let Ok(trash) = trash::list(&self.root, &self.catalog) else {
            return false;
        };
        self.catalog.trash = trash;
        let named = self.catalog.problems.iter_mut();
        for folder in named.flat_map(|problem| &mut problem.folders) {
            let moved = moves.iter().find_map(|(from, to)| {
                let rest = folder.strip_prefix(from.as_str())?;
                (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
            });
            if let Some(moved) = moved {
                *folder = moved;
            }
        }
        true
    }

    /// Gives an item folder its readable name, once, and returns where the folder is. It stays
    /// under its ID while something pins it, or when no folder can take it or Windows refuses the
    /// move, which the next opening tries again. `staged` is what the save brings.
    pub(super) fn place(
        &mut self,
        id: ItemId,
        record: &Item,
        staged: &[StagedAttachment],
    ) -> Result<String> {
        let entry = self.catalog.items.get(&id).ok_or(Error::UnknownItem(id))?;
        let from = entry.folder.clone();
        if !unplaced(&from, id) || self.pins.contains(&id.to_string()) {
            return Ok(from);
        }
        let Ok(to) = self.named_folder(entry.owner, &from, record, staged) else {
            return Ok(from);
        };
        if fs::rename(self.root.join(&from), self.root.join(&to)).is_err() {
            return Ok(from);
        }
        if let Some(entry) = self.catalog.items.get_mut(&id) {
            entry.folder.clone_from(&to);
        }
        self.indexed = false;
        self.reached(Step::Placed)?;
        Ok(to)
    }

    /// A free name for the saved item in the channel folder it belongs in, which this creates.
    /// `from` is its folder by ID.
    pub(super) fn named_folder(
        &self,
        owner: ChannelId,
        from: &str,
        item: &Item,
        staged: &[StagedAttachment],
    ) -> Result<String> {
        let channel = (self.catalog.channels.get(&owner)).ok_or(Error::UnknownChannel(owner))?;
        let said = said(&self.root.join(from), item, staged);
        let shelf = Tab::of_saved(item, &channel.record, said).folder();
        let parent = format!("{}/{shelf}", channel.folder);
        let dir = self.root.join(&parent);
        ensure_dir(&dir)?;
        let taken = folded_names(&dir)?;
        let name = names::free_folder(&names::item_folder(item, &dir), |name| {
            // An interrupted creation leaves an empty folder, which a folder can replace.
            taken.contains(&names::folded(name)) && !is_empty(&dir.join(name)).unwrap_or(false)
        });
        Ok(format!("{parent}/{name}"))
    }

    /// The item's folder for something that keeps using it by path. A save does not move it until
    /// every [`Pin`] on it is dropped.
    pub fn pin_folder(&self, id: ItemId) -> Result<(PathBuf, Pin)> {
        let folder = self.item_folder(id)?;
        Ok((
            folder,
            Pin {
                _hold: self.pins.hold(vec![id.to_string()]),
            },
        ))
    }

    /// A free name for `staged` in the item's folder.
    pub(super) fn media_file(
        &self,
        item: &Item,
        folder: &str,
        staged: &StagedMedia,
    ) -> Result<String> {
        let dir = self.root.join(folder);
        let mut taken = folded_names(&dir)?;
        let trashed = item.trash().iter().map(|trashed| &trashed.version);
        let listed = item.versions().iter().chain(trashed);
        taken.extend(listed.map(|version| names::folded(version.file_name())));
        let name = if unplaced(folder, item.id()) {
            names::item_folder(item, &dir)
        } else {
            last_segment(folder).to_owned()
        };
        let extension = staged.version.kind.extension();
        Ok(names::media_file(
            item,
            &name,
            staged.version.origin,
            extension,
            |name| taken.contains(&names::folded(name)),
        ))
    }

    /// The folder of a new channel or playlist in `parent`. An interrupted creation leaves an
    /// empty one, or one that already holds the record.
    pub(super) fn owner_folder<R: FolderRecord>(
        &self,
        parent: &str,
        name: &str,
        id: R::Id,
    ) -> Result<String>
    where
        R::Id: std::fmt::Display,
    {
        let dir = self.root.join(parent);
        ensure_dir(&dir)?;
        let taken = folded_names(&dir)?;
        let name = names::owner_folder(name, id, |name| {
            let dir = dir.join(name);
            taken.contains(&names::folded(name))
                && !unclaimed::<R>(&dir)
                && !matches!(read_record::<R>(&dir, id), Ok(Some(_)))
        });
        Ok(format!("{parent}/{name}"))
    }
}

/// Keeps an item folder where it is until dropped.
#[derive(Debug)]
pub struct Pin {
    _hold: Hold,
}

/// Whether the item folder still has the item's own ID for a name, whatever it is in.
fn unplaced(folder: &str, id: ItemId) -> bool {
    last_segment(folder) == id.to_string()
}

fn last_segment(folder: &str) -> &str {
    folder.rsplit('/').next().unwrap_or(folder)
}

/// What the info.json that a save brings says, else the newest one the item lists. After an
/// error, `staged` can already be in the item folder.
fn said(folder: &Path, item: &Item, staged: &[StagedAttachment]) -> Option<Tab> {
    let staged = (staged.iter().rev())
        .filter(|staged| staged.attachment.kind == AttachmentKind::Info)
        .flat_map(|staged| [staged.path.clone(), folder.join(&staged.attachment.file)]);
    let listed = (item.attachments().iter().rev())
        .filter(|listed| listed.kind == AttachmentKind::Info)
        .map(|listed| folder.join(&listed.file));
    let info = staged.chain(listed).find_map(|path| fs::read(path).ok())?;
    Tab::said(&info)
}

/// The names in `dir` as [`names::folded`] compares them.
fn folded_names(dir: &Path) -> Result<HashSet<String>> {
    fs::read_dir(dir)
        .at(dir)?
        .map(|entry| Ok(names::folded(&entry.at(dir)?.file_name().to_string_lossy())))
        .collect()
}
