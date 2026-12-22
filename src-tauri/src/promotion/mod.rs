//! What the screens show of live items' versions and of the trash, and what they ask of it.

mod timeline;

use std::path::Path;
use std::sync::Arc;

use fermata_core::archive::{self, Clock, Item, ItemId, Origin, Version, VersionId};
use fermata_core::deletion;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::background::Background;
use crate::media::{Library, Opened, blocking, lock};
use crate::youtube::download::Downloads;
use timeline::{BarDto, Versions};
pub use timeline::{PieceDto, ProgramDto};
#[cfg(test)]
pub use timeline::{SoundDto, SourceDto};

/// How a version was made, as the Archive names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum OriginDto {
    Recording,
    PostLive,
    Vod,
    Excerpt,
    Download,
    Import,
}

impl From<Origin> for OriginDto {
    fn from(origin: Origin) -> Self {
        match origin {
            Origin::Recording => Self::Recording,
            Origin::PostLive => Self::PostLive,
            Origin::Vod => Self::Vod,
            Origin::Excerpt => Self::Excerpt,
            Origin::Download => Self::Download,
            Origin::Import => Self::Import,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TrashReasonDto {
    Covered,
    Excerpted,
    Requested,
}

impl From<archive::Reason> for TrashReasonDto {
    fn from(reason: archive::Reason) -> Self {
        match reason {
            archive::Reason::Covered => Self::Covered,
            archive::Reason::Excerpted => Self::Excerpted,
            archive::Reason::Requested => Self::Requested,
        }
    }
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TrashedDto {
    version: VersionId,
    origin: OriginDto,
    reason: TrashReasonDto,
    /// RFC 3339.
    at: String,
    /// When Fermata deletes it, RFC 3339.
    expires: Option<String>,
}

/// A discarded version's file, or another entry of the Archive's `trash/`.
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TrashEntryDto {
    /// Relative to the Archive root.
    path: String,
    #[specta(type = f64)]
    size: u64,
    item: Option<ItemId>,
    /// The item's title, when the Archive still lists the item.
    title: Option<String>,
    version: Option<TrashedDto>,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TrashDto {
    #[specta(type = f64)]
    size: u64,
    entries: Vec<TrashEntryDto>,
}

fn trashed(trashed: &archive::Trashed) -> TrashedDto {
    TrashedDto {
        version: trashed.version.id,
        origin: trashed.version.origin.into(),
        reason: trashed.reason.into(),
        at: trashed.at.to_string(),
        expires: (trashed.at.checked_add(archive::TRASH_KEPT).ok()).map(|at| at.to_string()),
    }
}

/// One live item's bar of broadcast time.
#[derive(Clone, Debug, Serialize, Type)]
pub struct TimelineDto {
    item: ItemId,
    bar: BarDto,
}

/// The bar of each live item whose versions come from more than one source.
#[tauri::command]
#[specta::specta]
pub async fn live_timelines(opened: State<'_, Opened>) -> Result<Vec<TimelineDto>, String> {
    blocking(opened, |library| {
        let promotions =
            (lock(&library.workspace).promotions()).map_err(|error| error.to_string())?;
        let items: Vec<_> = {
            let archive = lock(&library.archive);
            (promotions.into_iter())
                .filter_map(|progress| {
                    let entry = archive.catalog().items.get(&progress.item)?;
                    let folder = archive.root().join(&entry.folder);
                    Some((progress, entry.record.clone(), folder))
                })
                .collect()
        };
        // ffprobe runs after the Archive lock is released.
        Ok((items.iter())
            .filter_map(|(progress, record, folder)| {
                let versions = Versions {
                    listed: record.versions(),
                    representative: record.representative().map(|version| version.id),
                    trash: record.trash(),
                };
                let pending = progress.pending.as_ref();
                let bar = timeline::bar(&versions, &progress.checks, pending, |version| {
                    length(&library, folder, version)
                })?;
                Some(TimelineDto {
                    item: progress.item,
                    bar,
                })
            })
            .collect())
    })
    .await
}

/// What the player plays of an item's clock across its versions, or `None` while the
/// representative's own time is the clock. An item that never was live plays only where its
/// clock places versions by measure, and nothing after the clock's end. `folder` holds the
/// item's files.
pub(crate) fn program(library: &Library, record: &Item, folder: &Path) -> Option<ProgramDto> {
    let representative = record.representative()?;
    if !matches!(record.clock_map(representative), Clock::Mapped(_)) {
        return None;
    }
    let mut listed: Vec<Version> = if record.live.is_some() {
        record.versions().to_vec()
    } else {
        (record.versions().iter())
            .filter_map(|version| {
                let mut measured = version.clone();
                measured.map.retain(|span| !span.estimated);
                (!measured.map.is_empty()).then_some(measured)
            })
            .collect()
    };
    // An import can stand in for a missing file, which would play first.
    let is_missing =
        |version: &Version| matches!(folder.join(version.file_name()).try_exists(), Ok(false));
    if !is_missing(representative) {
        listed.retain(|version| !is_missing(version));
        if listed.is_empty() {
            return None;
        }
    }
    // A Workspace that cannot be read plays as one without comparisons.
    let progress = lock(&library.workspace)
        .promotion(record.id())
        .ok()
        .flatten();
    let (checks, pending) = progress.map_or_else(Default::default, |p| (p.checks, p.pending));
    let versions = Versions {
        listed: &listed,
        representative: Some(representative.id),
        trash: record.trash(),
    };
    Some(timeline::program(
        &versions,
        &checks,
        pending.as_ref(),
        |version| length(library, folder, version),
    ))
}

/// Seconds of a version's file, read once per run.
pub(crate) fn length(library: &Library, folder: &Path, version: &Version) -> Option<f64> {
    if let Some(&seconds) = lock(&library.lengths).get(&version.id) {
        return Some(seconds);
    }
    let tool = library.importer.as_ref().ok()?.tool();
    let seconds = tool
        .probe(&folder.join(version.file_name()))
        .ok()?
        .duration?;
    let seconds = seconds.as_secs_f64();
    lock(&library.lengths).insert(version.id, seconds);
    Some(seconds)
}

/// The Archive's trash: discarded versions, which Fermata deletes 7 days after their discard,
/// and other entries of `trash/`, which only the person deletes.
#[tauri::command]
#[specta::specta]
pub async fn list_trash(opened: State<'_, Opened>) -> Result<TrashDto, String> {
    blocking(opened, |library| {
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        Ok(TrashDto {
            size: catalog.trash_size(),
            entries: (catalog.trash.iter())
                .map(|entry| TrashEntryDto {
                    path: entry.path.clone(),
                    size: entry.size,
                    item: entry.origin.as_ref().map(|origin| origin.item),
                    title: (entry.origin.as_ref())
                        .and_then(|origin| catalog.items.get(&origin.item))
                        .map(|item| item.record.title.clone()),
                    version: entry.origin.as_ref().map(|origin| trashed(&origin.trashed)),
                })
                .collect(),
        })
    })
    .await
}

/// An item whose media went to the trash.
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeletedDto {
    item: ItemId,
    /// Restoring it brings back every version that went with it.
    version: VersionId,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeletionDto {
    deleted: Vec<DeletedDto>,
    /// Why the first of the others was left as it is.
    problem: Option<String>,
}

/// Moves the media of each item to the trash. An item that cannot be deleted now leaves the others
/// deleted.
#[tauri::command]
#[specta::specta]
pub async fn delete_media(
    items: Vec<ItemId>,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
) -> Result<DeletionDto, String> {
    let (downloads, background) = (downloads.inner().clone(), background.inner().clone());
    blocking(opened, move |library| {
        let mut deletion = DeletionDto {
            deleted: Vec::new(),
            problem: None,
        };
        for item in items {
            let result = {
                let mut archive = lock(&library.archive);
                let mut workspace = lock(&library.workspace);
                deletion::delete(&mut archive, &mut workspace, item, Timestamp::now())
            };
            match result {
                Ok(version) => {
                    downloads.promotion_changed(&library, item);
                    deletion.deleted.push(DeletedDto { item, version });
                }
                Err(error) => {
                    deletion.problem.get_or_insert(error.to_string());
                }
            }
        }
        // A promotion that waited settles.
        background.wake();
        Ok(deletion)
    })
    .await
}

/// Lists a discarded version under its item again, with those that the person deleted with it.
#[tauri::command]
#[specta::specta]
pub async fn restore_version(
    item: ItemId,
    version: VersionId,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    blocking(opened, move |library| {
        let mut archive = lock(&library.archive);
        deletion::restore(&mut archive, &mut lock(&library.workspace), item, version)
            .map_err(|error| error.to_string())
    })
    .await
}

/// Deletes the trash entries at `paths` now, as the person asks.
#[tauri::command]
#[specta::specta]
pub async fn delete_trash(paths: Vec<String>, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let mut archive = lock(&library.archive);
        let _: archive::Saved = archive
            .delete_trash(&paths, &mut lock(&library.workspace))
            .map_err(|error| error.to_string())?;
        Ok(())
    })
    .await
}
