//! What the player and Settings call to make captions on this PC.
//!
//! The page subscribes once, reads what an item has with [`caption_recognition`], and says what it
//! plays with [`want_recognition`]. Work runs only for an item that is both asked and wanted. New
//! rows arrive with the item's captions, which the page reads again on [`RecognitionEvent::Rows`].
#![expect(
    dead_code,
    unused_variables,
    reason = "nothing recognizes speech yet, so these commands have no effect"
)]

use std::sync::Arc;

use fermata_core::archive::{ItemId, VersionId};
use fermata_core::music::On;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel;

use super::package::{MEMORY, NAME, SIZE, Speech};
use crate::asset;
use crate::language::model_commands::ModelState;
use crate::media::{error, run_blocking};

/// What this PC has made for the bar that plays, and what it can still make.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Recognition {
    /// The captions that show come from this PC.
    rows: bool,
    /// Null when this PC can make no captions for what plays. Rows made before can still show.
    offer: Option<RecognitionOffer>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecognitionOffer {
    /// The person asked for this item and has not stopped it.
    asked: bool,
    /// How much of the bar's sound is done. 0 only when nothing is, and 100 only when all is.
    percent: u8,
    /// When YouTube is asked for its captions again. Null when no such ask is planned.
    ask_at: Option<String>,
}

#[derive(Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RecognitionEvent {
    /// Sent on subscribing and on every change.
    State {
        /// Null while idle.
        item: Option<ItemId>,
        state: RecognitionState,
    },
    /// The item's captions and its [`Recognition`] changed.
    Rows { item: ItemId },
}

#[derive(Clone, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RecognitionState {
    /// The wanted item is not asked, no model is installed, or nothing is left to do, except what
    /// failed and waits for the next visit or `ask_recognition`.
    Idle,
    /// The model loads, the first chunk runs, or the item's promotion comes first.
    Preparing,
    Working {
        /// As [`RecognitionOffer::percent`].
        percent: u8,
    },
    /// Nothing more is made until `ask_recognition`, or until the item is wanted anew.
    Failed { reason: RecognitionFailure },
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RecognitionFailure {
    /// The model did not start.
    Start,
    /// The sound could not be read or recognized.
    Sound,
    /// The captions could not be saved.
    Save,
}

/// The item that Watch shows with captions on.
#[derive(Clone, Deserialize, Type)]
pub struct WantedRecognition {
    item: ItemId,
    /// The version that plays on its own seconds instead of the item's clock.
    alone: Option<VersionId>,
    /// The second that plays, on the clock that plays.
    at: f64,
}

/// The one model that recognizes speech.
#[derive(Serialize, Type)]
pub struct SpeechModel {
    name: String,
    /// The size of the download in bytes.
    // Export a JS number, as the model is far below 2^53 bytes.
    #[specta(type = u32)]
    size: u64,
    /// Memory in use while it is loaded, in bytes.
    #[specta(type = u32)]
    memory: u64,
    state: ModelState,
}

/// `length` and `alone` are as `original_captions` takes them.
#[tauri::command]
#[specta::specta]
pub async fn caption_recognition(
    item: ItemId,
    on: On,
    length: Option<f64>,
    alone: Option<VersionId>,
) -> Result<Recognition, String> {
    Ok(Recognition {
        rows: false,
        offer: None,
    })
}

/// Makes the item's captions from now on whenever it is wanted. Tries again now what failed.
#[tauri::command]
#[specta::specta]
pub async fn ask_recognition(item: ItemId) -> Result<(), String> {
    Ok(())
}

/// Takes the ask back. What is made stays.
#[tauri::command]
#[specta::specta]
pub async fn stop_recognition(item: ItemId) -> Result<(), String> {
    Ok(())
}

/// Replaces what to make captions for. Null when Watch shows no captions or the window is closed
/// to the tray.
// Not async, so calls keep their order.
#[tauri::command]
#[specta::specta]
pub fn want_recognition(wanted: Option<WantedRecognition>) {}

/// Reports to the latest subscriber alone, beginning with the state.
#[tauri::command]
#[specta::specta]
pub fn subscribe_recognition(listener: Channel<RecognitionEvent>) {
    let _ = listener.send(RecognitionEvent::State {
        item: None,
        state: RecognitionState::Idle,
    });
}

/// Reads or changes what is installed.
async fn with<T: Send + 'static>(
    speech: State<'_, Arc<Speech>>,
    act: impl FnOnce(&Speech) -> asset::Result<T> + Send + 'static,
) -> Result<T, String> {
    let speech = speech.inner().clone();
    run_blocking(move || act(&speech).map_err(error)).await?
}

#[tauri::command]
#[specta::specta]
pub async fn speech_model(speech: State<'_, Arc<Speech>>) -> Result<SpeechModel, String> {
    let presence = with(speech, |speech| Ok(speech.presence())).await?;
    Ok(SpeechModel {
        name: NAME.into(),
        size: SIZE,
        memory: MEMORY,
        state: presence.into(),
    })
}

/// Downloads the model, or tries again now.
#[tauri::command]
#[specta::specta]
pub async fn download_speech_model(speech: State<'_, Arc<Speech>>) -> Result<(), String> {
    with(speech, Speech::download).await
}

/// Cancels the download. One that has finished by then stays installed.
#[tauri::command]
#[specta::specta]
pub async fn cancel_speech_model(speech: State<'_, Arc<Speech>>) -> Result<(), String> {
    with(speech, |speech| {
        speech.cancel();
        Ok(())
    })
    .await
}

/// Deletes the model's files. Captions that it made stay.
#[tauri::command]
#[specta::specta]
pub async fn remove_speech_model(speech: State<'_, Arc<Speech>>) -> Result<(), String> {
    with(speech, Speech::remove).await
}
