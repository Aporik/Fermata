//! What polling keeps in the Workspace: each discovery's class and broadcast state, each
//! broadcast's scheduled start and a copy of the actual start its record keeps, and the IDs of
//! each source's last public and members feeds.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction, params};

use super::{Error, Result, Workspace, provider_key};
use crate::archive::order::Dates;
use crate::archive::{ChannelId, Item, ItemId, SourceId};
use crate::discovery::{self, Class, Discovery, Listing, Recorded, Sighting};
use crate::youtube::catalog::{Broadcast, Feed};

/// Added by schema 14, which takes the schedules that discoveries already show.
pub(super) const SCHEMA: &str = "
    CREATE TABLE broadcast_times (item TEXT PRIMARY KEY, scheduled TEXT, started TEXT) STRICT;
    INSERT INTO broadcast_times (item, scheduled)
        SELECT item, broadcast ->> '$.scheduled' FROM discoveries
        WHERE broadcast ->> '$.scheduled' IS NOT NULL;
";

/// Copies the actual start that `record` keeps over the one the Workspace held.
pub(super) fn put_started(tx: &Transaction, record: &Item) -> Result<()> {
    if let Some(at) = record.started() {
        tx.prepare_cached(
            "INSERT INTO broadcast_times (item, started) VALUES (?1, ?2)
             ON CONFLICT (item) DO UPDATE SET started = excluded.started
             WHERE started IS NOT excluded.started",
        )?
        .execute([record.id().to_string(), at.to_string()])?;
    }
    Ok(())
}

impl Workspace {
    /// Keeps the latest scheduled start of `item`'s broadcast.
    pub fn note_schedule(&mut self, item: ItemId, at: Timestamp) -> Result<()> {
        self.db.execute(
            "INSERT INTO broadcast_times (item, scheduled) VALUES (?1, ?2)
             ON CONFLICT (item) DO UPDATE SET scheduled = excluded.scheduled
             WHERE scheduled IS NOT excluded.scheduled",
            [item.to_string(), at.to_string()],
        )?;
        Ok(())
    }

    /// Each broadcast's actual start, or its scheduled start until one is known, over its
    /// publication date.
    pub fn dates(&self) -> Result<Dates> {
        let mut statement = self
            .db
            .prepare("SELECT item, coalesce(started, scheduled) FROM broadcast_times")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        let mut starts = Vec::new();
        for row in rows {
            if let (item, Some(at)) = row? {
                starts.push((item.parse()?, at.parse()?));
            }
        }
        Ok(Dates::new(starts))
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

    /// Records one sighting of `item`. Its class follows [`discovery::class`], and its broadcast
    /// state follows the last listing that shows one. An item that becomes new while automation
    /// is on waits for [`crate::rules::apply`].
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
        let class = discovery::class(listing, sighting, before.map(|(class, _)| class));
        let recorded = Recorded {
            before,
            class,
            broadcast: match sighting.broadcast {
                Some(broadcast) => broadcast,
                None => before.and_then(|(_, broadcast)| broadcast),
            },
        };
        let pending = recorded.became_new() && self.automation()?;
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

    pub fn discovery(&self, item: ItemId) -> Result<Option<Discovery>> {
        self.db
            .query_row(
                "SELECT item, channel, class, first_seen, broadcast FROM discoveries
                 WHERE item = ?1",
                [item.to_string()],
                read_discovery,
            )
            .optional()?
            .transpose()
    }

    /// Every discovery, newest first.
    pub fn discoveries(&self) -> Result<Vec<Discovery>> {
        let mut statement = self.db.prepare(
            "SELECT item, channel, class, first_seen, broadcast FROM discoveries
             ORDER BY first_seen DESC, item",
        )?;
        let rows = statement.query_map([], read_discovery)?;
        rows.map(|row| row?).collect()
    }

    /// When the last full scan of `source` completed.
    pub fn source_scanned_at(&self, source: &SourceId) -> Result<Option<Timestamp>> {
        let at: Option<String> = self
            .db
            .query_row(
                "SELECT completed_at FROM scanned_sources WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(at.map(|at| at.parse()).transpose()?)
    }

    /// When the last recent scan of `source` completed.
    pub fn source_recent_at(&self, source: &SourceId) -> Result<Option<Timestamp>> {
        let at: Option<Option<String>> = self
            .db
            .query_row(
                "SELECT recent_at FROM watched_sources WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| row.get(0),
            )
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
            .query_row(
                &format!(
                    "SELECT {column} FROM watched_sources WHERE provider = ?1 AND source_id = ?2"
                ),
                [provider_key(source.provider), &source.id],
                |row| row.get(0),
            )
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
