//! Saves the items of one listed page: each record as [`Archive::create_item`] and
//! [`Archive::update_item`] save it, then every row in one transaction.

use super::*;

/// Verifies the root and the owner once, before the first save that needs each.
/// [`Self::index`] ends it, also after a failed save, or the index lacks what was saved.
#[must_use]
pub(crate) struct Batch<'a> {
    archive: &'a mut Archive,
    owner: ChannelId,
    root_verified: bool,
    owner_verified: bool,
    rows: Vec<Unindexed>,
}

impl Archive {
    pub(crate) fn batch(&mut self, owner: ChannelId) -> Batch<'_> {
        Batch {
            archive: self,
            owner,
            root_verified: false,
            owner_verified: false,
            rows: Vec::new(),
        }
    }
}

impl Batch<'_> {
    pub(crate) fn catalog(&self) -> &Catalog {
        &self.archive.catalog
    }

    /// Saves an item that the catalog lacks.
    pub(crate) fn create_item(&mut self, item: &Item) -> Result<()> {
        self.archive.require_new(item)?;
        self.verify_root()?;
        let saved =
            (self.verify_owner()).and_then(|()| self.archive.add_item(self.owner, item, None, &[]));
        self.keep(saved)
    }

    pub(crate) fn update_item(&mut self, id: ItemId, edit: impl FnOnce(&mut Item)) -> Result<()> {
        self.verify_root()?;
        let read = self.archive.read_item_here(id);
        let saved = read.and_then(|(owner, folder, _, mut item)| {
            edit(&mut item);
            self.archive.save_item(owner, folder, item, None, &[])
        });
        self.keep(saved)
    }

    fn keep(&mut self, saved: Result<Unindexed>) -> Result<()> {
        match saved {
            Ok(row) => {
                self.rows.push(row);
                Ok(())
            }
            // A root that went away since the check says more than the file that it took along.
            Err(error) => self.archive.verify_root().and(Err(error)),
        }
    }

    fn verify_owner(&mut self) -> Result<()> {
        if !self.owner_verified {
            self.archive.verify_owner(self.owner)?;
            self.owner_verified = true;
        }
        Ok(())
    }

    fn verify_root(&mut self) -> Result<()> {
        if !self.root_verified {
            self.archive.verify_root()?;
            self.root_verified = true;
        }
        Ok(())
    }

    /// Writes the rows of the saved items and then what `note` adds, in one transaction. It
    /// commits what `note` wrote before an error. When the commit fails, it takes every row with
    /// it, and the next save or [`Archive::reindex`] brings the index up to date.
    pub(crate) fn index<T>(
        self,
        workspace: &mut Workspace,
        note: impl FnOnce(&mut Workspace) -> index::Result<T>,
    ) -> index::Result<T> {
        let Self { archive, rows, .. } = self;
        let committed = workspace.atomically(|workspace| {
            // `note` does not need rows that fail here, and the next save repairs them. It does
            // need the transaction, which SQLite itself ends for some errors of the disk.
            if !rows.is_empty()
                && let Saved::IndexStale(error) = archive.index_items(&rows, workspace)
                && !workspace.in_transaction()
            {
                return Err(error);
            }
            Ok(note(workspace))
        });
        if committed.is_err() && !rows.is_empty() {
            archive.indexed = false;
        }
        committed.and_then(|noted| noted)
    }
}
