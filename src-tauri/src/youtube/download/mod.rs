//! Saves of YouTube items, each on its own thread, with their states sent to every subscriber.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;

use fermata_core::archive::ItemId;
use fermata_core::import::Cancel;
use fermata_core::youtube::download::{DownloadError, Downloader, Failure, Part, Quality, Status};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel as Events;

use crate::media::{Opened, lock, tools_folder};

#[derive(Clone, Copy, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QualityDto {
    Best,
    /// The shorter side of the video is at most `height` pixels.
    Height {
        height: u32,
    },
    Audio,
}

impl From<QualityDto> for Quality {
    fn from(quality: QualityDto) -> Self {
        match quality {
            QualityDto::Best => Self::Best,
            QualityDto::Height { height } => Self::Height(height),
            QualityDto::Audio => Self::Audio,
        }
    }
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEventDto {
    item: ItemId,
    status: DownloadStatusDto,
}

#[derive(Clone, Serialize, Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DownloadStatusDto {
    Preparing,
    Downloading {
        part: PartDto,
        // Export a non-null JS number. Keep the actual byte count as u64 for large media.
        #[specta(type = u32)]
        received: u64,
        #[specta(type = Option<u32>)]
        size: Option<u64>,
    },
    Processing,
    Publishing,
    Done,
    Cancelled,
    Failed {
        reason: DownloadFailureDto,
        detail: String,
    },
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PartDto {
    Video,
    Audio,
    Captions,
    Chat,
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DownloadFailureDto {
    MissingTool,
    NotYoutube,
    AlreadySaving,
    NotReady,
    Limited,
    SignInRequired,
    Unavailable,
    FormatUnavailable,
    Outdated,
    MergeFailed,
    Transient,
    NoMedia,
    Storage,
}

impl From<&Status> for DownloadStatusDto {
    fn from(status: &Status) -> Self {
        match status {
            Status::Preparing => Self::Preparing,
            Status::Downloading {
                part,
                received,
                size,
            } => Self::Downloading {
                part: match part {
                    Part::Video => PartDto::Video,
                    Part::Audio => PartDto::Audio,
                    Part::Captions => PartDto::Captions,
                    Part::Chat => PartDto::Chat,
                },
                received: *received,
                size: *size,
            },
            Status::Processing => Self::Processing,
            Status::Publishing => Self::Publishing,
            Status::Done(_) => Self::Done,
            Status::Cancelled => Self::Cancelled,
            Status::Failed(error) => failed(error),
        }
    }
}

fn failed(error: &DownloadError) -> DownloadStatusDto {
    let reason = match error {
        DownloadError::MissingTool(_) => DownloadFailureDto::MissingTool,
        DownloadError::NotYoutube(_) => DownloadFailureDto::NotYoutube,
        DownloadError::AlreadySaving(_) => DownloadFailureDto::AlreadySaving,
        DownloadError::YtDlp { failure, .. } => match failure {
            Failure::NotReady => DownloadFailureDto::NotReady,
            Failure::Limited => DownloadFailureDto::Limited,
            Failure::SignInRequired => DownloadFailureDto::SignInRequired,
            Failure::Unavailable => DownloadFailureDto::Unavailable,
            Failure::FormatUnavailable => DownloadFailureDto::FormatUnavailable,
            Failure::Outdated => DownloadFailureDto::Outdated,
            Failure::MergeFailed => DownloadFailureDto::MergeFailed,
            Failure::Transient => DownloadFailureDto::Transient,
        },
        DownloadError::NoMedia => DownloadFailureDto::NoMedia,
        DownloadError::Io { .. } | DownloadError::Archive(_) => DownloadFailureDto::Storage,
    };
    DownloadStatusDto::Failed {
        reason,
        detail: error.to_string(),
    }
}

/// Running saves and the windows that follow them.
pub struct Downloads {
    /// Without its programs, every save fails with this state.
    downloader: Result<Arc<Downloader>, DownloadStatusDto>,
    /// The cancel and last state of each running save.
    active: Mutex<HashMap<ItemId, (Cancel, DownloadStatusDto)>>,
    listeners: Mutex<Vec<Events<DownloadEventDto>>>,
}

impl Default for Downloads {
    fn default() -> Self {
        Self {
            downloader: Downloader::in_folder(&tools_folder())
                .map(Arc::new)
                .map_err(|error| failed(&error)),
            active: Mutex::default(),
            listeners: Mutex::default(),
        }
    }
}

impl Downloads {
    fn emit(&self, item: ItemId, status: DownloadStatusDto) {
        let event = DownloadEventDto { item, status };
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }
}

/// Starts saving an item. Its states arrive on every subscriber, ending with `done`,
/// `cancelled`, or `failed`.
#[tauri::command]
#[specta::specta]
pub fn save_item(
    item: ItemId,
    quality: QualityDto,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let downloads = downloads.inner().clone();
    let downloader = match &downloads.downloader {
        Ok(downloader) => downloader.clone(),
        Err(status) => {
            downloads.emit(item, status.clone());
            return Ok(());
        }
    };
    let cancel = Cancel::default();
    {
        let mut active = lock(&downloads.active);
        // The running save keeps reporting to every subscriber.
        if active.contains_key(&item) {
            return Ok(());
        }
        active.insert(item, (cancel.clone(), DownloadStatusDto::Preparing));
    }
    thread::spawn(move || {
        downloader.run(
            &library.archive,
            &library.workspace,
            item,
            quality.into(),
            &cancel,
            |status| {
                let status = DownloadStatusDto::from(status);
                let ended = matches!(
                    status,
                    DownloadStatusDto::Done
                        | DownloadStatusDto::Cancelled
                        | DownloadStatusDto::Failed { .. }
                );
                {
                    let mut active = lock(&downloads.active);
                    if ended {
                        active.remove(&item);
                    } else if let Some((_, last)) = active.get_mut(&item) {
                        *last = status.clone();
                    }
                }
                downloads.emit(item, status);
            },
        );
    });
    Ok(())
}

/// Stops a running save. Its files are removed and the item stays as it was.
#[tauri::command]
#[specta::specta]
pub fn cancel_save(item: ItemId, downloads: State<'_, Arc<Downloads>>) -> Result<(), String> {
    if let Some((cancel, _)) = lock(&downloads.active).get(&item) {
        cancel.cancel();
    }
    Ok(())
}

/// The last state of every running save.
#[tauri::command]
#[specta::specta]
pub fn running_saves(
    downloads: State<'_, Arc<Downloads>>,
) -> Result<Vec<DownloadEventDto>, String> {
    Ok(lock(&downloads.active)
        .iter()
        .map(|(item, (_, status))| DownloadEventDto {
            item: *item,
            status: status.clone(),
        })
        .collect())
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_download_events(
    on_event: Events<DownloadEventDto>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<(), String> {
    lock(&downloads.listeners).push(on_event);
    Ok(())
}
