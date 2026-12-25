//! Captions and comments fetched for the memory of items that the Archive holds none of. The
//! Archive never sees them.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, params};

use super::super::{Result, Transaction, Workspace};
use super::{id, kind};
use crate::archive::{ChannelId, ItemId, Provider};
use crate::memory::{
    MemorySourceKind, MemoryStamp, RemoteCacheStatus, RemoteCaptionCache, RemoteComment,
};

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
            "INSERT OR REPLACE INTO memory_remote_cache (item, video_id, fetched_at, status,
                 source_kind, language, captions_json, comments_json, stamp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                cache.item.to_string(),
                cache.video_id,
                cache.fetched_at,
                cache.status.key(),
                cache.source_kind.map(MemorySourceKind::key),
                cache.language,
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
                "SELECT video_id, fetched_at, status, source_kind, language,
                    coalesce(captions_json, '[]'), coalesce(comments_json, '[]'), stamp
                 FROM memory_remote_cache WHERE item = ?1",
            )?
            .query_row([item.to_string()], |row| {
                let read = || -> Result<_> {
                    let sourced = row.get::<_, Option<String>>(3)?.is_some();
                    Ok(RemoteCaptionCache {
                        item,
                        video_id: row.get(0)?,
                        fetched_at: row.get(1)?,
                        status: kind(row, 2)?,
                        source_kind: sourced.then(|| kind(row, 3)).transpose()?,
                        language: row.get(4)?,
                        cues: serde_json::from_str(&row.get::<_, String>(5)?)?,
                        comments: serde_json::from_str(&row.get::<_, String>(6)?)?,
                        stamp: row.get(7)?,
                    })
                };
                Ok(read())
            })
            .optional()?
            .transpose()
    }

    /// The YouTube IDs of the channel's shown items that nothing was fetched for and that
    /// `has_transcript` does not hold for, newest first.
    pub fn unfetched_videos(
        &self,
        channel: ChannelId,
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
        let shown = items.into_iter().filter(|item| !hidden.contains(item));
        Ok((self.newest_first(shown.collect(), |_| true)?.into_iter())
            .filter_map(|item| Some((item, videos.remove(&item)?)))
            .collect())
    }

    /// The fetched comments of those of `items` whose memory was built from fetched captions.
    pub fn remote_comments(
        &self,
        items: &[ItemId],
    ) -> Result<BTreeMap<ItemId, Vec<RemoteComment>>> {
        self.db
            .prepare_cached(
                "SELECT r.item, coalesce(r.comments_json, '[]') FROM memory_remote_cache r
                 JOIN memory_items m USING (item)
                 WHERE m.source_kind = ?2 AND r.item IN (SELECT value FROM json_each(?1))",
            )?
            .query_and_then(
                params![
                    serde_json::to_string(items)?,
                    MemorySourceKind::RemoteCaption.key()
                ],
                |row| {
                    let comments = serde_json::from_str(&row.get::<_, String>(1)?)?;
                    Ok((id(row, 0)?, comments))
                },
            )?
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

    /// Leaves the memory that was built from it to the next rebuild.
    pub fn delete_remote_caption_cache(&mut self, item: ItemId) -> Result<()> {
        self.db.execute(
            "DELETE FROM memory_remote_cache WHERE item = ?1",
            [item.to_string()],
        )?;
        Ok(())
    }
}
