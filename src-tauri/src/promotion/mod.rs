//! What the screens show of live items' promotion and of the trash, and what they ask of it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fermata_core::MediaKind;
use fermata_core::archive::{self, Item, ItemId, Origin, VersionId};
use fermata_core::import::{MediaTool, StreamKind};
use fermata_core::index::Workspace;
use fermata_core::promotion::{
    self, Check, Method, Outcome, Progress, SettleReason, Stage, Verdict, Watch,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::background::Background;
use crate::diagnostics;
use crate::media::{Library, Media, Opened, lock};
use crate::youtube::download::Downloads;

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

/// What a comparison found.
#[derive(Clone, Copy, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonVerdictDto {
    /// The later version holds everything the compared versions did.
    Equivalent,
    Defects,
    /// It could not tell, so both stay whole.
    Uncertain,
}

impl From<Verdict> for ComparisonVerdictDto {
    fn from(verdict: Verdict) -> Self {
        match verdict {
            Verdict::Equivalent => Self::Equivalent,
            Verdict::Defects => Self::Defects,
            Verdict::Uncertain => Self::Uncertain,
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

/// Broadcast seconds.
#[derive(Clone, Copy, Debug, Serialize, Type)]
pub struct RangeDto {
    start: f64,
    end: f64,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VersionDto {
    id: VersionId,
    origin: OriginDto,
    representative: bool,
    /// Where it falls on the broadcast clock. Empty until something measured it.
    ranges: Vec<RangeDto>,
    /// Read from the file only for one item's promotion. `None` in lists, and when the file
    /// cannot be read.
    media: Option<VersionMediaDto>,
}

/// What a version's file holds.
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VersionMediaDto {
    kind: Media,
    /// The shorter side of the video in pixels. `None` for audio, or when the file does not say.
    quality: Option<u32>,
    /// Seconds.
    length: Option<f64>,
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

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DefectDto {
    /// `missing_start`, `missing_end`, `cut`, `reorder`, `silence`, or `mismatch`.
    kind: String,
    start: f64,
    end: f64,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckDto {
    candidate: VersionId,
    against: VersionId,
    stage: Stage,
    method: Method,
    verdict: ComparisonVerdictDto,
    /// The kinds of the reasons the verdict is not equivalent, such as `low_match`.
    reasons: Vec<String>,
    defects: Vec<DefectDto>,
    match_rate: Option<f64>,
    #[specta(type = u32)]
    elapsed_ms: u64,
    /// `covered`, `excerpted`, or `kept_both`. `None` while it is applied.
    outcome: Option<String>,
    /// What kept both whole although the verdict allowed a reduction.
    why: Option<String>,
    at: String,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SettledDto {
    reason: SettleReason,
    at: String,
}

/// One live item's promotion and its versions.
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromotionDto {
    item: ItemId,
    title: String,
    /// The broadcast's end, RFC 3339.
    ended: String,
    /// The next read of the watch page.
    next_probe: Option<String>,
    /// What the watch page said last.
    seen: Option<Watch>,
    /// The later version the next promotion job saves.
    saving: Option<Stage>,
    /// Save failures of the post-live replay and of the VOD.
    failures: [u32; 2],
    checks: Vec<CheckDto>,
    /// A check's outcome is being applied.
    applying: bool,
    settled: Option<SettledDto>,
    /// A check could not tell, so both versions stay whole until the person decides.
    uncertain: bool,
    versions: Vec<VersionDto>,
    trash: Vec<TrashedDto>,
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

fn name(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| match value {
            serde_json::Value::String(name) => Some(name),
            serde_json::Value::Object(map) => map.get("kind")?.as_str().map(str::to_owned),
            _ => None,
        })
        .unwrap_or_default()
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

fn check(check: &Check) -> CheckDto {
    let why = match &check.outcome {
        Some(Outcome::KeptBoth { why, .. }) => why.clone(),
        _ => None,
    };
    CheckDto {
        candidate: check.candidate,
        against: check.against,
        stage: check.stage,
        method: check.method,
        verdict: check.verdict.into(),
        reasons: check.reasons.iter().map(name).collect(),
        defects: (check.defects.iter())
            .map(|defect| DefectDto {
                kind: name(defect.kind),
                start: defect.start,
                end: defect.end,
            })
            .collect(),
        match_rate: check.match_rate,
        elapsed_ms: check.elapsed_ms,
        outcome: check.outcome.as_ref().map(name),
        why,
        at: check.at.to_string(),
    }
}

fn promotion(progress: &Progress, record: Option<&Item>) -> PromotionDto {
    let representative = record
        .and_then(Item::representative)
        .map(|version| version.id);
    let versions = record.map_or_else(Vec::new, |record| {
        (record.versions().iter())
            .map(|version| VersionDto {
                id: version.id,
                origin: version.origin.into(),
                representative: Some(version.id) == representative,
                ranges: (version.map.iter())
                    .map(|span| RangeDto {
                        start: span.broadcast,
                        end: span.broadcast + span.length,
                    })
                    .collect(),
                media: None,
            })
            .collect()
    });
    PromotionDto {
        item: progress.item,
        title: record
            .map(|record| record.title.clone())
            .unwrap_or_default(),
        ended: progress.ended.to_string(),
        next_probe: progress.probe.map(|at| at.to_string()),
        seen: progress.seen.map(|seen| seen.watch),
        saving: progress.save,
        failures: [progress.failures.post_live, progress.failures.vod],
        checks: progress.checks.iter().map(check).collect(),
        applying: progress.pending.is_some(),
        settled: progress.settled.map(|settled| SettledDto {
            reason: settled.reason,
            at: settled.at.to_string(),
        }),
        uncertain: progress
            .checks
            .iter()
            .any(|check| check.verdict == Verdict::Uncertain),
        versions,
        trash: record.map_or_else(Vec::new, |record| {
            record.trash().iter().map(trashed).collect()
        }),
    }
}

fn read(library: &Library, progress: &[Progress]) -> Vec<PromotionDto> {
    let archive = lock(&library.archive);
    (progress.iter())
        .map(|progress| {
            let record = archive
                .catalog()
                .items
                .get(&progress.item)
                .map(|entry| &entry.record);
            promotion(progress, record)
        })
        .collect()
}

async fn blocking<T: Send + 'static>(
    opened: State<'_, Opened>,
    work: impl FnOnce(Arc<Library>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || work(library))
        .await
        .map_err(|error| error.to_string())?
}

/// Every live item's promotion, settled or not, newest broadcast first.
#[tauri::command]
#[specta::specta]
pub async fn list_promotions(opened: State<'_, Opened>) -> Result<Vec<PromotionDto>, String> {
    blocking(opened, |library| {
        let mut promotions =
            (lock(&library.workspace).promotions()).map_err(|error| error.to_string())?;
        promotions.sort_by_key(|progress| std::cmp::Reverse(progress.ended));
        Ok(read(&library, &promotions))
    })
    .await
}

/// One live item's promotion. `None` for an item that never had one.
#[tauri::command]
#[specta::specta]
pub async fn promotion_state(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<Option<PromotionDto>, String> {
    blocking(opened, move |library| {
        let progress =
            (lock(&library.workspace).promotion(item)).map_err(|error| error.to_string())?;
        let Some(progress) = progress else {
            return Ok(None);
        };
        let mut promotion = read(&library, &[progress]).remove(0);
        if let Ok(importer) = &library.importer {
            // ffprobe runs after the Archive lock is released.
            let files = files(&library, item);
            for version in &mut promotion.versions {
                version.media = (files.iter())
                    .find(|(id, _)| *id == version.id)
                    .and_then(|(_, file)| probe(importer.tool(), file));
            }
        }
        Ok(Some(promotion))
    })
    .await
}

/// The file of each version of `item`.
fn files(library: &Library, item: ItemId) -> Vec<(VersionId, PathBuf)> {
    let archive = lock(&library.archive);
    let Some(entry) = archive.catalog().items.get(&item) else {
        return Vec::new();
    };
    let folder = archive.root().join(&entry.folder);
    (entry.record.versions().iter())
        .map(|version| (version.id, folder.join(version.file_name())))
        .collect()
}

fn probe(tool: &MediaTool, file: &Path) -> Option<VersionMediaDto> {
    let probe = tool.probe(file).ok()?;
    Some(VersionMediaDto {
        kind: match probe.kind {
            MediaKind::Video => Media::Video,
            MediaKind::Audio => Media::Audio,
        },
        quality: (probe.streams.iter())
            .filter(|stream| stream.kind == StreamKind::Video)
            .filter_map(|stream| Some(stream.width?.min(stream.height?)))
            .max(),
        length: probe.duration.map(|length| length.as_secs_f64()),
    })
}

/// Settles a live item now and stops watching for later versions. Nothing more is saved or
/// compared, though a comparison already decided finishes its plan.
#[tauri::command]
#[specta::specta]
pub async fn settle_item(
    item: ItemId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
) -> Result<(), String> {
    let (downloads, background) = (downloads.inner().clone(), background.inner().clone());
    blocking(opened, move |library| {
        let job = settle(&mut lock(&library.workspace), item)?;
        diagnostics::queued(&job);
        downloads.stop_promotion(item);
        background.wake();
        Ok(())
    })
    .await
}

fn settle(workspace: &mut Workspace, item: ItemId) -> Result<fermata_core::queue::Job, String> {
    promotion::settle_now(workspace, item, jiff::Timestamp::now())
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "the item has no promotion to settle".to_owned())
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

/// Lists a discarded version under its item again.
#[tauri::command]
#[specta::specta]
pub async fn restore_version(
    item: ItemId,
    version: VersionId,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    blocking(opened, move |library| {
        let mut archive = lock(&library.archive);
        let _: archive::Saved = archive
            .restore(item, version, &mut lock(&library.workspace))
            .map_err(|error| error.to_string())?;
        Ok(())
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
