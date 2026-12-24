//! What YouTube's listings show of an item that its record does not keep: whether it is for
//! members only, whether it is a collaboration, and which tab it belongs to when no tab lists it
//! yet. Disposable: the next listing tells it again.

use std::collections::HashMap;

use rusqlite::params;

use super::{Result, Transaction, Workspace};
use crate::archive::{ItemId, Tab};

pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS marks;
    CREATE TABLE marks (
        item TEXT PRIMARY KEY, members INTEGER, collaboration INTEGER, tab TEXT
    ) STRICT;
";
/// Added by schema 28.
pub(super) const TAB: &str = "ALTER TABLE marks ADD COLUMN tab TEXT;";

/// What one listing shows. `None` says nothing, and leaves what another listing showed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub members: Option<bool>,
    pub collaboration: Option<bool>,
    /// The tab that a feed or the members listing gives away. A tab listing tells it by its order.
    pub tab: Option<Tab>,
}

/// What is known of an item. An item that no listing showed is neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub members: bool,
    pub collaboration: bool,
    /// The tab that its `info.json` tells, or else a feed or the members listing.
    pub tab: Option<Tab>,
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
    /// The items with any mark, all or only those of `asked` that have one, as
    /// [`Self::read_rows`] takes them. An item that no listing told of is for members when its
    /// `info.json` says so, and the tab in its `info.json` outranks what a listing told.
    pub(super) fn read_marks(&self, asked: Option<&str>) -> Result<HashMap<ItemId, Marks>> {
        self.read_rows(
            "SELECT key, members, collaboration, tab FROM (
                SELECT marks.item AS key,
                    COALESCE(marks.members, infos.members, 0) AS members,
                    COALESCE(collaboration, 0) AS collaboration,
                    COALESCE(infos.tab, marks.tab) AS tab
                FROM marks LEFT JOIN infos ON infos.item = marks.item
                UNION ALL
                SELECT item, members, 0, tab FROM infos WHERE item NOT IN (SELECT item FROM marks)
             ) WHERE members OR collaboration OR tab IS NOT NULL",
            asked,
            |row| {
                let tab = row.get::<_, Option<String>>(3)?;
                let marks = Marks {
                    members: row.get(1)?,
                    collaboration: row.get(2)?,
                    tab: tab.map(|tab| serde_json::from_str(&tab)).transpose()?,
                };
                Ok((row.get::<_, String>(0)?.parse()?, marks))
            },
        )
    }

    /// Keeps what a listing showed of `item`. Returns whether it told anything new.
    pub(crate) fn note_marks(&mut self, item: ItemId, seen: Seen) -> Result<bool> {
        if seen == Seen::default() {
            return Ok(false);
        }
        let tab = (seen.tab.as_ref()).map(serde_json::to_string).transpose()?;
        let changed = self.db.execute(
            "INSERT INTO marks (item, members, collaboration, tab) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (item) DO UPDATE SET
                members = COALESCE(excluded.members, members),
                collaboration = COALESCE(excluded.collaboration, collaboration),
                tab = COALESCE(excluded.tab, tab)
             WHERE members IS NOT COALESCE(excluded.members, members)
                OR collaboration IS NOT COALESCE(excluded.collaboration, collaboration)
                OR tab IS NOT COALESCE(excluded.tab, tab)",
            params![item.to_string(), seen.members, seen.collaboration, tab],
        )?;
        Ok(changed > 0)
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
            tab: None,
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
            let found = workspace.read_marks(None).unwrap().get(&id).copied();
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

        assert!(workspace.note_marks(id, seen(Some(false), None)).unwrap());
        assert_eq!(marks(&workspace), Some((false, true)));
        assert!(workspace.note_marks(id, seen(Some(true), None)).unwrap());

        archive.reindex(&mut workspace).unwrap();
        assert_eq!(marks(&workspace), Some((true, true)));

        // The info told no tab, so what a listing gives away counts until one does.
        let short = Seen {
            tab: Some(Tab::Shorts),
            ..Seen::default()
        };
        assert_eq!(workspace.said_tab(id).unwrap(), None);
        assert!(workspace.note_marks(id, short).unwrap());
        assert!(!workspace.note_marks(id, short).unwrap());
        assert_eq!(marks(&workspace), Some((true, true)));
        assert_eq!(workspace.said_tab(id).unwrap(), Some(Tab::Shorts));
        assert_eq!(
            workspace.read_marks(None).unwrap()[&id].tab,
            Some(Tab::Shorts)
        );
        let info = Info {
            tab: Some(Tab::Live),
            ..Info::default()
        };
        workspace.save_info(id, "info.json", info).unwrap();
        assert_eq!(workspace.said_tab(id).unwrap(), Some(Tab::Live));
        assert_eq!(
            workspace.read_marks(None).unwrap()[&id].tab,
            Some(Tab::Live)
        );
    }
}
