//! Saves of YouTube items and their chat replays, each on its own thread, with their states sent
//! to every subscriber.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fermata_core::archive::ItemId;
use fermata_core::import::Cancel;
use fermata_core::youtube::chat;
use fermata_core::youtube::download::{DownloadError, Failure, Job, Part, Quality, Status};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel as Events;

use crate::media::{Opened, lock};
use crate::tools::YtDlp;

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
    /// The new version joined the item, and its chat replay comes next.
    MediaSaved,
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
    /// The video has no chat replay now.
    NoChatReplay,
    /// YouTube refused a chat replay token. A retry starts over.
    ChatRejected,
    ChatLimited,
    ChatNetwork,
    /// YouTube's chat replay no longer offers what Fermata reads, such as the full view.
    ChatChanged,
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
            Status::MediaSaved => Self::MediaSaved,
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
        DownloadError::Chat { failure, .. } => match failure {
            chat::Failure::NoReplay => DownloadFailureDto::NoChatReplay,
            chat::Failure::Rejected => DownloadFailureDto::ChatRejected,
            chat::Failure::Limited => DownloadFailureDto::ChatLimited,
            chat::Failure::Network => DownloadFailureDto::ChatNetwork,
            chat::Failure::Changed => DownloadFailureDto::ChatChanged,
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
#[derive(Default)]
pub struct Downloads {
    /// The cancel and last state of each running save.
    active: Mutex<HashMap<ItemId, (Cancel, DownloadStatusDto)>>,
    listeners: Mutex<Vec<Events<DownloadEventDto>>>,
}

impl Downloads {
    fn emit(&self, item: ItemId, status: DownloadStatusDto) {
        let event = DownloadEventDto { item, status };
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Records the last state of a running save, or forgets the save when it ended, and sends
    /// the state to every subscriber.
    fn report(&self, item: ItemId, status: &Status) {
        let ended = ended(status);
        let status = DownloadStatusDto::from(status);
        {
            let mut active = lock(&self.active);
            if ended {
                active.remove(&item);
            } else if let Some((_, last)) = active.get_mut(&item) {
                *last = status.clone();
            }
        }
        self.emit(item, status);
    }
}

fn ended(status: &Status) -> bool {
    matches!(
        status,
        Status::Done(_) | Status::Cancelled | Status::Failed(_)
    )
}

fn outdated(status: &Status) -> bool {
    matches!(
        status,
        Status::Failed(DownloadError::YtDlp {
            failure: Failure::Outdated,
            ..
        })
    )
}

/// Starts saving an item, then its chat replay when it has one. Its states arrive on every
/// subscriber, ending with `done`, `cancelled`, or `failed`. A save that fails as outdated after
/// a newer yt-dlp arrives tries once more with it before it reports.
#[tauri::command]
#[specta::specta]
pub fn save_item(
    item: ItemId,
    quality: QualityDto,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    yt_dlp: State<'_, Arc<YtDlp>>,
) -> Result<(), String> {
    start(item, Some(quality.into()), &opened, &downloads, &yt_dlp)
}

/// Starts saving an item's full chat replay beside its earlier chat files, with the same states
/// as [`save_item`].
#[tauri::command]
#[specta::specta]
pub fn save_chat(
    item: ItemId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    yt_dlp: State<'_, Arc<YtDlp>>,
) -> Result<(), String> {
    start(item, None, &opened, &downloads, &yt_dlp)
}

/// Saves media at `quality` then its chat, or only the chat when `quality` is `None`.
fn start(
    item: ItemId,
    quality: Option<Quality>,
    opened: &State<'_, Opened>,
    downloads: &State<'_, Arc<Downloads>>,
    yt_dlp: &State<'_, Arc<YtDlp>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let downloads = downloads.inner().clone();
    let downloader = library.downloader.clone();
    let cancel = Cancel::default();
    {
        let mut active = lock(&downloads.active);
        // The running save keeps reporting to every subscriber.
        if active.contains_key(&item) {
            return Ok(());
        }
        active.insert(item, (cancel.clone(), DownloadStatusDto::Preparing));
    }
    let running = library.clone();
    let tool = yt_dlp.inner().clone();
    library.jobs.spawn(cancel.clone(), move || {
        let started = Instant::now();
        // The job reports how the save ended, which may follow a second attempt.
        let save = |job: Job| {
            downloader.run(
                &running.archive,
                &running.workspace,
                item,
                job,
                &cancel,
                |status| {
                    if !ended(status) {
                        downloads.report(item, status);
                    }
                },
            )
        };
        let media = |yt_dlp: &Path, quality| Job::Media {
            yt_dlp: yt_dlp.to_owned(),
            quality,
        };
        let status = match quality {
            None => save(Job::Chat),
            Some(quality) => match tool.resolve() {
                None => Status::Failed(DownloadError::MissingTool("yt-dlp")),
                Some(used) => match save(media(&used.path, quality)) {
                    status if !outdated(&status) => status,
                    status => match tool.after_outdated(&used, started, &cancel) {
                        _ if cancel.is_cancelled() => Status::Cancelled,
                        Some(newer) => save(media(&newer.path, quality)),
                        None => status,
                    },
                },
            },
        };
        downloads.report(item, &status);
    });
    Ok(())
}

/// Stops a running save and removes its unpublished files. A version that was already saved
/// stays when its chat replay is cancelled.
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
