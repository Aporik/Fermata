//! Imports of picked files and folders, and opening media in the default player.

pub(crate) mod cache;
pub mod captions;
mod facts;
mod library;
pub mod playback;
pub mod screenshots;
pub(crate) mod shell;
pub mod stream;
pub mod watch_modes;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fermata_core::archive::{ChannelId, ItemId};
use fermata_core::import::{Batch, EntryId, Found, ImportError, ImportPlan, Status};
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel as Events;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::background::Background;

pub use fermata_core::lock;
pub use library::Library;
pub(crate) use library::{ARCHIVE_VARIABLE, check_root, open_archive};

/// The Archive this run works on. Managed only once one opens, always as `Ok`.
pub type Opened = Result<Arc<Library>, String>;

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportLibrary {
    channels: Vec<ImportChannel>,
    /// Why imports cannot run, when ffmpeg or ffprobe is missing.
    missing_tool: Option<String>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportChannel {
    id: ChannelId,
    name: String,
}

/// A state of one entry of a running batch.
#[derive(Clone, Serialize, Type)]
pub struct EntryStatus {
    entry: EntryId,
    status: ImportStatus,
}

#[derive(Clone, Serialize, Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImportStatus {
    Probing,
    /// Milliseconds of the source copied so far.
    Copying {
        position_ms: u32,
        duration_ms: Option<u32>,
    },
    Publishing,
    Done {
        item: ItemId,
    },
    Cancelled,
    Failed {
        reason: ImportFailure,
        detail: String,
    },
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ImportFailure {
    UnassignedEntries,
    MissingTool,
    Unreadable,
    Unsupported,
    AlreadyImporting,
    InsideArchive,
    InvalidYoutubeId,
    Duplicate,
    AlreadyImported,
    Copy,
    Archive,
}

impl From<&Status> for ImportStatus {
    fn from(status: &Status) -> Self {
        match status {
            Status::Probing => Self::Probing,
            Status::Copying { position, duration } => Self::Copying {
                position_ms: millis(*position),
                duration_ms: duration.map(millis),
            },
            Status::Publishing => Self::Publishing,
            Status::Done(item) => Self::Done { item: *item },
            Status::Cancelled => Self::Cancelled,
            Status::Failed(error) => failed(error),
        }
    }
}

fn millis(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

fn failed(error: &ImportError) -> ImportStatus {
    let reason = match error {
        ImportError::UnassignedEntries(_) => ImportFailure::UnassignedEntries,
        ImportError::MissingTool(_) => ImportFailure::MissingTool,
        ImportError::Source(..) => ImportFailure::Unreadable,
        ImportError::Unsupported(_) => ImportFailure::Unsupported,
        ImportError::AlreadyImporting(_) => ImportFailure::AlreadyImporting,
        ImportError::InsideArchive(_) => ImportFailure::InsideArchive,
        ImportError::InvalidYoutubeId(_) => ImportFailure::InvalidYoutubeId,
        ImportError::Duplicate(_) => ImportFailure::Duplicate,
        ImportError::AlreadyImported(_) => ImportFailure::AlreadyImported,
        ImportError::Remux(_) => ImportFailure::Copy,
        ImportError::Archive(_) => ImportFailure::Archive,
    };
    ImportStatus::Failed {
        reason,
        detail: error.to_string(),
    }
}

pub fn error(e: impl ToString) -> String {
    e.to_string()
}

/// Runs `work` away from the async runtime.
pub async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(error)
}

/// Runs `work` on the open Library away from the async runtime.
pub async fn blocking<T: Send + 'static>(
    opened: State<'_, Opened>,
    work: impl FnOnce(Arc<Library>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let library = opened.inner().clone()?;
    run_blocking(move || work(library)).await?
}

fn library(opened: &Opened) -> Result<Arc<Library>, String> {
    opened.clone()
}

/// The channels that can receive an import, by name.
#[tauri::command]
#[specta::specta]
pub async fn import_library(opened: State<'_, Opened>) -> Result<ImportLibrary, String> {
    blocking(opened, |library| {
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        let mut channels: Vec<_> = catalog
            .channels
            .values()
            .map(|entry| ImportChannel {
                id: entry.record.id(),
                name: entry.record.name.clone(),
            })
            .collect();
        channels.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(ImportLibrary {
            channels,
            missing_tool: library.importer.as_ref().err().map(ToString::to_string),
        })
    })
    .await
}

/// Asks for files, or for one folder, to import. Empty when the person closes the dialog.
#[tauri::command]
#[specta::specta]
pub async fn pick_import_sources(folder: bool, app: AppHandle) -> Result<Vec<String>, String> {
    run_blocking(move || {
        let dialog = app.dialog().file();
        let picked = if folder {
            dialog.blocking_pick_folder().into_iter().collect()
        } else {
            dialog.blocking_pick_files().unwrap_or_default()
        };
        picked
            .into_iter()
            .filter_map(|path| path.into_path().ok())
            .map(|path| path.display().to_string())
            .collect()
    })
    .await
}

/// Reads picked files and folders into a plan and writes nothing. Each entry and orphan reaches
/// `on_found` as soon as it is known.
#[tauri::command]
#[specta::specta]
pub async fn plan_import(
    paths: Vec<String>,
    on_found: Events<Found>,
    opened: State<'_, Opened>,
) -> Result<ImportPlan, String> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    blocking(opened, move |library| {
        let importer = library.importer.as_ref().map_err(ToString::to_string)?;
        importer
            .plan(&library.archive, &paths, |found| {
                let _ = on_found.send(found.clone());
            })
            .map_err(|error| error.to_string())
    })
    .await
}

/// Imports the `Ready` and `Attach` entries of assigned groups one at a time and returns the
/// batch number. Every state of every entry arrives on `on_status`.
#[tauri::command]
#[specta::specta]
pub async fn start_import(
    plan: ImportPlan,
    on_status: Events<EntryStatus>,
    opened: State<'_, Opened>,
    background: State<'_, Arc<Background>>,
) -> Result<u32, String> {
    let background = background.inner().clone();
    blocking(opened, move |library| {
        if let Err(error) = &library.importer {
            return Err(error.to_string());
        }
        let batch = Batch::new(plan).map_err(|error| error.to_string())?;
        let id = library.start_batch(&batch);
        let cancel = batch.cancel().clone();
        let running = library.clone();
        let started = library.jobs.spawn(cancel, move || {
            running.detection.prefetch(&running);
            if let Ok(importer) = &running.importer {
                importer.run_batch(
                    &running.archive,
                    &running.workspace,
                    &batch,
                    |entry, status| {
                        let status = status.into();
                        let _ = on_status.send(EntryStatus { entry, status });
                    },
                );
            }
            running.end_batch(id);
            background.wake();
        });
        if !started {
            library.end_batch(id);
            return Err("Fermata is quitting".into());
        }
        Ok(id)
    })
    .await
}

/// Stops one entry of a batch, or every entry that has not published when `entry` is `None`.
#[tauri::command]
#[specta::specta]
pub fn cancel_import(
    batch: u32,
    entry: Option<EntryId>,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    library(&opened)?.cancel(batch, entry);
    Ok(())
}

/// Opens the representative version of an item in the default player.
#[tauri::command]
#[specta::specta]
pub async fn open_item(item: ItemId, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let file = {
            let archive = lock(&library.archive);
            let entry = archive
                .catalog()
                .items
                .get(&item)
                .ok_or("the item is not in the Archive")?;
            let version = entry
                .record
                .representative()
                .ok_or("the item has no media")?;
            archive.root().join(&entry.folder).join(version.file_name())
        };
        shell::open_file(&file)
    })
    .await
}
