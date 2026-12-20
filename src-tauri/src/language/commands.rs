use std::sync::Arc;

use fermata_core::archive::{ItemId, Live};
use fermata_core::import::Cancel;
use serde::Serialize;
use specta::Type;
use tauri::State;

use super::jobs::{SummaryStage, audio};
use super::package::SummaryModel;
use crate::media::{Library, Opened, blocking, lock};

fn error(e: impl ToString) -> String {
    e.to_string()
}

#[tauri::command]
#[specta::specta]
pub async fn summarize(
    item: ItemId,
    regenerate: bool,
    opened: State<'_, Opened>,
    model: State<'_, Arc<SummaryModel>>,
) -> Result<(), String> {
    blocking(opened, move |library| enqueue(&library, item, regenerate)).await?;
    model.request();
    Ok(())
}

pub(super) fn enqueue(library: &Library, item: ItemId, regenerate: bool) -> Result<(), String> {
    if !library.connected() {
        return Err("missing media".into());
    }
    let sound = audio(library, item, &Cancel::default());
    let archive = lock(&library.archive);
    if archive
        .summary_snapshot(item, &sound)
        .map_err(error)?
        .is_none()
    {
        return Err("no playable transcript".into());
    }
    if !lock(&library.workspace)
        .request_summary(item, regenerate)
        .map_err(error)?
    {
        return Err("summary already queued".into());
    }
    Ok(())
}

#[derive(Serialize, Type)]
pub struct SummaryJob {
    item: ItemId,
    title: String,
    regenerate: bool,
    stage: SummaryStage,
}

#[tauri::command]
#[specta::specta]
pub async fn summary_jobs(
    opened: State<'_, Opened>,
    model: State<'_, Arc<SummaryModel>>,
) -> Result<Vec<SummaryJob>, String> {
    let waiting = if model.ready() {
        SummaryStage::Queued
    } else {
        SummaryStage::Model {
            retrying: model.retrying(),
            percent: model.transfer.percent(),
        }
    };
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let jobs = lock(&library.summaries);
        let pending = lock(&library.workspace)
            .pending_summaries()
            .map_err(error)?;
        let mut rows = Vec::new();
        for request in &pending {
            let item = request.item;
            let Some(entry) = archive.catalog().items.get(&item) else {
                continue;
            };
            let stage = jobs.stage(item).unwrap_or_else(|| {
                if entry.record.live == Some(Live::Provisional) {
                    SummaryStage::Queued
                } else {
                    waiting.clone()
                }
            });
            rows.push(SummaryJob {
                item,
                title: entry.record.title.clone(),
                regenerate: request.regenerate,
                stage,
            });
        }
        for (request, stage) in &jobs.ended {
            let item = request.item;
            if !pending.iter().any(|r| r.item == item)
                && let Some(entry) = archive.catalog().items.get(&item)
            {
                rows.push(SummaryJob {
                    item,
                    title: entry.record.title.clone(),
                    regenerate: request.regenerate,
                    stage: stage.clone(),
                });
            }
        }
        Ok(rows)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_summary(item: ItemId, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let mut jobs = lock(&library.summaries);
        jobs.cancel(&mut lock(&library.workspace), item)
            .map_err(error)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn automatic_summary(opened: State<'_, Opened>) -> Result<bool, String> {
    blocking(opened, |library| {
        lock(&library.workspace).automatic_summary().map_err(error)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_automatic_summary(on: bool, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        lock(&library.workspace)
            .set_automatic_summary(on)
            .map_err(error)
    })
    .await
}
