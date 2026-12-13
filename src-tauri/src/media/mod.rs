//! Local channels, file imports, and opening media in the default player.

mod library;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use fermata_core::MediaKind;
use fermata_core::archive::{Channel, ChannelId, Item, ItemId, Version};
use fermata_core::import::{ImportError, Request, Status};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Channel as Events;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

pub use library::Library;
use library::lock;

/// The Archive that opened at launch, or why none did.
pub type Opened = Result<Arc<Library>, String>;

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportLibrary {
    archive: String,
    channels: Vec<ImportChannel>,
    /// Why imports cannot run, when ffmpeg or ffprobe is missing.
    missing_tool: Option<String>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportChannel {
    #[specta(type = String)]
    id: ChannelId,
    name: String,
    /// Sorted by title.
    items: Vec<ImportedItem>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportedItem {
    #[specta(type = String)]
    id: ItemId,
    title: String,
    /// The kind of the representative version. `None` for an item known only by its metadata.
    media: Option<Media>,
    /// The representative file is not in the item folder.
    missing: bool,
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Media {
    Video,
    Audio,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    #[specta(type = String)]
    channel: ChannelId,
    source: String,
    youtube_id: Option<String>,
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
        #[specta(type = String)]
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
    MissingTool,
    Unreadable,
    Unsupported,
    AlreadyImporting,
    InsideArchive,
    InvalidYoutubeId,
    Duplicate,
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
        ImportError::MissingTool(_) => ImportFailure::MissingTool,
        ImportError::Source(..) => ImportFailure::Unreadable,
        ImportError::Unsupported(_) => ImportFailure::Unsupported,
        ImportError::AlreadyImporting(_) => ImportFailure::AlreadyImporting,
        ImportError::InsideArchive(_) => ImportFailure::InsideArchive,
        ImportError::InvalidYoutubeId(_) => ImportFailure::InvalidYoutubeId,
        ImportError::Duplicate(_) => ImportFailure::Duplicate,
        ImportError::Remux(_) => ImportFailure::Copy,
        ImportError::Archive(_) => ImportFailure::Archive,
    };
    ImportStatus::Failed {
        reason,
        detail: error.to_string(),
    }
}

fn representative(item: &Item) -> Option<Version> {
    let id = item.representative()?;
    item.versions()
        .iter()
        .copied()
        .find(|version| version.id == id)
}

fn library(opened: &Opened) -> Result<Arc<Library>, String> {
    opened.clone()
}

/// The open Archive and the channels that can receive an import.
#[tauri::command]
#[specta::specta]
pub fn import_library(opened: State<'_, Opened>) -> Result<ImportLibrary, String> {
    let library = library(&opened)?;
    let archive = lock(&library.archive);
    let catalog = archive.catalog();
    let mut channels: Vec<_> = catalog
        .channels
        .values()
        .map(|entry| ImportChannel {
            id: entry.record.id(),
            name: entry.record.name.clone(),
            items: Vec::new(),
        })
        .collect();
    channels.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in catalog.items.values() {
        let Some(channel) = channels
            .iter_mut()
            .find(|channel| channel.id == entry.owner)
        else {
            continue;
        };
        let version = representative(&entry.record);
        channel.items.push(ImportedItem {
            id: entry.record.id(),
            title: entry.record.title.clone(),
            media: version.map(|version| match version.kind {
                MediaKind::Video => Media::Video,
                MediaKind::Audio => Media::Audio,
            }),
            missing: version.is_some_and(|version| entry.missing.contains(&version.id)),
        });
    }
    for channel in &mut channels {
        channel.items.sort_by(|a, b| a.title.cmp(&b.title));
    }
    Ok(ImportLibrary {
        archive: archive.root().display().to_string(),
        channels,
        missing_tool: library.importer.as_ref().err().map(ToString::to_string),
    })
}

/// Saves a channel that has a name and no YouTube source.
#[tauri::command]
#[specta::specta]
pub fn create_local_channel(
    name: String,
    opened: State<'_, Opened>,
) -> Result<ImportChannel, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a channel needs a name".into());
    }
    let library = library(&opened)?;
    let channel = Channel::new(name, vec![]);
    let mut archive = lock(&library.archive);
    let _ = archive
        .create_channel(&channel, &mut lock(&library.workspace))
        .map_err(|error| error.to_string())?;
    Ok(ImportChannel {
        id: channel.id(),
        name: channel.name,
        items: Vec::new(),
    })
}

/// Asks for a file to import. `None` when the person closes the dialog.
#[tauri::command]
#[specta::specta]
pub async fn pick_import_source(app: AppHandle) -> Option<String> {
    let path = app.dialog().file().blocking_pick_file()?;
    path.into_path().ok().map(|path| path.display().to_string())
}

/// Starts an import and returns its job number. Every state arrives on `on_status`.
#[tauri::command]
#[specta::specta]
pub fn start_import(
    request: ImportRequest,
    on_status: Events<ImportStatus>,
    opened: State<'_, Opened>,
) -> Result<u32, String> {
    let library = library(&opened)?;
    if let Err(error) = &library.importer {
        return Err(error.to_string());
    }
    let request = Request {
        channel: request.channel,
        source: PathBuf::from(request.source),
        youtube_id: request
            .youtube_id
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty()),
    };
    let (job, cancel) = library.start_job();
    thread::spawn(move || {
        if let Ok(importer) = &library.importer {
            importer.run(
                &library.archive,
                &library.workspace,
                &request,
                &cancel,
                |status| {
                    let _ = on_status.send(status.into());
                },
            );
        }
        library.end_job(job);
    });
    Ok(job)
}

/// Stops a running import before it publishes.
#[tauri::command]
#[specta::specta]
pub fn cancel_import(job: u32, opened: State<'_, Opened>) -> Result<(), String> {
    library(&opened)?.cancel_job(job);
    Ok(())
}

/// Opens the representative version of an item in the default player.
#[tauri::command]
#[specta::specta]
pub fn open_item(item: String, opened: State<'_, Opened>) -> Result<(), String> {
    let library = library(&opened)?;
    let id: ItemId =
        serde_json::from_value(item.into()).map_err(|_| "not an item ID".to_string())?;
    let file = {
        let archive = lock(&library.archive);
        let entry = archive
            .catalog()
            .items
            .get(&id)
            .ok_or("the item is not in the Archive")?;
        let version = representative(&entry.record).ok_or("the item has no media")?;
        archive.root().join(&entry.folder).join(version.file_name())
    };
    tauri_plugin_opener::open_path(file, None::<&str>).map_err(|error| error.to_string())
}
