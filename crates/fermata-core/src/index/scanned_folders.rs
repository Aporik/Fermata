//! What scans of the Archive read of its item folders, so that a later scan opens no file of a
//! folder whose listing stays the same. Only scans read and write these rows, and
//! `archive::item_folders` decides what they hold. Without a row a scan reads the folder.

use rusqlite::{Connection, OptionalExtension, params};

use super::{Result, Workspace, require_archive};
use crate::archive::ArchiveId;

/// Added by schema 39.
pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS scanned_folders;
    DROP TABLE IF EXISTS scanned_folders_scheme;
    CREATE TABLE scanned_folders (
        folder TEXT PRIMARY KEY, listing BLOB NOT NULL, files BLOB NOT NULL, captions TEXT
    ) STRICT;
    CREATE TABLE scanned_folders_scheme (scheme TEXT NOT NULL) STRICT;
";

/// One item folder as a scan read it.
#[derive(Debug)]
pub(crate) struct ScannedFolder {
    /// Relative to the Archive root, separated by `/`.
    pub folder: String,
    /// The digest of what listing the folder shows.
    pub listing: Vec<u8>,
    /// Its record files, compressed.
    pub files: Vec<u8>,
    /// The stamp of its caption files, if it has any.
    pub captions: Option<String>,
}

/// What one scan makes of the rows it found.
#[derive(Debug)]
pub(crate) struct ScanChanges {
    /// How the rows were made. A Workspace with rows of another scheme drops them all.
    pub scheme: String,
    /// The scan did not see that the Workspace's rows are of [`Self::scheme`].
    pub unsure: bool,
    /// Folders whose rows no longer hold.
    pub gone: Vec<String>,
    pub read: Vec<ScannedFolder>,
}

impl ScanChanges {
    pub fn is_empty(&self) -> bool {
        !self.unsure && self.gone.is_empty() && self.read.is_empty()
    }
}

impl Workspace {
    /// Hands `each` one row at a time, so that the table is never in memory. Returns whether the
    /// rows are `archive`'s and of `scheme`, and hands over none that are not.
    pub(crate) fn scanned_folders(
        &self,
        archive: ArchiveId,
        scheme: &str,
        mut each: impl FnMut(ScannedFolder),
    ) -> Result<bool> {
        if self.indexed_archive()? != Some(archive)
            || stored_scheme(&self.db)?.as_deref() != Some(scheme)
        {
            return Ok(false);
        }
        let select = "SELECT folder, listing, files, captions FROM scanned_folders";
        let mut statement = self.db.prepare(select)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            each(ScannedFolder {
                folder: row.get(0)?,
                listing: row.get(1)?,
                files: row.get(2)?,
                captions: row.get(3)?,
            });
        }
        Ok(true)
    }

    pub(crate) fn save_scan(&mut self, archive: ArchiveId, changes: &ScanChanges) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        if stored_scheme(&tx)?.as_ref() != Some(&changes.scheme) {
            tx.execute_batch("DELETE FROM scanned_folders; DELETE FROM scanned_folders_scheme;")?;
            let insert = "INSERT INTO scanned_folders_scheme (scheme) VALUES (?1)";
            tx.execute(insert, [&changes.scheme])?;
        }
        for folder in &changes.gone {
            tx.prepare_cached("DELETE FROM scanned_folders WHERE folder = ?1")?
                .execute([folder])?;
        }
        for row in &changes.read {
            tx.prepare_cached(
                "INSERT INTO scanned_folders (folder, listing, files, captions)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (folder) DO UPDATE SET listing = excluded.listing,
                     files = excluded.files, captions = excluded.captions",
            )?
            .execute(params![row.folder, row.listing, row.files, row.captions])?;
        }
        Ok(tx.commit()?)
    }
}

fn stored_scheme(db: &Connection) -> Result<Option<String>> {
    let select = "SELECT scheme FROM scanned_folders_scheme";
    Ok(db.query_row(select, [], |row| row.get(0)).optional()?)
}

#[cfg(test)]
impl Workspace {
    /// The folder of each row, sorted.
    pub(crate) fn scanned_paths(&self) -> Vec<String> {
        let select = "SELECT folder FROM scanned_folders ORDER BY folder";
        let mut statement = self.db.prepare(select).unwrap();
        let paths = statement.query_map([], |row| row.get(0)).unwrap();
        paths.collect::<rusqlite::Result<_>>().unwrap()
    }

    pub(crate) fn pretend_scanned_scheme(&self, scheme: &str) {
        let update = "UPDATE scanned_folders_scheme SET scheme = ?1";
        assert_eq!(self.db.execute(update, [scheme]).unwrap(), 1);
    }
}
