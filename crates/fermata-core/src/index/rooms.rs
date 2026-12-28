//! Items that only a feed listed, which may be empty waiting rooms: YouTube makes one for the next
//! stream right after a stream ends, and it can stay without a schedule for weeks. A feed cannot
//! tell it from an upload, so the monitor reads its watch page once. A row leaves once the item
//! proves to be anything else.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::archive::ItemId;
use crate::queue::{Origin, Purpose, State};

/// Added by schema 38, with the new items that a feed alone listed before.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS waiting_rooms (item TEXT PRIMARY KEY, state TEXT NOT NULL) STRICT;
    INSERT INTO waiting_rooms (item, state)
        SELECT discoveries.item, 'unread' FROM discoveries
        JOIN items ON items.id = discoveries.item
        WHERE class = 'new' AND broadcast IS NULL
            AND channel IN (SELECT channel FROM subscriptions)
            AND CASE WHEN json_valid(record) THEN
                record ->> '$.duration' IS NULL AND record ->> '$.started' IS NULL
                AND coalesce(json_array_length(record, '$.versions'), 0) = 0 END
            AND discoveries.item NOT IN
                (SELECT item FROM marks WHERE members OR tab IS NOT NULL)
        ON CONFLICT DO NOTHING;
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Room {
    /// The monitor reads its page now, so its rules and its notification wait.
    Held,
    /// Its page is read later. It shows like any new item until then.
    Unread,
    /// Its page said that nothing is scheduled. No list shows it.
    Empty,
}

impl Room {
    fn as_str(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Unread => "unread",
            Self::Empty => "empty",
        }
    }
}

/// What [`Workspace::empty_room`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emptied {
    /// The person or a batch asked for it, so it stays in the lists.
    Kept,
    Hidden {
        /// The save that a rule queued left the queue.
        dropped: bool,
    },
}

impl Workspace {
    /// Has the page of `item` read. `holds` makes its rules and its notification wait for that.
    pub(crate) fn add_room(&mut self, item: ItemId, holds: bool) -> Result<()> {
        let state = if holds { Room::Held } else { Room::Unread };
        self.db.execute(
            "INSERT INTO waiting_rooms (item, state) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            [&item.to_string(), state.as_str()],
        )?;
        Ok(())
    }

    pub(crate) fn held_rooms(&self) -> Result<HashSet<ItemId>> {
        self.rooms(Room::Held)
    }

    pub(crate) fn unread_rooms(&self) -> Result<HashSet<ItemId>> {
        self.rooms(Room::Unread)
    }

    /// The items that no list shows.
    pub fn empty_rooms(&self) -> Result<HashSet<ItemId>> {
        self.rooms(Room::Empty)
    }

    fn rooms(&self, state: Room) -> Result<HashSet<ItemId>> {
        let mut statement =
            (self.db).prepare_cached("SELECT item FROM waiting_rooms WHERE state = ?1")?;
        let rows = statement.query_map([state.as_str()], |row| row.get::<_, String>(0))?;
        rows.map(|item| Ok(item?.parse()?)).collect()
    }

    /// Whether `item` waits for a read of its page.
    pub(crate) fn is_unread_room(&self, item: ItemId) -> Result<bool> {
        Ok((self.room(item)?).is_some_and(|state| state != Room::Empty.as_str()))
    }

    fn room(&self, item: ItemId) -> Result<Option<String>> {
        Ok(self
            .db
            .prepare_cached("SELECT state FROM waiting_rooms WHERE item = ?1")?
            .query_row([item.to_string()], |row| row.get(0))
            .optional()?)
    }

    /// Lets the rules and the notification of each held item go on before its page was read.
    pub(crate) fn release_rooms(&mut self) -> Result<()> {
        self.db.execute(
            "UPDATE waiting_rooms SET state = ?2 WHERE state = ?1",
            [Room::Held.as_str(), Room::Unread.as_str()],
        )?;
        Ok(())
    }

    /// [`Self::release_rooms`] for `item` alone.
    pub(crate) fn release_room(&mut self, item: ItemId) -> Result<()> {
        self.db.execute(
            "UPDATE waiting_rooms SET state = ?3 WHERE item = ?1 AND state = ?2",
            [
                &item.to_string(),
                Room::Held.as_str(),
                Room::Unread.as_str(),
            ],
        )?;
        Ok(())
    }

    /// Shows `item` like any other from now on. Returns whether no list showed it.
    pub(crate) fn show_room(&mut self, item: ItemId) -> Result<bool> {
        // Most items that a listing shows have no row, and even a delete of nothing takes a lock.
        let Some(state) = self.room(item)? else {
            return Ok(false);
        };
        self.db.execute(
            "DELETE FROM waiting_rooms WHERE item = ?1",
            [item.to_string()],
        )?;
        Ok(state == Room::Empty.as_str())
    }

    /// Hides `item`, whose page said that it is an empty room. Its rules wait until it shows again,
    /// and what one queued before is dropped.
    pub(crate) fn empty_room(&mut self, item: ItemId) -> Result<Emptied> {
        self.atomically(|workspace| {
            let save = workspace.job(item, Purpose::Media)?;
            let record = workspace.job(item, Purpose::Record)?;
            let asked = [&save, &record].into_iter().flatten().any(|job| {
                job.state == State::Running
                    || job.state.is_open() && !matches!(job.origin, Origin::Rule(_))
            });
            if asked {
                return Ok(Emptied::Kept);
            }
            let queued = save.filter(|save| {
                matches!(save.origin, Origin::Rule(_)) && save.state != State::Cancelled
            });
            if let Some(save) = &queued {
                workspace.delete_job(save.id)?;
            }
            workspace.db.execute(
                "UPDATE waiting_rooms SET state = ?2 WHERE item = ?1",
                params![item.to_string(), Room::Empty.as_str()],
            )?;
            workspace.db.execute(
                "UPDATE discoveries SET pending = 1 WHERE item = ?1",
                [item.to_string()],
            )?;
            Ok(Emptied::Hidden {
                dropped: queued.is_some(),
            })
        })
    }
}
