//! Song pages and singing statistics, counted on read from the Workspace's song lines.

use fermata_core::archive::ChannelId;
use fermata_core::index::Workspace;
use fermata_core::music::stats::{self, ChannelStats, SongPage};
use jiff::Timestamp;
use jiff::tz::Offset;
use tauri::State;

use super::setlists::{Songs, error, refreshed};
use crate::media::{Library, Opened, blocking};

/// Reads with the song lines brought up to date. `offset` is the screen's minutes east of UTC,
/// which sets where a day of a trend begins.
fn read<T>(
    library: &Library,
    offset: i32,
    work: impl FnOnce(&Workspace, &Songs, Timestamp, Offset) -> fermata_core::index::Result<T>,
) -> Result<T, String> {
    let offset = Offset::from_seconds(offset.saturating_mul(60)).map_err(error)?;
    let (workspace, songs) = refreshed(library, || Ok(()))?;
    work(&workspace, &songs, Timestamp::now(), offset).map_err(error)
}

/// Every performance of the song `key`, or `null` when the Archive holds none.
#[tauri::command]
#[specta::specta]
pub async fn song_page(
    key: String,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Option<SongPage>, String> {
    blocking(opened, move |library| {
        read(&library, offset, |workspace, songs, now, offset| {
            stats::song_page(workspace, &songs.layers(), &key, now, offset)
        })
    })
    .await
}

/// One channel's repertoire, artists and singing, or `null` when the channel is gone.
#[tauri::command]
#[specta::specta]
pub async fn channel_song_stats(
    channel: ChannelId,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Option<ChannelStats>, String> {
    blocking(opened, move |library| {
        read(&library, offset, |workspace, _, now, offset| {
            stats::channel_stats(workspace, channel, now, offset)
        })
    })
    .await
}
