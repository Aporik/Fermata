//! Finding items across every channel, and showing their folders.

use fermata_core::archive::{ItemId, PlaylistId};
use fermata_core::index::{self, Workspace};
use fermata_core::library::{
    self, LibraryItem, LibraryPlaylist, LibraryQuery, LibraryResults, PlaylistDetail,
    TranscriptResults,
};
use tauri::State;

use crate::media::{Opened, blocking, lock};

/// Searches the Workspace.
#[tauri::command]
#[specta::specta]
pub async fn search_library(
    query: LibraryQuery,
    opened: State<'_, Opened>,
) -> Result<LibraryResults, String> {
    read(opened, move |workspace| library::search(workspace, &query)).await
}

/// Segments of each item's shown transcript that hold every word of `text`.
#[tauri::command]
#[specta::specta]
pub async fn search_transcripts(
    text: String,
    opened: State<'_, Opened>,
) -> Result<TranscriptResults, String> {
    read(opened, move |workspace| {
        library::search_transcripts(workspace, &text)
    })
    .await
}

/// Reads the Workspace, so it answers while the Archive is disconnected.
async fn read<T: Send + 'static>(
    opened: State<'_, Opened>,
    read: impl FnOnce(&Workspace) -> index::Result<T> + Send + 'static,
) -> Result<T, String> {
    blocking(opened, move |library| {
        read(&lock(&library.workspace)).map_err(|error| error.to_string())
    })
    .await
}

/// The items with these IDs, in this order. An ID the Workspace does not hold is left out.
#[tauri::command]
#[specta::specta]
pub async fn library_items(
    items: Vec<ItemId>,
    opened: State<'_, Opened>,
) -> Result<Vec<LibraryItem>, String> {
    read(opened, move |workspace| library::items(workspace, &items)).await
}

/// The items marked as favorites. Channels go by name, and each lists its items newest first.
#[tauri::command]
#[specta::specta]
pub async fn favorite_items(opened: State<'_, Opened>) -> Result<Vec<LibraryItem>, String> {
    read(opened, library::favorites).await
}

/// Every tag on an item, once ignoring case, width, and kana script, sorted that way, without
/// `singing`, which the setlist sets.
#[tauri::command]
#[specta::specta]
pub async fn library_tags(opened: State<'_, Opened>) -> Result<Vec<String>, String> {
    read(opened, |workspace| {
        let mut tags = library::tags(workspace)?;
        tags.retain(|tag| !crate::user::is_singing(tag));
        Ok(tags)
    })
    .await
}

/// Every followed playlist in the Workspace, sorted by name.
#[tauri::command]
#[specta::specta]
pub async fn list_playlists(opened: State<'_, Opened>) -> Result<Vec<LibraryPlaylist>, String> {
    read(opened, library::playlists).await
}

/// One followed playlist in saved order, with removed entries most recently seen first.
#[tauri::command]
#[specta::specta]
pub async fn get_playlist(
    playlist: PlaylistId,
    opened: State<'_, Opened>,
) -> Result<Option<PlaylistDetail>, String> {
    read(opened, move |workspace| {
        library::playlist(workspace, playlist)
    })
    .await
}

/// Opens the item folder in the file manager.
#[tauri::command]
#[specta::specta]
pub fn reveal_item(item: ItemId, opened: State<'_, Opened>) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let folder = {
        let archive = lock(&library.archive);
        let entry = archive
            .catalog()
            .items
            .get(&item)
            .ok_or("the item is not in the Archive")?;
        archive.root().join(&entry.folder)
    };
    tauri_plugin_opener::open_path(folder, None::<&str>).map_err(|error| error.to_string())
}
