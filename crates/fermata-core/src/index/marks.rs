//! What YouTube's listings show of an item that its record does not keep: whether it is for
//! members only, and whether it is a collaboration. Disposable: the next listing tells it again.

use std::collections::HashMap;

use rusqlite::params;

use super::{Result, Transaction, Workspace};
use crate::archive::ItemId;

pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS marks;
    CREATE TABLE marks (
        item TEXT PRIMARY KEY, members INTEGER, collaboration INTEGER
    ) STRICT;
";

/// What one listing shows. `None` says nothing, and leaves what another listing showed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub members: Option<bool>,
    pub collaboration: Option<bool>,
}

/// What is known of an item. An item that no listing showed is neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub members: bool,
    pub collaboration: bool,
}

/// Forgets items that left the catalog.
pub(super) fn rebuild(tx: &Transaction) -> Result<()> {
    tx.execute(
        "DELETE FROM marks WHERE item NOT IN (SELECT id FROM items)",
        [],
    )?;
    Ok(())
}

impl Workspace {
    /// The items with any mark. An item that no listing told of is for members when its
    /// `info.json` says so.
    pub(super) fn marks(&self) -> Result<HashMap<ItemId, Marks>> {
        let mut statement = self.db.prepare_cached(
            "SELECT item, members, collaboration FROM (
                SELECT marks.item AS item,
                    COALESCE(marks.members, infos.members, 0) AS members,
                    COALESCE(collaboration, 0) AS collaboration
                FROM marks LEFT JOIN infos ON infos.item = marks.item
                UNION ALL
                SELECT item, members, 0 FROM infos WHERE item NOT IN (SELECT item FROM marks)
             ) WHERE members OR collaboration",
        )?;
        let mut rows = statement.query([])?;
        let mut found = HashMap::new();
        while let Some(row) = rows.next()? {
            let marks = Marks {
                members: row.get(1)?,
                collaboration: row.get(2)?,
            };
            found.insert(row.get::<_, String>(0)?.parse()?, marks);
        }
        Ok(found)
    }

    /// Keeps what a listing showed of `item`. Returns whether that changed one of its marks.
    pub(crate) fn note_marks(&mut self, item: ItemId, seen: Seen) -> Result<bool> {
        if seen == Seen::default() {
            return Ok(false);
        }
        let id = item.to_string();
        let tx = self.write()?;
        let stored = {
            let mut statement =
                tx.prepare_cached("SELECT members, collaboration FROM marks WHERE item = ?1")?;
            let mut rows = statement.query([&id])?;
            match rows.next()? {
                Some(row) => Seen {
                    members: row.get(0)?,
                    collaboration: row.get(1)?,
                },
                None => Seen::default(),
            }
        };
        let next = Seen {
            members: seen.members.or(stored.members),
            collaboration: seen.collaboration.or(stored.collaboration),
        };
        if next == stored {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO marks (item, members, collaboration) VALUES (?1, ?2, ?3)
             ON CONFLICT (item) DO UPDATE SET
                members = excluded.members, collaboration = excluded.collaboration",
            params![id, next.members, next.collaboration],
        )?;
        tx.commit()?;
        let shown = |seen: Seen| (seen.members == Some(true), seen.collaboration == Some(true));
        Ok(shown(next) != shown(stored))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Archive, Channel, Item};
    use crate::index::Info;

    fn seen(members: Option<bool>, collaboration: Option<bool>) -> Seen {
        Seen {
            members,
            collaboration,
        }
    }

    #[test]
    fn a_listing_outranks_the_info_and_silence_keeps_what_was_shown() {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("ws")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let item = Item::new("Video", None);
        let id = item.id();
        let _saved = archive.create_channel(&channel, &mut workspace).unwrap();
        let _saved = archive
            .create_item(channel.id(), &item, None, &[], &mut workspace)
            .unwrap();
        let marks = |workspace: &Workspace| {
            let found = workspace.marks().unwrap().get(&id).copied();
            found.map(|marks| (marks.members, marks.collaboration))
        };
        assert_eq!(marks(&workspace), None);

        let info = Info {
            members: true,
            ..Info::default()
        };
        workspace.save_info(id, "info.json", info).unwrap();
        assert_eq!(marks(&workspace), Some((true, false)));

        assert!(workspace.note_marks(id, seen(None, Some(true))).unwrap());
        assert_eq!(marks(&workspace), Some((true, true)));
        assert!(!workspace.note_marks(id, seen(None, None)).unwrap());
        assert!(!workspace.note_marks(id, seen(None, Some(true))).unwrap());

        workspace.note_marks(id, seen(Some(false), None)).unwrap();
        assert_eq!(marks(&workspace), Some((false, true)));
        assert!(workspace.note_marks(id, seen(Some(true), None)).unwrap());

        archive.reindex(&mut workspace).unwrap();
        assert_eq!(marks(&workspace), Some((true, true)));
    }
}
