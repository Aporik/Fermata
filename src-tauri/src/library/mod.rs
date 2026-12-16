//! Finding items across every channel, and showing their folders.

use fermata_core::archive::ItemId;
use fermata_core::library::{self, LibraryQuery, LibraryResults};
use tauri::State;

use crate::media::{Opened, lock};

/// Searches the Workspace, so it answers while the Archive is disconnected.
#[tauri::command]
#[specta::specta]
pub async fn search_library(
    query: LibraryQuery,
    opened: State<'_, Opened>,
) -> Result<LibraryResults, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        library::search(&lock(&library.workspace), &query).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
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
