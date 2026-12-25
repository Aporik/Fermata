//! The songs of items with memory, from their setlists, else as fetched chapters and comments list
//! them.

use std::collections::BTreeMap;

use fermata_core::archive::{Item, ItemEntry, ItemId};
use fermata_core::index::{SongLine, Workspace};
use fermata_core::memory::stamps::RemoteSong;
use serde::Serialize;
use specta::Type;

use super::sync::song_start;
use crate::media::error;

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemorySong {
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    pub start_s: f64,
}

impl From<RemoteSong> for MemorySong {
    fn from(song: RemoteSong) -> Self {
        Self {
            key: song.key,
            title: song.title,
            artist: song.artist,
            start_s: song.start_s,
        }
    }
}

/// A setlist's songs that have a place, in time order.
pub(super) fn listed(record: &Item, lines: &[SongLine]) -> Vec<MemorySong> {
    let mut songs: Vec<_> = (lines.iter())
        .filter_map(|line| Some((song_start(record, line)?, line)))
        .flat_map(|(start_s, line)| {
            line.distinct().map(move |song| MemorySong {
                key: song.key.clone(),
                title: song.title.clone(),
                artist: song.artist.clone(),
                start_s,
            })
        })
        .collect();
    songs.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    songs
}

/// The fetched songs of those of `items` without a setlist in `lines`.
pub(super) fn fetched<'a>(
    workspace: &Workspace,
    items: impl IntoIterator<Item = &'a ItemId>,
    lines: &BTreeMap<ItemId, Vec<SongLine>>,
) -> Result<BTreeMap<ItemId, Vec<RemoteSong>>, String> {
    let unlisted: Vec<ItemId> = (items.into_iter().copied())
        .filter(|item| lines.get(item).is_none_or(Vec::is_empty))
        .collect();
    workspace.remote_songs(&unlisted).map_err(error)
}

/// Each item's songs that have a place, in time order.
pub(super) fn placed(
    workspace: &Workspace,
    entries: &BTreeMap<ItemId, ItemEntry>,
    lines: &BTreeMap<ItemId, Vec<SongLine>>,
) -> Result<BTreeMap<ItemId, Vec<MemorySong>>, String> {
    let mut fetched = fetched(workspace, entries.keys(), lines)?;
    Ok((entries.iter())
        .map(|(item, entry)| {
            let songs = match fetched.remove(item) {
                Some(fetched) => fetched.into_iter().map(Into::into).collect(),
                None => {
                    let lines = lines.get(item).map_or(&[][..], Vec::as_slice);
                    listed(&entry.record, lines)
                }
            };
            (*item, songs)
        })
        .collect())
}

/// The [`placed`] songs of one item.
pub(super) fn of(workspace: &Workspace, item: ItemId) -> Result<Vec<MemorySong>, String> {
    let entries = workspace.items_by_id(&[item]).map_err(error)?;
    let lines = workspace.song_lines_by_id(&[item]).map_err(error)?;
    let songs = placed(workspace, &entries, &lines)?.remove(&item);
    Ok(songs.unwrap_or_default())
}
