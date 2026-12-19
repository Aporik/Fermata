//! Where the person stopped each item, and how loud each version is. Neither is Archive data, so
//! a copied Archive starts without them.

use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::archive::{ItemId, VersionId};
use crate::loudness::Loudness;

impl Workspace {
    /// Seconds in the item's clock where playback last was.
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

    pub fn set_position(&mut self, item: ItemId, seconds: f64) -> Result<()> {
        self.db.execute(
            "INSERT INTO positions (item, seconds) VALUES (?1, ?2)
             ON CONFLICT (item) DO UPDATE SET seconds = excluded.seconds",
            params![item.to_string(), seconds],
        )?;
        Ok(())
    }

    /// A version's loudness, or `None` until it is measured. A version without sound is stored
    /// with no value and never measured again.
    pub fn loudness(&self, version: VersionId) -> Result<Option<Loudness>> {
        let lufs: Option<Option<f64>> = self
            .db
            .query_row(
                "SELECT lufs FROM loudness WHERE version = ?1",
                [version.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(lufs.map(|lufs| lufs.map_or(Loudness::Silent, Loudness::Lufs)))
    }

    pub fn set_loudness(&mut self, version: VersionId, loudness: Loudness) -> Result<()> {
        let lufs = match loudness {
            Loudness::Lufs(lufs) => Some(lufs),
            Loudness::Silent => None,
        };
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

        workspace.set_position(item.id(), 700.0).unwrap();
        workspace.set_position(item.id(), 812.5).unwrap();
        workspace.set_loudness(loud, Loudness::Lufs(-9.5)).unwrap();
        workspace.set_loudness(silent, Loudness::Silent).unwrap();
        archive.reindex(&mut workspace).unwrap();
        drop(workspace);

        let workspace = Workspace::open(&path).unwrap();
        assert_eq!(workspace.position(item.id()).unwrap(), Some(812.5));
        assert_eq!(
            workspace.loudness(loud).unwrap(),
            Some(Loudness::Lufs(-9.5))
        );
        assert_eq!(workspace.loudness(silent).unwrap(), Some(Loudness::Silent));
        assert_eq!(workspace.loudness(version(3)).unwrap(), None);
    }

    #[test]
    fn a_schema_9_workspace_gains_positions_and_loudness() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.db");
        let mut workspace = Workspace::open(&path).unwrap();
        workspace.set_setting("theme", "dark").unwrap();
        drop(workspace);
        let old = Connection::open(&path).unwrap();
        old.execute_batch("DROP TABLE setlist_lines; DROP TABLE setlist_checks; DROP TABLE broadcast_times; DROP TABLE music; DROP TABLE post_sources; DROP TABLE post_image_jobs; DROP TABLE posts; DROP TABLE playlists; DROP TABLE positions; DROP TABLE loudness; PRAGMA user_version = 9;")
            .unwrap();
        drop(old);

        let mut workspace = Workspace::open(&path).unwrap();
        assert_eq!(workspace.setting("theme").unwrap().as_deref(), Some("dark"));
        let item = Item::new("Video", None).id();
        assert_eq!(workspace.position(item).unwrap(), None);
        workspace.set_position(item, 900.0).unwrap();
        assert_eq!(workspace.position(item).unwrap(), Some(900.0));
        let version: i64 = workspace
            .db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, crate::index::SCHEMA_VERSION);
    }
}
