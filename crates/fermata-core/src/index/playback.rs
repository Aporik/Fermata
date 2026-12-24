//! Where the person stopped each item, and how loud each version is. Neither is Archive data, so
//! a copied Archive starts without them.

use std::collections::HashMap;

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use super::marks::Marks;
use super::{Result, Workspace};
use crate::archive::order::{self, Dates};
use crate::archive::{Item, ItemId, VersionId};
use crate::loudness::Loudness;

/// Items shorter than this, in seconds, always start from their start.
const RESUMED: f64 = 600.0;
/// An item counts as finished from this part of it on, or within [`FINISHED_LEFT`] of its end.
const FINISHED_PART: f64 = 0.95;
const FINISHED_LEFT: f64 = 120.0;

/// Where the next play of an item `length` seconds long starts, given where the last one was.
/// `None` starts it from its start: a short item, a finished one, or no position.
pub fn resume_at(seconds: Option<f64>, length: Option<f64>) -> Option<f64> {
    let (seconds, length) = (seconds?, length?);
    let unfinished = seconds < length * FINISHED_PART && length - seconds > FINISHED_LEFT;
    (length >= RESUMED && seconds > 0.0 && unfinished).then_some(seconds)
}

/// Seconds `item` lasts: as its provider listed it, or, for a recording that nothing listed yet,
/// as far as the maps of its versions reach.
pub fn length(item: &Item) -> Option<f64> {
    let ends = (item.versions().iter().flat_map(|version| &version.map))
        .map(|span| span.broadcast + span.length);
    (item.duration.map(f64::from)).or_else(|| ends.reduce(f64::max))
}

/// What the Workspace knows of items beside their records, read once for a list of them.
#[derive(Default)]
pub struct ItemFacts {
    pub dates: Dates,
    positions: HashMap<ItemId, Position>,
    marks: HashMap<ItemId, Marks>,
}

struct Position {
    seconds: f64,
    /// Grows with each play, so the item played last has the highest.
    played: i64,
}

impl ItemFacts {
    /// The earliest time that the item's date allows. Lists across channels sort by it.
    pub(crate) fn at(&self, item: &Item) -> Option<Timestamp> {
        order::earliest(&self.dates.of(item)?)
    }

    pub fn marks(&self, item: ItemId) -> Marks {
        self.marks.get(&item).copied().unwrap_or_default()
    }

    /// The percentage watched of an item that the next play resumes, by [`length`].
    pub fn watched(&self, item: &Item) -> Option<u8> {
        let (seconds, length) = self.unfinished(item)?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "an unfinished item is between 0 and 95 percent"
        )]
        Some((seconds / length * 100.0).ceil() as u8)
    }

    /// The seconds left of an item that the next play resumes, by [`length`].
    pub fn seconds_left(&self, item: &Item) -> Option<u32> {
        let (seconds, length) = self.unfinished(item)?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a listed duration fits, and an unfinished item is before its end"
        )]
        Some((length - seconds).ceil() as u32)
    }

    /// Orders items by when they were last played.
    pub fn played(&self, item: ItemId) -> Option<i64> {
        self.positions.get(&item).map(|position| position.played)
    }

    /// Where the next play resumes `item`, and its length.
    fn unfinished(&self, item: &Item) -> Option<(f64, f64)> {
        let length = length(item)?;
        let seconds = self.positions.get(&item.id())?.seconds;
        Some((resume_at(Some(seconds), Some(length))?, length))
    }
}

impl Workspace {
    pub fn item_facts(&self) -> Result<ItemFacts> {
        self.read_facts(None)
    }

    /// What [`Self::item_facts`] tells of `items`, and nothing of any other item.
    pub fn item_facts_of(&self, items: &[ItemId]) -> Result<ItemFacts> {
        self.read_facts(Some(&serde_json::to_string(items)?))
    }

    /// [`Self::item_facts`] without the marks, whose read walks what is saved of every item.
    pub(crate) fn unmarked_facts(&self) -> Result<ItemFacts> {
        Ok(ItemFacts {
            dates: self.read_dates(None)?,
            positions: self.read_positions(None)?,
            marks: HashMap::new(),
        })
    }

    fn read_facts(&self, asked: Option<&str>) -> Result<ItemFacts> {
        Ok(ItemFacts {
            dates: self.read_dates(asked)?,
            positions: self.read_positions(asked)?,
            marks: self.read_marks(asked)?,
        })
    }

    fn read_positions(&self, asked: Option<&str>) -> Result<HashMap<ItemId, Position>> {
        self.read_rows(
            "SELECT item AS key, seconds, rowid FROM positions",
            asked,
            |row| {
                let position = Position {
                    seconds: row.get(1)?,
                    played: row.get(2)?,
                };
                Ok((row.get::<_, String>(0)?.parse()?, position))
            },
        )
    }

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
        // Replacing the row gives it the highest rowid, which orders items by their last play.
        self.db.execute(
            "INSERT OR REPLACE INTO positions (item, seconds) VALUES (?1, ?2)",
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
    fn only_unfinished_items_of_ten_minutes_or_longer_resume() {
        assert_eq!(resume_at(Some(300.0), Some(599.0)), None);
        assert_eq!(resume_at(Some(300.0), Some(600.0)), Some(300.0));
        assert_eq!(resume_at(Some(300.0), Some(f64::NAN)), None);
        assert_eq!(resume_at(Some(300.0), None), None);
        assert_eq!(resume_at(None, Some(600.0)), None);
    }

    #[test]
    fn an_item_is_finished_at_95_percent_or_two_minutes_before_its_end() {
        // 95% comes first on a long item.
        assert_eq!(resume_at(Some(9_499.0), Some(10_000.0)), Some(9_499.0));
        assert_eq!(resume_at(Some(9_500.0), Some(10_000.0)), None);
        // Two minutes before the end come first on a short one.
        assert_eq!(resume_at(Some(1_079.0), Some(1_200.0)), Some(1_079.0));
        assert_eq!(resume_at(Some(1_080.0), Some(1_200.0)), None);
    }

    #[test]
    fn a_list_shows_how_far_an_unfinished_item_was_watched() {
        let dir = tempfile::tempdir().unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let mut item = Item::new("Video", None);
        item.duration = Some(1200);
        let mut watched = |item: &Item, seconds| {
            workspace.set_position(item.id(), seconds).unwrap();
            workspace.item_facts().unwrap().watched(item)
        };
        assert_eq!(watched(&item, 0.0), None);
        assert_eq!(watched(&item, 300.0), Some(25));
        assert_eq!(watched(&item, 1100.0), None);
        item.duration = Some(400);
        assert_eq!(watched(&item, 200.0), None);
        item.duration = None;
        assert_eq!(watched(&item, 300.0), None);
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
