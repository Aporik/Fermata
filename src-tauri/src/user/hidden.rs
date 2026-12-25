//! Commands that take items out of lists and back.

use std::sync::Arc;

use fermata_core::archive::{self, ItemId};
use fermata_core::queue::{Job, Origin, Purpose};
use jiff::Timestamp;
use tauri::State;

use crate::background::Background;
use crate::live::Recorder;
use crate::media::{Library, Opened, blocking, lock};
use crate::youtube::download::Downloads;

/// The items that the person hid.
#[tauri::command]
#[specta::specta]
pub async fn hidden_items(opened: State<'_, Opened>) -> Result<Vec<ItemId>, String> {
    blocking(opened, |library| {
        let hidden = lock(&library.workspace).hidden();
        Ok(hidden
            .map_err(|error| error.to_string())?
            .into_iter()
            .collect())
    })
    .await
}

/// Takes the items out of lists, or back with `hidden` false. The files stay. What rules would
/// save of a hidden item waits meanwhile. An item that fails leaves the others changed.
#[tauri::command]
#[specta::specta]
pub async fn hide_items(
    items: Vec<ItemId>,
    hidden: bool,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<(), String> {
    let (downloads, background) = (downloads.inner().clone(), background.inner().clone());
    let recorder = recorder.inner().clone();
    blocking(opened, move |library| {
        let mut saves = Vec::new();
        let mut failed = None;
        for item in items {
            match hide(&library, item, hidden) {
                Ok(save) => saves.extend(save),
                Err(error) => {
                    failed.get_or_insert(error);
                }
            }
        }
        downloads.ended_all(&library, saves);
        recorder.wake();
        background.wake();
        failed.map_or(Ok(()), Err)
    })
    .await
}

/// Hides the item or shows it again. Returns the save that a rule queued for it, whose state the
/// windows show anew.
pub(crate) fn hide(library: &Library, item: ItemId, hidden: bool) -> Result<Option<Job>, String> {
    let mut archive = lock(&library.archive);
    let mut workspace = lock(&library.workspace);
    let _: archive::Saved = archive
        .edit_user_work(item, Timestamp::now(), &mut workspace, |work| {
            work.hidden = hidden;
        })
        .map_err(|error| error.to_string())?;
    let save = workspace
        .job(item, Purpose::Media)
        .map_err(|error| error.to_string())?;
    Ok(save.filter(|job| job.state.is_open() && matches!(job.origin, Origin::Rule(_))))
}
