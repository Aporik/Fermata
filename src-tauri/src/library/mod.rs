//! Finding items across every channel, and showing their folders.

pub mod turns;

use std::path::PathBuf;

use fermata_core::archive::{
    AttachmentKind, Channel, ChannelId, Item, ItemId, PlaylistId, SourceId,
};
use fermata_core::index::{self, Workspace};
use fermata_core::library::{
    self, EarlierDetails, LibraryItem, LibraryPlaylist, LibraryQuery, LibraryResults,
    PlaylistDetail, SearchScope, TranscriptResults,
};
use serde::Serialize;
use specta::Type;
use tauri::State;

use crate::media::{Library, Opened, blocking, lock, shell};
use crate::music::setlists::refreshed;
use turns::{Searches, Turn};

/// Searches the Workspace. Fails when a newer call arrives before it reads.
#[tauri::command]
#[specta::specta]
pub async fn search_library(
    query: LibraryQuery,
    turn: Turn,
    opened: State<'_, Opened>,
    searches: State<'_, Searches>,
) -> Result<LibraryResults, String> {
    let arrived = searches.library.arrive(turn);
    blocking(opened, move |library| {
        let (workspace, _) = refreshed(&library, || arrived.check())?;
        arrived.check()?;
        library::search(&workspace, &query).map_err(|error| error.to_string())
    })
    .await
}

/// Segments of each item's shown transcript that hold every word of the text. Fails when a newer
/// call arrives before it reads.
#[tauri::command]
#[specta::specta]
pub async fn search_transcripts(
    scope: SearchScope,
    turn: Turn,
    opened: State<'_, Opened>,
    searches: State<'_, Searches>,
) -> Result<TranscriptResults, String> {
    let arrived = searches.transcripts.arrive(turn);
    blocking(opened, move |library| {
        let workspace = lock(&library.workspace);
        arrived.check()?;
        library::search_transcripts(&workspace, &scope).map_err(|error| error.to_string())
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

/// The names of the channels of a collaboration besides the item's own, from the item's saved `info.json`.
#[tauri::command]
#[specta::specta]
pub async fn item_collaborators(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<Vec<String>, String> {
    blocking(opened, move |library| {
        let (folder, record, owner) = item_record(&library, item)?;
        library::collaborators(&folder, &record, &owner).map_err(|error| error.to_string())
    })
    .await
}

/// What an item already has, so its menu says which of its actions would run again.
#[derive(Serialize, Type)]
pub struct ItemResults {
    /// A chat file, from a recording, a save or an import.
    chat: bool,
    /// A transcript from a successful run.
    transcript: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn item_results(item: ItemId, opened: State<'_, Opened>) -> Result<ItemResults, String> {
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let entry = (archive.catalog().items.get(&item)).ok_or("the item is not in the Archive")?;
        Ok(ItemResults {
            chat: (entry.record.attachments().iter())
                .any(|attachment| attachment.kind == AttachmentKind::LiveChat),
            transcript: lock(&library.workspace)
                .has_generated_transcript(item)
                .map_err(|error| error.to_string())?,
        })
    })
    .await
}

/// The titles and descriptions an item had before, newest first.
#[tauri::command]
#[specta::specta]
pub async fn earlier_item_details(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<Vec<EarlierDetails>, String> {
    blocking(opened, move |library| {
        let (folder, record, _) = item_record(&library, item)?;
        library::earlier_details(&folder, &record.title, record.description.as_deref())
            .map_err(|error| error.to_string())
    })
    .await
}

/// The broadcasts that a Live tab last listed as live, sorted by channel name and title.
#[tauri::command]
#[specta::specta]
pub async fn library_on_air(opened: State<'_, Opened>) -> Result<Vec<LibraryItem>, String> {
    read(opened, library::on_air).await
}

/// The item of a YouTube video, or `None` when no channel holds it.
#[tauri::command]
#[specta::specta]
pub async fn youtube_item(
    video: String,
    opened: State<'_, Opened>,
) -> Result<Option<LibraryItem>, String> {
    blocking(opened, move |library| {
        let source = SourceId::youtube(video);
        let Some(item) = lock(&library.archive).catalog().item_by_source(&source) else {
            return Ok(None);
        };
        let mut found = library::items(&lock(&library.workspace), &[item])
            .map_err(|error| error.to_string())?;
        Ok(found.pop())
    })
    .await
}

/// Copies the item's folder, its record and its channel, so that their files are read without the lock.
fn item_record(library: &Library, item: ItemId) -> Result<(PathBuf, Item, Channel), String> {
    let archive = lock(&library.archive);
    let folder = archive.item_folder(item).map_err(|e| e.to_string())?;
    let entry = (archive.catalog().items.get(&item)).ok_or("the item is not in the Archive")?;
    let owner = (archive.catalog().channels.get(&entry.owner)).ok_or("the item has no channel")?;
    Ok((folder, entry.record.clone(), owner.record.clone()))
}

/// Every tag of the person's own on an item, once ignoring case, width, and kana script, sorted
/// that way.
#[tauri::command]
#[specta::specta]
pub async fn library_tags(opened: State<'_, Opened>) -> Result<Vec<String>, String> {
    read(opened, library::own_tags).await
}

/// Every followed playlist in the Workspace, or only those that `publisher` published, sorted by
/// name.
#[tauri::command]
#[specta::specta]
pub async fn list_playlists(
    publisher: Option<ChannelId>,
    opened: State<'_, Opened>,
) -> Result<Vec<LibraryPlaylist>, String> {
    read(opened, move |workspace| {
        library::playlists(workspace, publisher)
    })
    .await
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
pub async fn reveal_item(item: ItemId, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let folder = {
            let archive = lock(&library.archive);
            let entry = archive
                .catalog()
                .items
                .get(&item)
                .ok_or("the item is not in the Archive")?;
            archive.root().join(&entry.folder)
        };
        shell::open_folder(&folder)
    })
    .await
}
