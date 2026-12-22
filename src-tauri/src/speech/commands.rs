use std::sync::Arc;

use fermata_core::archive::ItemId;
use serde::Serialize;
use specta::Type;
use tauri::State;

use super::Speech;
use super::jobs::{TranscriptStage, waiting};
use crate::media::{Opened, blocking, lock};

fn error(e: impl ToString) -> String {
    e.to_string()
}

/// Whether the item has a transcript from a successful run, for `다시 생성`.
#[tauri::command]
#[specta::specta]
pub async fn transcript_generated(item: ItemId, opened: State<'_, Opened>) -> Result<bool, String> {
    blocking(opened, move |library| {
        lock(&library.workspace)
            .has_generated_transcript(item)
            .map_err(error)
    })
    .await
}

/// `스크립트 생성` or `다시 생성` for the item's representative.
#[tauri::command]
#[specta::specta]
pub async fn transcribe(
    item: ItemId,
    opened: State<'_, Opened>,
    speech: State<'_, Arc<Speech>>,
) -> Result<(), String> {
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let entry = archive.catalog().items.get(&item).ok_or("missing item")?;
        let version = entry.record.representative().ok_or("missing media")?;
        if !library.connected() || entry.missing.contains(&version.id) {
            return Err("missing media".into());
        }
        if lock(&library.workspace)
            .request_transcript(item)
            .map_err(error)?
        {
            Ok(())
        } else {
            Err("transcript already queued".into())
        }
    })
    .await?;
    speech.request();
    Ok(())
}

#[derive(Serialize, Type)]
pub struct TranscriptJob {
    item: ItemId,
    title: String,
    stage: TranscriptStage,
}

/// Waiting and running runs in the order they run, then the last ended ones.
#[tauri::command]
#[specta::specta]
pub async fn transcript_jobs(
    opened: State<'_, Opened>,
    speech: State<'_, Arc<Speech>>,
) -> Result<Vec<TranscriptJob>, String> {
    let waiting = waiting(&speech);
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let jobs = lock(&library.transcription);
        let pending = (lock(&library.workspace).pending_transcripts()).map_err(error)?;
        let row = |item, stage: &TranscriptStage| {
            let title = archive.catalog().items.get(&item)?.record.title.clone();
            let stage = stage.clone();
            Some(TranscriptJob { item, title, stage })
        };
        let mut rows: Vec<_> = (pending.iter())
            .filter_map(|r| row(r.item, jobs.stage(r.item).unwrap_or(&waiting)))
            .collect();
        for (item, stage) in jobs.ended() {
            if !pending.iter().any(|r| r.item == *item) {
                rows.extend(row(*item, stage));
            }
        }
        Ok(rows)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_transcript(item: ItemId, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let mut jobs = lock(&library.transcription);
        jobs.cancel(&mut lock(&library.workspace), item)
            .map_err(error)
    })
    .await
}

/// Clears the ended runs of `items` from Downloads. Their transcripts stay.
#[tauri::command]
#[specta::specta]
pub async fn dismiss_transcripts(
    items: Vec<ItemId>,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    blocking(opened, move |library| {
        lock(&library.transcription).dismiss(&items);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn automatic_transcription(opened: State<'_, Opened>) -> Result<bool, String> {
    blocking(opened, |library| {
        lock(&library.workspace)
            .automatic_transcription()
            .map_err(error)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_automatic_transcription(
    on: bool,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    blocking(opened, move |library| {
        lock(&library.workspace)
            .set_automatic_transcription(on)
            .map_err(error)
    })
    .await
}
