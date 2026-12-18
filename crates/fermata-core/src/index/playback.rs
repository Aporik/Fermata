//! Where the person stopped each item, and how loud each version is. Neither is Archive data, so
//! a copied Archive starts without them.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::archive::{ItemId, VersionId};

impl Workspace {
    /// Seconds in the item's clock where playback stopped, if it should resume there.
    pub fn position(&self, item: ItemId) -> Result<Option<f64>> {
        Ok(self
            .db
            .query_row(
                "SELECT seconds FROM positions WHERE item = ?1",
                [item.to_string()],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_position(&mut self, item: ItemId, seconds: f64, at: Timestamp) -> Result<()> {
        self.db.execute(
            "INSERT INTO positions (item, seconds, at) VALUES (?1, ?2, ?3)
             ON CONFLICT (item) DO UPDATE SET seconds = excluded.seconds, at = excluded.at",
            params![item.to_string(), seconds, at.to_string()],
        )?;
        Ok(())
    }

    /// Forgets where playback stopped, so the item plays from its start.
    pub fn clear_position(&mut self, item: ItemId) -> Result<()> {
        self.db
            .execute("DELETE FROM positions WHERE item = ?1", [item.to_string()])?;
        Ok(())
    }

    /// The integrated loudness of a version in LUFS. `Some(None)` once a measurement found no
    /// value, which is never retried. `None` until measured.
    pub fn loudness(&self, version: VersionId) -> Result<Option<Option<f64>>> {
        Ok(self
            .db
            .query_row(
                "SELECT lufs FROM loudness WHERE version = ?1",
                [version.to_string()],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_loudness(&mut self, version: VersionId, lufs: Option<f64>) -> Result<()> {
        self.db.execute(
            "INSERT INTO loudness (version, lufs) VALUES (?1, ?2)
             ON CONFLICT (version) DO UPDATE SET lufs = excluded.lufs",
            params![version.to_string(), lufs],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::archive::{Archive, Channel, Item};

    fn version(n: u32) -> VersionId {
        format!("00000000-0000-0000-0000-{n:012}").parse().unwrap()
    }

    #[test]
    fn positions_and_loudness_survive_a_rebuild_and_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.db");
        let mut workspace = Workspace::open(&path).unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let item = Item::new("Video", None);
        let _saved = archive.create_channel(&channel, &mut workspace).unwrap();
        let _saved = archive
            .create_item(channel.id(), &item, None, &[], &mut workspace)
            .unwrap();
        let (loud, silent) = (version(1), version(2));

        workspace
            .set_position(item.id(), 700.0, Timestamp::now())
            .unwrap();
        workspace
            .set_position(item.id(), 812.5, Timestamp::now())
            .unwrap();
        workspace.set_loudness(loud, Some(-9.5)).unwrap();
        workspace.set_loudness(silent, None).unwrap();
        archive.reindex(&mut workspace).unwrap();
        drop(workspace);

        let mut workspace = Workspace::open(&path).unwrap();
        assert_eq!(workspace.position(item.id()).unwrap(), Some(812.5));
        assert_eq!(workspace.loudness(loud).unwrap(), Some(Some(-9.5)));
        assert_eq!(workspace.loudness(silent).unwrap(), Some(None));
        assert_eq!(workspace.loudness(version(3)).unwrap(), None);
        workspace.clear_position(item.id()).unwrap();
        assert_eq!(workspace.position(item.id()).unwrap(), None);
    }

    #[test]
    fn a_schema_9_workspace_gains_positions_and_loudness() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.db");
        let mut workspace = Workspace::open(&path).unwrap();
        workspace.set_setting("theme", "dark").unwrap();
        drop(workspace);
        let old = Connection::open(&path).unwrap();
        old.execute_batch("DROP TABLE positions; DROP TABLE loudness; PRAGMA user_version = 9;")
            .unwrap();
        drop(old);

        let mut workspace = Workspace::open(&path).unwrap();
        assert_eq!(workspace.setting("theme").unwrap().as_deref(), Some("dark"));
        let item = Item::new("Video", None).id();
        assert_eq!(workspace.position(item).unwrap(), None);
        workspace
            .set_position(item, 900.0, Timestamp::now())
            .unwrap();
        assert_eq!(workspace.position(item).unwrap(), Some(900.0));
        let version: i64 = workspace
            .db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 10);
    }
}
