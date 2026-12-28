//! What polling keeps in the Workspace: each discovery's class and broadcast state, each
//! broadcast's scheduled start, and the IDs of each source's last public and members feeds.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Params, params};

use super::{Error, Result, Workspace, provider_key};
use crate::archive::order::Dates;
use crate::archive::{ChannelId, ItemId, SourceId};
use crate::discovery::{self, Class, Discovery, Listing, Recorded, Sighting};
use crate::youtube::catalog::{Broadcast, Feed};

/// Added by schema 14, which takes the schedules that discoveries already show.
pub(super) const SCHEMA: &str = "
    CREATE TABLE broadcast_times (item TEXT PRIMARY KEY, scheduled TEXT NOT NULL) STRICT;
    INSERT INTO broadcast_times (item, scheduled)
        SELECT item, broadcast ->> '$.scheduled' FROM discoveries
        WHERE broadcast ->> '$.scheduled' IS NOT NULL;
";
/// Added by schema 31. A handful of discoveries air, and screens and each monitor step ask which.
pub(super) const AIRING: &str = "CREATE INDEX IF NOT EXISTS airing_discoveries
    ON discoveries (item) WHERE broadcast IS NOT NULL;";

impl Workspace {
    /// Keeps the latest scheduled start of `item`'s broadcast. Returns whether it changed.
    pub fn note_schedule(&mut self, item: ItemId, at: Timestamp) -> Result<bool> {
        let changed = self.db.execute(
            "INSERT INTO broadcast_times (item, scheduled) VALUES (?1, ?2)
             ON CONFLICT (item) DO UPDATE SET scheduled = excluded.scheduled
             WHERE scheduled IS NOT excluded.scheduled",
            [item.to_string(), at.to_string()],
        )?;
        Ok(changed > 0)
    }

    /// Each broadcast's scheduled start, under the actual start its record keeps and over its
    /// publication date.
    pub fn dates(&self) -> Result<Dates> {
        self.read_dates(None)
    }

    /// What [`Self::dates`] tells of `items`, and nothing of any other item.
    pub fn dates_of(&self, items: &[ItemId]) -> Result<Dates> {
        self.read_dates(Some(&serde_json::to_string(items)?))
    }

    pub(super) fn read_dates(&self, asked: Option<&str>) -> Result<Dates> {
        let schedules: Vec<_> = self.read_rows(
            "SELECT item AS key, scheduled FROM broadcast_times WHERE scheduled IS NOT NULL",
            asked,
            |row| {
                let (item, at): (String, String) = (row.get(0)?, row.get(1)?);
                Ok((item.parse()?, at.parse()?))
            },
        )?;
        Ok(Dates::new(schedules))
    }

    /// The subscription that a listing of `source` under `channel` belongs to. `None` when the
    /// channel is not subscribed. A source linked after subscribing counts from its link.
    pub(crate) fn listing(&self, channel: ChannelId, source: &SourceId) -> Result<Option<Listing>> {
        let subscribed: Option<String> = self
            .db
            .query_row(
                "SELECT max(subscribed_at, coalesce(
                     (SELECT since FROM watched_sources WHERE provider = ?2 AND source_id = ?3),
                     subscribed_at))
                 FROM subscriptions WHERE channel = ?1",
                params![
                    channel.to_string(),
                    provider_key(source.provider),
                    source.id
                ],
                |row| row.get(0),
            )
            .optional()?;
        let Some(subscribed) = subscribed else {
            return Ok(None);
        };
        Ok(Some(Listing {
            channel,
            subscribed: subscribed.parse()?,
            scanned: self.is_source_scanned(source)?,
        }))
    }

    /// Records when a subscribed channel gained `source`. Keeps an earlier time.
    pub fn watch_source(&mut self, source: &SourceId, at: Timestamp) -> Result<()> {
        self.db.execute(
            "INSERT INTO watched_sources (provider, source_id, since) VALUES (?1, ?2, ?3)
             ON CONFLICT DO NOTHING",
            params![provider_key(source.provider), source.id, at.to_string()],
        )?;
        Ok(())
    }

    /// Forgets what the scans and polls of `source` reached, and watches it from `at`.
    pub(crate) fn restart_source(&mut self, source: &SourceId, at: Timestamp) -> Result<()> {
        let key = [provider_key(source.provider), &source.id];
        for table in ["scanned_sources", "watched_sources"] {
            self.db.execute(
                &format!("DELETE FROM {table} WHERE provider = ?1 AND source_id = ?2"),
                key,
            )?;
        }
        self.watch_source(source, at)
    }

    /// Ends the subscription of `channel`, whose sources are `sources`, with its rules, its
    /// batches, and what waits for them.
    pub(crate) fn unfollow(&mut self, channel: ChannelId, sources: &[SourceId]) -> Result<()> {
        self.unsubscribe(channel)?;
        let channel = channel.to_string();
        for table in ["rules", "batches"] {
            self.db.execute(
                &format!("DELETE FROM {table} WHERE channel = ?1"),
                [&channel],
            )?;
        }
        self.db.execute(
            "UPDATE discoveries SET pending = 0 WHERE channel = ?1",
            [&channel],
        )?;
        self.db.execute(
            "UPDATE waiting_rooms SET state = 'unread'
             WHERE item IN (SELECT item FROM discoveries WHERE channel = ?1)",
            [&channel],
        )?;
        for source in sources {
            self.clear_posts_one_time(source)?;
        }
        Ok(())
    }

    /// Records one sighting of `item`. Its class follows [`discovery::class`], and its broadcast
    /// state follows the last listing that shows one. An item that becomes new or starts
    /// to air waits for [`crate::rules::apply`].
    pub(crate) fn record_discovery(
        &mut self,
        listing: &Listing,
        item: ItemId,
        sighting: &Sighting,
    ) -> Result<Recorded> {
        let previous: Option<(String, Option<String>)> = self
            .db
            .query_row(
                "SELECT class, broadcast FROM discoveries WHERE item = ?1",
                [item.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let before = previous
            .map(|(class, broadcast)| {
                Ok::<_, Error>((parse_class(&class)?, parse_broadcast(broadcast)?))
            })
            .transpose()?;
        let class = discovery::class(listing, sighting, before);
        let recorded = Recorded {
            before,
            class,
            broadcast: match sighting.broadcast {
                Some(broadcast) => broadcast,
                None => before.and_then(|(_, broadcast)| broadcast),
            },
        };
        // Most sightings of a poll change nothing, and even a write of the same row takes a lock.
        if !recorded.changed() {
            return Ok(recorded);
        }
        let pending = recorded.became_new() || discovery::starts(listing, sighting, before);
        self.db.execute(
            "INSERT INTO discoveries (item, channel, class, first_seen, broadcast, pending)
             VALUES (?1, ?2, ?3, ?4, ?5, ?7)
             ON CONFLICT (item) DO UPDATE SET class = excluded.class,
                 broadcast = CASE WHEN ?6 THEN excluded.broadcast ELSE broadcast END,
                 pending = pending OR excluded.pending",
            params![
                item.to_string(),
                listing.channel.to_string(),
                class.as_str(),
                sighting.seen.to_string(),
                sighting
                    .broadcast
                    .flatten()
                    .map(|broadcast| serde_json::to_string(&BroadcastRow::from(broadcast)))
                    .transpose()?,
                sighting.broadcast.is_some(),
                pending,
            ],
        )?;
        Ok(recorded)
    }

    /// Notes that `item`'s broadcast ended, as its own page or its replay showed, so an older Live
    /// tab listing no longer says that it airs. A listing after this one counts again.
    pub(crate) fn broadcast_ended(&mut self, item: ItemId) -> Result<()> {
        self.db.execute(
            "UPDATE discoveries SET broadcast = NULL WHERE item = ?1",
            [item.to_string()],
        )?;
        Ok(())
    }

    pub fn discovery(&self, item: ItemId) -> Result<Option<Discovery>> {
        self.db
            .prepare_cached(
                "SELECT item, channel, class, first_seen, broadcast FROM discoveries
                 WHERE item = ?1",
            )?
            .query_row([item.to_string()], read_discovery)
            .optional()?
            .transpose()
    }

    /// Whether [`Self::discovery`] is [`Class::New`].
    pub(crate) fn is_new(&self, item: ItemId) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM discoveries WHERE item = ?1 AND class = ?2")?
            .exists([&item.to_string(), Class::New.as_str()])?)
    }

    /// The discoveries of subscribed channels that have a broadcast state, in no order. Nothing
    /// keeps up those of a removed channel.
    pub(crate) fn airing_discoveries(&self) -> Result<Vec<Discovery>> {
        self.followed_discoveries("broadcast IS NOT NULL", [])
    }

    /// [`Self::airing_discoveries`], and those that are [`Class::New`] and no empty waiting room.
    pub(crate) fn new_and_airing_discoveries(&self) -> Result<Vec<Discovery>> {
        self.followed_discoveries(
            "(broadcast IS NOT NULL OR class = ?1
                AND item NOT IN (SELECT item FROM waiting_rooms WHERE state = 'empty'))",
            [Class::New.as_str()],
        )
    }

    fn followed_discoveries(&self, wanted: &str, params: impl Params) -> Result<Vec<Discovery>> {
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT item, channel, class, first_seen, broadcast FROM discoveries
             WHERE {wanted} AND channel IN (SELECT channel FROM subscriptions)"
        ))?;
        let rows = statement.query_map(params, read_discovery)?;
        rows.map(|row| row?).collect()
    }

    /// When the last full scan of `source` completed.
    pub fn source_scanned_at(&self, source: &SourceId) -> Result<Option<Timestamp>> {
        let at: Option<String> = self
            .db
            .prepare_cached(
                "SELECT completed_at FROM scanned_sources WHERE provider = ?1 AND source_id = ?2",
            )?
            .query_row([provider_key(source.provider), &source.id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(at.map(|at| at.parse()).transpose()?)
    }

    /// When the last recent scan of `source` completed.
    pub fn source_recent_at(&self, source: &SourceId) -> Result<Option<Timestamp>> {
        let at: Option<Option<String>> = self
            .db
            .prepare_cached(
                "SELECT recent_at FROM watched_sources WHERE provider = ?1 AND source_id = ?2",
            )?
            .query_row([provider_key(source.provider), &source.id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(at.flatten().map(|at| at.parse()).transpose()?)
    }

    pub(crate) fn mark_source_recent(&mut self, source: &SourceId, at: Timestamp) -> Result<()> {
        self.db.execute(
            "INSERT INTO watched_sources (provider, source_id, since, recent_at)
             VALUES (?1, ?2, ?3, ?3)
             ON CONFLICT DO UPDATE SET recent_at = excluded.recent_at",
            params![provider_key(source.provider), source.id, at.to_string()],
        )?;
        Ok(())
    }

    /// The video IDs of the `feed` of `source` that the last scan accounted for.
    pub(crate) fn feed_checkpoint(
        &self,
        source: &SourceId,
        feed: Feed,
    ) -> Result<Option<Vec<String>>> {
        let column = checkpoint_column(feed);
        let videos: Option<Option<String>> = self
            .db
            .prepare_cached(&format!(
                "SELECT {column} FROM watched_sources WHERE provider = ?1 AND source_id = ?2"
            ))?
            .query_row([provider_key(source.provider), &source.id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(videos
            .flatten()
            .map(|videos| serde_json::from_str(&videos))
            .transpose()?)
    }

    pub(crate) fn set_feed_checkpoint(
        &mut self,
        source: &SourceId,
        feed: Feed,
        videos: &[String],
        at: Timestamp,
    ) -> Result<()> {
        let column = checkpoint_column(feed);
        self.db.execute(
            &format!(
                "INSERT INTO watched_sources (provider, source_id, since, {column})
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO UPDATE SET {column} = excluded.{column}"
            ),
            params![
                provider_key(source.provider),
                source.id,
                at.to_string(),
                serde_json::to_string(videos)?
            ],
        )?;
        Ok(())
    }
}

fn checkpoint_column(feed: Feed) -> &'static str {
    match feed {
        Feed::Uploads => "feed",
        Feed::Members => "members_feed",
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
enum BroadcastRow {
    Live,
    Upcoming { scheduled: Option<Timestamp> },
}

impl From<Broadcast> for BroadcastRow {
    fn from(broadcast: Broadcast) -> Self {
        match broadcast {
            Broadcast::Live => Self::Live,
            Broadcast::Upcoming { scheduled } => Self::Upcoming { scheduled },
        }
    }
}

fn parse_class(text: &str) -> Result<Class> {
    Class::parse(text)
        .ok_or_else(|| Error::InvalidRow(serde::de::Error::custom(format!("unknown class {text}"))))
}

fn parse_broadcast(text: Option<String>) -> Result<Option<Broadcast>> {
    Ok(text
        .map(|text| serde_json::from_str::<BroadcastRow>(&text))
        .transpose()?
        .map(|row| match row {
            BroadcastRow::Live => Broadcast::Live,
            BroadcastRow::Upcoming { scheduled } => Broadcast::Upcoming { scheduled },
        }))
}

fn read_discovery(row: &rusqlite::Row) -> rusqlite::Result<Result<Discovery>> {
    let item: String = row.get(0)?;
    let channel: String = row.get(1)?;
    let class: String = row.get(2)?;
    let first_seen: String = row.get(3)?;
    let broadcast: Option<String> = row.get(4)?;
    Ok((|| {
        Ok(Discovery {
            item: item.parse()?,
            channel: channel.parse()?,
            class: parse_class(&class)?,
            first_seen: first_seen.parse()?,
            broadcast: parse_broadcast(broadcast)?,
        })
    })())
}
