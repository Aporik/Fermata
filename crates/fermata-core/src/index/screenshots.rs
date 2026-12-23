//! Which moment each screenshot shows. The PNGs live in the person's Pictures and the links only
//! here, so a copied Archive starts without them.

use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use super::{Result, Workspace};
use crate::archive::{ItemId, VersionId};

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS screenshots (
        id TEXT PRIMARY KEY,
        file TEXT NOT NULL,
        item TEXT NOT NULL,
        version TEXT,
        seconds REAL NOT NULL
    ) STRICT;
";

/// What was on screen when a screenshot was taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub item: ItemId,
    /// The version that played alone. `None` for the item as it plays.
    pub version: Option<VersionId>,
    /// In the version's own seconds when it played alone, else in the item's clock.
    pub seconds: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screenshot {
    /// Random, so an address made from it never names another picture.
    pub id: String,
    /// The PNG's name as saved, which the person may have moved or deleted since.
    pub file: String,
    pub moment: Moment,
}

impl Workspace {
    pub fn add_screenshot(&mut self, file: &str, moment: Moment) -> Result<()> {
        self.db.execute(
            "INSERT INTO screenshots (id, file, item, version, seconds) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                Uuid::new_v4().to_string(),
                file,
                moment.item.to_string(),
                moment.version.map(|version| version.to_string()),
                moment.seconds,
            ],
        )?;
        Ok(())
    }

    /// Every screenshot, newest first.
    pub fn screenshots(&self) -> Result<Vec<Screenshot>> {
        let mut statement = self.db.prepare(
            "SELECT id, file, item, version, seconds FROM screenshots ORDER BY rowid DESC",
        )?;
        let mut rows = statement.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            found.push(screenshot(row)?);
        }
        Ok(found)
    }

    /// Forgets the screenshots `ids`, all or none. One already gone is not an error.
    pub fn remove_screenshots(&mut self, ids: &[String]) -> Result<()> {
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM screenshots WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The PNG's name of the screenshot `id`.
    pub fn screenshot_file(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT file FROM screenshots WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?)
    }
}

fn screenshot(row: &Row) -> Result<Screenshot> {
    let version: Option<String> = row.get(3)?;
    Ok(Screenshot {
        id: row.get(0)?,
        file: row.get(1)?,
        moment: Moment {
            item: row.get::<_, String>(2)?.parse()?,
            version: version.map(|version| version.parse()).transpose()?,
            seconds: row.get(4)?,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Archive, Channel, Item};

    #[test]
    fn screenshots_list_newest_first_and_survive_a_rebuild_and_a_reopen() {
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
        let version: VersionId = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        let on_item = Moment {
            item: item.id(),
            version: None,
            seconds: 62.25,
        };
        let alone = Moment {
            version: Some(version),
            seconds: 0.0,
            ..on_item
        };
        workspace
            .add_screenshot("Video 0-01-02.png", on_item)
            .unwrap();
        workspace
            .add_screenshot("Video 0-00-00.png", alone)
            .unwrap();
        archive.reindex(&mut workspace).unwrap();
        drop(workspace);

        let mut workspace = Workspace::open(&path).unwrap();
        let found = workspace.screenshots().unwrap();
        let moments: Vec<_> = found.iter().map(|one| one.moment).collect();
        assert_eq!(moments, [alone, on_item]);
        assert_eq!(
            workspace.screenshot_file(&found[1].id).unwrap().as_deref(),
            Some("Video 0-01-02.png")
        );
        assert_eq!(workspace.screenshot_file("1").unwrap(), None);
        for _ in 0..2 {
            workspace
                .remove_screenshots(std::slice::from_ref(&found[1].id))
                .unwrap();
            assert_eq!(workspace.screenshots().unwrap(), found[..1]);
        }
    }
}
