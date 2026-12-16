//! What polling keeps in the Workspace: each discovery's class and broadcast state, and the IDs
//! of each source's last feed.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use super::{Error, Result, Workspace, provider_key};
use crate::archive::{ChannelId, ItemId, SourceId};
use crate::monitor::{self, Class, Discovery, Listing, Sighting};
use crate::youtube::catalog::Broadcast;

impl Workspace {
    /// The subscription that a listing of `source` under `channel` belongs to. `None` when the
    /// channel is not subscribed.
    pub(crate) fn listing(&self, channel: ChannelId, source: &SourceId) -> Result<Option<Listing>> {
        let subscribed: Option<String> = self
            .db
            .query_row(
                "SELECT subscribed_at FROM subscriptions WHERE channel = ?1",
                [channel.to_string()],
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

    /// Records one sighting of `item`. Its class follows [`monitor::class`], and its broadcast
    /// state follows the last listing that shows one.
    pub(crate) fn record_discovery(
        &mut self,
        listing: &Listing,
        item: ItemId,
        sighting: &Sighting,
    ) -> Result<()> {
        let previous: Option<String> = self
            .db
            .query_row(
                "SELECT class FROM discoveries WHERE item = ?1",
                [item.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let previous = previous.as_deref().map(parse_class).transpose()?;
        let class = monitor::class(listing, sighting, previous);
        self.db.execute(
            "INSERT INTO discoveries (item, channel, class, first_seen, broadcast)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (item) DO UPDATE SET class = excluded.class,
                 broadcast = CASE WHEN ?6 THEN excluded.broadcast ELSE broadcast END",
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
            ],
        )?;
        Ok(())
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

    /// The video IDs of the last successful feed of `source`.
    pub(crate) fn feed_checkpoint(&self, source: &SourceId) -> Result<Option<Vec<String>>> {
        let videos: Option<String> = self
            .db
            .query_row(
                "SELECT videos FROM feed_checkpoints WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(videos
            .map(|videos| serde_json::from_str(&videos))
            .transpose()?)
    }

    pub(crate) fn set_feed_checkpoint(
        &mut self,
        source: &SourceId,
        videos: &[String],
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO feed_checkpoints VALUES (?1, ?2, ?3)
             ON CONFLICT (provider, source_id) DO UPDATE SET videos = excluded.videos",
            params![
                provider_key(source.provider),
                source.id,
                serde_json::to_string(videos)?
            ],
        )?;
        Ok(())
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
            broadcast: broadcast
                .map(|text| serde_json::from_str::<BroadcastRow>(&text))
                .transpose()?
                .map(|row| match row {
                    BroadcastRow::Live => Broadcast::Live,
                    BroadcastRow::Upcoming { scheduled } => Broadcast::Upcoming { scheduled },
                }),
        })
    })())
}
