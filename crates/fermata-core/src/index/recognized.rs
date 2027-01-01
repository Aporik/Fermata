//! Captions recognized on this PC, by version and chunk, and the items whose recognition the person
//! asked for and has not stopped. The Archive keeps neither.

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use super::{Catalog, Result, Transaction, Workspace, prune};
use crate::archive::{ItemId, VersionId};
use crate::captions::file::Cue;

/// The model, then the revision of the rules that cut its chunks and cues. Raise the revision with
/// any change to them: rows made otherwise are not read.
const MADE: &str = "Haas-ja-v1.5-int8/1";

/// Added by schema 40.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS recognized_captions (
        version TEXT NOT NULL,
        chunk INTEGER NOT NULL,
        made TEXT NOT NULL,
        cues TEXT NOT NULL,
        PRIMARY KEY (version, chunk)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS recognition_asks (item TEXT PRIMARY KEY) STRICT;
";

/// Drops rows made by other rules, rows of versions that are neither in an item nor in its trash,
/// and asks for items that left the catalog.
pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    tx.execute("DELETE FROM recognized_captions WHERE made <> ?1", [MADE])?;
    let versions = catalog.items.values().flat_map(|entry| {
        let trashed = entry.record.trash().iter().map(|trashed| &trashed.version);
        (entry.record.versions().iter().chain(trashed)).map(|version| &version.id)
    });
    prune(tx, "recognized_captions", "version", versions)?;
    prune(tx, "recognition_asks", "item", catalog.items.keys())
}

impl Workspace {
    /// Saves the cues of one chunk, on the version's own seconds. A chunk without speech has none
    /// and counts as done.
    pub fn save_recognized(&mut self, version: VersionId, chunk: u32, cues: &[Cue]) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT OR REPLACE INTO recognized_captions (version, chunk, made, cues)
                 VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![
                version.to_string(),
                chunk,
                MADE,
                serde_json::to_string(cues)?
            ])?;
        Ok(())
    }

    /// The recognized cues of each of `versions` that has any chunk, in the order of its seconds.
    pub fn recognized(&self, versions: &[VersionId]) -> Result<Vec<(VersionId, Vec<Cue>)>> {
        let mut statement = self.db.prepare_cached(
            "SELECT cues FROM recognized_captions WHERE version = ?1 AND made = ?2 ORDER BY chunk",
        )?;
        let mut found = Vec::new();
        for &version in versions {
            let rows = statement.query_map(params![version.to_string(), MADE], |row| {
                row.get::<_, String>(0)
            })?;
            let mut chunks: Vec<Vec<Cue>> = Vec::new();
            for cues in rows {
                chunks.push(serde_json::from_str(&cues?)?);
            }
            if !chunks.is_empty() {
                found.push((version, chunks.concat()));
            }
        }
        Ok(found)
    }

    /// The chunks of each of `versions` that are done.
    pub fn recognized_chunks(
        &self,
        versions: &[VersionId],
    ) -> Result<HashMap<VersionId, HashSet<u32>>> {
        let mut statement = self.db.prepare_cached(
            "SELECT chunk FROM recognized_captions WHERE version = ?1 AND made = ?2",
        )?;
        (versions.iter())
            .map(|&version| {
                let chunks = statement
                    .query_map(params![version.to_string(), MADE], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok((version, chunks))
            })
            .collect()
    }

    pub fn ask_recognition(&mut self, item: ItemId) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO recognition_asks (item) VALUES (?1)",
            [item.to_string()],
        )?;
        Ok(())
    }

    pub fn stop_recognition(&mut self, item: ItemId) -> Result<()> {
        self.db.execute(
            "DELETE FROM recognition_asks WHERE item = ?1",
            [item.to_string()],
        )?;
        Ok(())
    }

    /// Whether the person asked for the item's recognition and has not stopped it.
    pub fn recognition_asked(&self, item: ItemId) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM recognition_asks WHERE item = ?1")?
            .exists([item.to_string()])?)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use super::*;
    use crate::MediaKind;
    use crate::archive::{Archive, Channel, Item, Live, Origin, Reason};

    fn cue(start: f64, text: &str) -> Cue {
        Cue {
            start,
            end: start + 1.0,
            text: text.into(),
        }
    }

    fn version() -> VersionId {
        uuid::Uuid::new_v4().to_string().parse().unwrap()
    }

    #[test]
    fn rows_come_back_by_version_in_the_order_of_their_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let mut workspace = Workspace::open(dir.path().join("w.db")).unwrap();
        let [first, second, none] = [version(), version(), version()];
        let all = [first, second, none];
        workspace
            .save_recognized(first, 10, &[cue(260.0, "b")])
            .unwrap();
        workspace
            .save_recognized(first, 2, &[cue(52.0, "a")])
            .unwrap();
        workspace.save_recognized(second, 0, &[]).unwrap();
        assert_eq!(
            workspace.recognized(&all).unwrap(),
            [
                (first, vec![cue(52.0, "a"), cue(260.0, "b")]),
                (second, vec![])
            ]
        );
        let chunks = workspace.recognized_chunks(&all).unwrap();
        assert_eq!(chunks[&first], [2, 10].into());
        assert_eq!(chunks[&second], [0].into());
        assert!(chunks[&none].is_empty());

        workspace
            .db
            .execute("UPDATE recognized_captions SET made = 'other/1'", [])
            .unwrap();
        assert_eq!(workspace.recognized(&all).unwrap(), []);
        assert!(workspace.recognized_chunks(&all).unwrap()[&first].is_empty());
        workspace
            .save_recognized(first, 2, &[cue(52.0, "c")])
            .unwrap();
        assert_eq!(
            workspace.recognized(&all).unwrap(),
            [(first, vec![cue(52.0, "c")])]
        );
    }

    #[test]
    fn an_ask_lasts_until_it_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.db");
        let item = Item::new("Stream", None).id();
        let mut workspace = Workspace::open(&path).unwrap();
        assert!(!workspace.recognition_asked(item).unwrap());
        workspace.ask_recognition(item).unwrap();
        workspace.ask_recognition(item).unwrap();
        drop(workspace);
        let mut workspace = Workspace::open(&path).unwrap();
        assert!(workspace.recognition_asked(item).unwrap());
        workspace.stop_recognition(item).unwrap();
        assert!(!workspace.recognition_asked(item).unwrap());
    }

    #[test]
    fn schema_40_adds_the_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.db");
        let (version, item) = (version(), Item::new("Stream", None).id());
        let opened = |path: &Path| {
            let mut workspace = Workspace::open(path).unwrap();
            workspace.save_recognized(version, 0, &[]).unwrap();
            workspace.ask_recognition(item).unwrap();
            workspace
        };
        let workspace = opened(&path);
        workspace
            .db
            .execute_batch(
                "DROP TABLE recognized_captions; DROP TABLE recognition_asks;
                 PRAGMA user_version=39;",
            )
            .unwrap();
        drop(workspace);
        drop(opened(&path));
        let workspace = Workspace::open(&path).unwrap();
        assert_eq!(
            workspace.recognized(&[version]).unwrap(),
            [(version, vec![])]
        );
        assert!(workspace.recognition_asked(item).unwrap());
    }

    struct Fixture {
        archive: Archive,
        workspace: Workspace,
        /// Last, because Windows cannot delete files that the fields above hold open.
        dir: TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            Self {
                archive: Archive::create(dir.path().join("archive")).unwrap(),
                workspace: Workspace::open(dir.path().join("w.db")).unwrap(),
                dir,
            }
        }

        /// An item with two versions that have rows, and an ask.
        fn item(&mut self, title: &str) -> (ItemId, [VersionId; 2]) {
            let channel = Channel::new(title, vec![]);
            let (archive, workspace) = (&mut self.archive, &mut self.workspace);
            let _ = archive.create_channel(&channel, workspace).unwrap();
            let mut item = Item::new(title, None);
            item.live = Some(Live::Provisional);
            let media = [Origin::Recording, Origin::PostLive].map(|origin| {
                let media = archive.stage_media(MediaKind::Audio, origin).unwrap();
                fs::write(media.path(), "media").unwrap();
                media
            });
            let [first, second] = &media;
            let _ =
                (archive.create_item(channel.id(), &item, Some(first), &[], workspace)).unwrap();
            let _ = (archive.update_item(item.id(), Some(second), &[], workspace, |_| {})).unwrap();
            let versions = media.map(|media| media.version().id);
            for version in versions {
                workspace.save_recognized(version, 0, &[]).unwrap();
            }
            workspace.ask_recognition(item.id()).unwrap();
            (item.id(), versions)
        }

        fn reindex(&mut self) {
            self.archive.rescan().unwrap();
            self.archive.reindex(&mut self.workspace).unwrap();
        }

        fn kept(&self, version: VersionId) -> bool {
            !self.workspace.recognized(&[version]).unwrap().is_empty()
        }
    }

    #[test]
    fn a_rebuild_keeps_the_rows_of_versions_in_an_item_and_in_its_trash() {
        let mut f = Fixture::new();
        let (item, [recording, replay]) = f.item("Stream");
        let _ = (f.archive)
            .discard(
                item,
                &[recording],
                Reason::Covered,
                &mut f.workspace,
                |item| assert!(item.set_representative(replay)),
            )
            .unwrap();
        f.reindex();
        assert!(f.kept(recording) && f.kept(replay));
        assert!(f.workspace.recognition_asked(item).unwrap());

        let trash = f.archive.catalog().trash.iter();
        let paths: Vec<_> = trash.map(|entry| entry.path.clone()).collect();
        let _ = f.archive.delete_trash(&paths, &mut f.workspace).unwrap();
        assert!(f.kept(recording));
        f.reindex();
        assert!(!f.kept(recording) && f.kept(replay));
    }

    #[test]
    fn a_rebuild_drops_what_other_rules_made_and_what_an_item_leaves_behind() {
        let mut f = Fixture::new();
        let (gone, [lost, _]) = f.item("Gone");
        let (kept, [other, same]) = f.item("Kept");
        f.workspace
            .db
            .execute(
                "UPDATE recognized_captions SET made = 'other/1' WHERE version = ?1",
                [other.to_string()],
            )
            .unwrap();
        let folder = (f.dir.path().join("archive")).join(&f.archive.catalog().items[&gone].folder);
        fs::remove_dir_all(folder).unwrap();
        f.reindex();
        assert!(!f.kept(lost) && f.kept(same));
        assert!(!f.workspace.recognition_asked(gone).unwrap());
        assert!(f.workspace.recognition_asked(kept).unwrap());
        let count = "SELECT count(*) FROM recognized_captions";
        let count: i64 = (f.workspace.db)
            .query_row(count, [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }
}
