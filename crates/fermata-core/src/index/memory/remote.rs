//! Captions and comments fetched for the memory of items that the Archive holds none of. The
//! Archive never sees them.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, params};

use super::super::{Result, Transaction, Workspace};
use super::{id, kind};
use crate::archive::{ChannelId, ItemId, Provider};
use crate::memory::stamps::RemoteSong;
use crate::memory::{MemorySourceKind, MemoryStamp, RemoteCacheStatus, RemoteCaptionCache};

/// The transcript stamp that each item with fetched captions is built with.
pub(super) fn transcripts(tx: &Transaction) -> Result<BTreeMap<ItemId, String>> {
    tx.prepare("SELECT item, stamp FROM memory_remote_cache WHERE status = ?1")?
        .query_and_then([RemoteCacheStatus::Ok.key()], |row| {
            Ok((id(row, 0)?, MemoryStamp::remote(&row.get::<_, String>(1)?)))
        })?
        .collect()
}

impl Workspace {
    /// Replaces what was fetched of the item before.
    pub fn put_remote_caption_cache(&mut self, cache: &RemoteCaptionCache) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO memory_remote_cache (item, status, source_kind, captions_json,
                 comments_json, stamp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                cache.item.to_string(),
                cache.status.key(),
                cache.source_kind.map(MemorySourceKind::key),
                serde_json::to_string(&cache.cues)?,
                serde_json::to_string(&cache.comments)?,
                cache.stamp,
            ],
        )?;
        Ok(())
    }

    pub fn remote_caption_cache(&self, item: ItemId) -> Result<Option<RemoteCaptionCache>> {
        self.db
            .prepare_cached(
                "SELECT status, source_kind, captions_json, comments_json, stamp
                 FROM memory_remote_cache WHERE item = ?1",
            )?
            .query_and_then([item.to_string()], |row| {
                let sourced = row.get::<_, Option<String>>(1)?.is_some();
                Ok(RemoteCaptionCache {
                    item,
                    status: kind(row, 0)?,
                    source_kind: sourced.then(|| kind(row, 1)).transpose()?,
                    cues: serde_json::from_str(&row.get::<_, String>(2)?)?,
                    comments: serde_json::from_str(&row.get::<_, String>(3)?)?,
                    stamp: row.get(4)?,
                })
            })?
            .next()
            .transpose()
    }

    /// The transcript stamp to build the item with from its fetched captions, if it has any.
    pub fn remote_transcript(&self, item: ItemId) -> Result<Option<String>> {
        let stamp: Option<String> = self
            .db
            .prepare_cached(
                "SELECT stamp FROM memory_remote_cache WHERE item = ?1 AND status = ?2",
            )?
            .query_row([&item.to_string(), RemoteCacheStatus::Ok.key()], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(stamp.map(|stamp| MemoryStamp::remote(&stamp)))
    }

    /// The YouTube IDs of the channel's shown items that nothing was fetched for and that
    /// `has_transcript` does not hold for, newest first. Those known to be for members count only
    /// with `members`.
    pub fn unfetched_videos(
        &self,
        channel: ChannelId,
        members: bool,
        has_transcript: impl Fn(ItemId) -> bool,
    ) -> Result<Vec<(ItemId, String)>> {
        let fetched = self.channel_remote_cache_stamps(channel)?;
        let mut videos: BTreeMap<ItemId, String> = (self.items_of(channel)?.into_iter())
            .filter(|(item, _)| !fetched.contains_key(item) && !has_transcript(*item))
            .filter_map(|(item, entry)| {
                let source = entry.record.source()?;
                (source.provider == Provider::Youtube).then(|| (item, source.id.clone()))
            })
            .collect();
        let items: Vec<ItemId> = videos.keys().copied().collect();
        let hidden = self.hidden_of(&items)?;
        let facts = self.item_facts_of(&items)?;
        let shown = (items.into_iter())
            .filter(|item| !hidden.contains(item) && (members || !facts.marks(*item).members));
        Ok((self.newest_first(shown.collect(), |_| true)?.into_iter())
            .filter_map(|item| Some((item, videos.remove(&item)?)))
            .collect())
    }

    /// The songs that fetched chapters and comments list, of those of `items` that were built with
    /// any, on each item's clock.
    pub fn remote_songs(&self, items: &[ItemId]) -> Result<BTreeMap<ItemId, Vec<RemoteSong>>> {
        self.db
            .prepare_cached(
                "SELECT item, remote_songs FROM memory_items
                 WHERE item IN (SELECT value FROM json_each(?1)) AND remote_songs <> '[]'",
            )?
            .query_and_then([serde_json::to_string(items)?], |row| {
                Ok((
                    id(row, 0)?,
                    serde_json::from_str(&row.get::<_, String>(1)?)?,
                ))
            })?
            .collect()
    }

    /// How fetching went for each of the channel's items that it was tried for, with the stamp of
    /// what was found.
    pub fn channel_remote_cache_stamps(
        &self,
        channel: ChannelId,
    ) -> Result<BTreeMap<ItemId, (RemoteCacheStatus, String)>> {
        self.db
            .prepare_cached(
                "SELECT r.item, r.status, r.stamp FROM memory_remote_cache r
                 JOIN items ON items.id = r.item WHERE items.owner = ?1",
            )?
            .query_and_then([channel.to_string()], |row| {
                Ok((id(row, 0)?, (kind(row, 1)?, row.get(2)?)))
            })?
            .collect()
    }
}
