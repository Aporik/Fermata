//! In which language captions and chat show, for every video of the Archive.

use fermata_core::index::{CaptionMode, ChatMode, WatchModes};
use tauri::State;

use super::{Opened, blocking, error, lock};

#[tauri::command]
#[specta::specta]
pub async fn watch_modes(opened: State<'_, Opened>) -> Result<WatchModes, String> {
    blocking(opened, |library| {
        lock(&library.workspace).watch_modes().map_err(error)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_caption_mode(mode: CaptionMode, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        (lock(&library.workspace).set_caption_mode(mode)).map_err(error)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_chat_mode(mode: ChatMode, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        (lock(&library.workspace).set_chat_mode(mode)).map_err(error)
    })
    .await
}
