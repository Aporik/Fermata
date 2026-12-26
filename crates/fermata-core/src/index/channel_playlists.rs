//! The public playlists that each linked channel lists on its Playlists tab, as last read.
//! Disposable: the next read replaces them, and following a playlist keeps its own record.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Result, Transaction, Workspace, provider_key};
use crate::archive::SourceId;

/// Added by schema 37.
pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS channel_playlists;
    CREATE TABLE channel_playlists (
        provider TEXT NOT NULL, source_id TEXT NOT NULL, list TEXT NOT NULL,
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
    /// Replaces what `source` lists with a complete read, in its order.
    pub fn set_channel_playlists(
        &mut self,
        source: &SourceId,
        playlists: &[ChannelPlaylist],
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO channel_playlists (provider, source_id, list) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET list = excluded.list",
            params![
                provider_key(source.provider),
                source.id,
                serde_json::to_string(playlists)?
            ],
        )?;
        Ok(())
    }

    /// `None` until a read completes.
    pub fn channel_playlists(&self, source: &SourceId) -> Result<Option<Vec<ChannelPlaylist>>> {
        let list: Option<String> = self
            .db
            .query_row(
                "SELECT list FROM channel_playlists WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(list.map(|list| serde_json::from_str(&list)).transpose()?)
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
        assert_eq!(workspace.channel_playlists(&source).unwrap(), None);
        workspace
            .set_channel_playlists(&source, &[playlist("PLa"), playlist("PLb")])
            .unwrap();
        workspace
            .set_channel_playlists(&source, &[playlist("PLb")])
            .unwrap();
        assert_eq!(
            workspace.channel_playlists(&source).unwrap(),
            Some(vec![playlist("PLb")])
        );
        assert_eq!(
            workspace
                .channel_playlist_thumbnail("PLb")
                .unwrap()
                .as_deref(),
            Some("https://i.ytimg.com/vi/PLb/hqdefault.jpg")
        );
        assert_eq!(workspace.channel_playlist_thumbnail("PLa").unwrap(), None);
        workspace.set_channel_playlists(&source, &[]).unwrap();
        assert_eq!(workspace.channel_playlists(&source).unwrap(), Some(vec![]));
    }
}
