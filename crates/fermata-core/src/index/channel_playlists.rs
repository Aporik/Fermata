//! The public playlists that each linked channel lists on its Playlists tab, as last read.
//! Disposable: the next read replaces them, and following a playlist keeps its own record.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Result, Transaction, Workspace, provider_key};
use crate::archive::SourceId;

/// Added by schema 37.
pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS channel_playlists;
    CREATE TABLE channel_playlists (
        provider TEXT NOT NULL, source_id TEXT NOT NULL, list TEXT NOT NULL, read_at TEXT NOT NULL,
        PRIMARY KEY (provider, source_id)
    ) STRICT;
";

/// One playlist on a channel's Playlists tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelPlaylist {
    pub id: String,
    pub name: String,
    /// The image that the tab shows for it.
    pub thumbnail: Option<String>,
    /// The videos that the tab counts.
    pub videos: Option<u32>,
}

/// Forgets sources that no channel links.
pub(super) fn rebuild(tx: &Transaction) -> Result<()> {
    tx.execute(
        "DELETE FROM channel_playlists WHERE (provider, source_id) NOT IN (
             SELECT source.value ->> '$.provider', source.value ->> '$.id'
             FROM channels, json_each(channels.record, '$.sources') AS source
         )",
        [],
    )?;
    Ok(())
}

impl Workspace {
    /// Replaces what `source` lists with a complete read that finished at `read_at`, in its order.
    pub fn set_channel_playlists(
        &mut self,
        source: &SourceId,
        playlists: &[ChannelPlaylist],
        read_at: Timestamp,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO channel_playlists (provider, source_id, list, read_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT DO UPDATE SET list = excluded.list, read_at = excluded.read_at",
            params![
                provider_key(source.provider),
                source.id,
                serde_json::to_string(playlists)?,
                read_at.to_string()
            ],
        )?;
        Ok(())
    }

    /// The last complete read of `source` and when it finished. `None` until one does.
    pub fn channel_playlists(
        &self,
        source: &SourceId,
    ) -> Result<Option<(Vec<ChannelPlaylist>, Timestamp)>> {
        let row: Option<(String, String)> = self
            .db
            .query_row(
                "SELECT list, read_at FROM channel_playlists WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(list, read_at)| Ok((serde_json::from_str(&list)?, read_at.parse()?)))
            .transpose()
    }

    /// The image that any channel's Playlists tab last showed for the playlist `id`.
    pub fn channel_playlist_thumbnail(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT playlist.value ->> '$.thumbnail'
                 FROM channel_playlists, json_each(channel_playlists.list) AS playlist
                 WHERE playlist.value ->> '$.id' = ?1 AND playlist.value ->> '$.thumbnail' IS NOT NULL
                 LIMIT 1",
                [id],
                |row| row.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playlist(id: &str) -> ChannelPlaylist {
        ChannelPlaylist {
            id: id.into(),
            name: format!("{id} name"),
            thumbnail: Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
            videos: Some(3),
        }
    }

    #[test]
    fn a_read_replaces_the_list_of_its_source() {
        let dir = tempfile::tempdir().unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let source = SourceId::youtube("UCfakefakefakefakefake00");
        let at = |second: i64| Timestamp::from_second(1_800_000_000 + second).unwrap();
        assert_eq!(workspace.channel_playlists(&source).unwrap(), None);
        let both = [playlist("PLa"), playlist("PLb")];
        workspace
            .set_channel_playlists(&source, &both, at(0))
            .unwrap();
        let one = [playlist("PLb")];
        workspace
            .set_channel_playlists(&source, &one, at(1))
            .unwrap();
        assert_eq!(
            workspace.channel_playlists(&source).unwrap(),
            Some((one.to_vec(), at(1)))
        );
        assert_eq!(
            workspace
                .channel_playlist_thumbnail("PLb")
                .unwrap()
                .as_deref(),
            Some("https://i.ytimg.com/vi/PLb/hqdefault.jpg")
        );
        assert_eq!(workspace.channel_playlist_thumbnail("PLa").unwrap(), None);
        workspace
            .set_channel_playlists(&source, &[], at(2))
            .unwrap();
        assert_eq!(
            workspace.channel_playlists(&source).unwrap(),
            Some((vec![], at(2)))
        );
    }
}
