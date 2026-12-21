use std::sync::Arc;

use fermata_core::archive::{ItemId, VersionId, summary};
use fermata_core::import::Cancel;
use fermata_core::index::SummaryRequest;
use serde::Serialize;
use specta::Type;
use tauri::State;

use super::api::ApiProblem;
use super::jobs::{SummaryStage, audio};
use super::summary_model::SummaryModel;
use crate::media::{Library, Opened, blocking, lock, stream};
use crate::music::setlists;
use crate::promotion::{PieceDto, ProgramDto};
use fermata_core::music::On;

fn error(e: impl ToString) -> String {
    e.to_string()
}

/// What `타임라인` shows of an item's talk.
#[derive(Serialize, Type)]
pub struct SummaryView {
    /// The original source holds rows a run can read now.
    pub playable: bool,
    pub stale: bool,
    /// The saved result's overview and topics.
    pub overview: Option<Overview>,
    /// The saved segments by time, else those a run would make now, without text.
    pub segments: Vec<TalkSegment>,
}

#[derive(Serialize, Type)]
pub struct Overview {
    pub sentences: Vec<String>,
    pub topics: Vec<Topic>,
}

#[derive(Serialize, Type)]
pub struct Topic {
    pub label: String,
    /// IDs of [`TalkSegment`]s, in timeline order.
    pub segments: Vec<u32>,
}

/// Talk between songs, on the item's clock.
#[derive(Serialize, Type)]
pub struct TalkSegment {
    /// The saved segment's ID, or the position before generation, from 1.
    pub id: u32,
    pub start: f64,
    pub end: f64,
    /// Null before generation.
    pub heading: Option<String>,
    pub sentences: Vec<SummarySentence>,
}

#[derive(Serialize, Type)]
pub struct SummarySentence {
    pub text: String,
    /// The saved rows, which later edits never change.
    pub rows: Vec<CitedRow>,
    pub seek: Option<CitationSeek>,
}

#[derive(Serialize, Type)]
pub struct CitedRow {
    pub start: f64,
    pub text: String,
}

/// Where a citation plays. `version` is null on the item's bar, in the bar's seconds, else it
/// names a version that plays alone in its own seconds.
#[derive(Serialize, Type)]
pub struct CitationSeek {
    pub version: Option<VersionId>,
    pub start: f64,
}

/// A broken or missing transcript can prevent a new run, but never hides saved evidence.
pub(super) fn view(library: &Library, item: ItemId) -> Result<SummaryView, String> {
    let all = audio(library, item, &Cancel::default());
    let mut sound = all.clone();
    // A citation can use a version the player's initial program never checked.
    sound.retain(|file| {
        let located = stream::locate(&lock(&library.archive), item, file.version);
        located.is_some_and(|(path, _)| stream::seekable(library, file.version, &path))
    });
    let played = setlists::played(library, item, On::Item, None);
    let (saved, windows, found) = {
        let archive = lock(&library.archive);
        let saved = archive.read_summary(item, &sound).map_err(error)?;
        let windows: Vec<(f64, f64)> = played
            .and_then(|played| {
                played.talk_tracks(&archive, &lock(&library.workspace), &library.songs)
            })
            .ok()
            .and_then(|tracks| archive.talk_timeline(item, &all, &tracks).ok().flatten())
            .map(|timeline| {
                (timeline.snapshot.passages.iter())
                    .filter_map(summary::Passage::bounds)
                    .collect()
            })
            .unwrap_or_default();
        let found = (archive.catalog().items.get(&item))
            .map(|entry| (entry.record.clone(), archive.root().join(&entry.folder)));
        (saved, windows, found)
    };
    let program = (found.as_ref())
        .and_then(|(record, folder)| crate::promotion::program(library, record, folder));
    let representative =
        (found.as_ref()).and_then(|(record, _)| record.representative().map(|version| version.id));
    let place = |seek: summary::Seek| match &program {
        Some(program) => match on_bar(program, &seek) {
            Some(start) => CitationSeek {
                version: None,
                start,
            },
            None => CitationSeek {
                version: Some(seek.version),
                start: seek.start,
            },
        },
        None => CitationSeek {
            version: (Some(seek.version) != representative).then_some(seek.version),
            start: seek.start,
        },
    };
    Ok(summary_view(saved, &windows, place))
}

/// Where the bar plays the whole cited stretch of `seek`'s file without a break, so the page
/// keeps its picture, chat and clock.
fn on_bar(program: &ProgramDto, seek: &summary::Seek) -> Option<f64> {
    const SLACK: f64 = 0.05;
    let heard = |piece: &PieceDto| match &piece.sound {
        Some(sound) => (sound.version, sound.at),
        None => (piece.version, piece.at),
    };
    let first = program.pieces.iter().position(|piece| {
        let (version, at) = heard(piece);
        version == seek.version
            && at - SLACK <= seek.start
            && seek.start < at + (piece.end - piece.start)
    })?;
    let (_, at) = heard(&program.pieces[first]);
    let start = program.pieces[first].start + (seek.start - at);
    let end = start + (seek.end - seek.start);
    let mut reached = start;
    for piece in &program.pieces[first..] {
        if reached >= end - SLACK {
            break;
        }
        let (version, at) = heard(piece);
        let offset = at - piece.start;
        if piece.start > reached + SLACK
            || version != seek.version
            || (offset - (seek.start - start)).abs() > SLACK
        {
            return None;
        }
        reached = piece.end;
    }
    (reached >= end - SLACK).then_some(start)
}

fn id(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The saved result where there is one, else the bounds a run would use now.
fn summary_view(
    saved: Option<summary::Reading>,
    windows: &[(f64, f64)],
    place: impl Fn(summary::Seek) -> CitationSeek,
) -> SummaryView {
    let playable = !windows.is_empty();
    let Some(reading) = saved else {
        return SummaryView {
            playable,
            stale: false,
            overview: None,
            segments: (windows.iter().enumerate())
                .map(|(at, &(start, end))| TalkSegment {
                    id: id(at + 1),
                    start,
                    end,
                    heading: None,
                    sentences: Vec::new(),
                })
                .collect(),
        };
    };
    let record = reading.record;
    let mut seeks = reading.seeks.into_iter();
    let segments = (record.segments.into_iter())
        .map(|segment| TalkSegment {
            id: id(segment.id),
            start: segment.start,
            end: segment.end,
            heading: Some(segment.heading),
            sentences: (segment.sentences.into_iter())
                .map(|sentence| SummarySentence {
                    text: sentence.text,
                    rows: (sentence.evidence.rows.into_iter())
                        .map(|row| CitedRow {
                            start: row.start,
                            text: row.text,
                        })
                        .collect(),
                    seek: seeks.next().flatten().map(&place),
                })
                .collect(),
        })
        .collect();
    SummaryView {
        playable,
        stale: reading.stale,
        overview: Some(Overview {
            sentences: record.overview,
            topics: (record.topics.into_iter())
                .map(|topic| Topic {
                    label: topic.label,
                    segments: topic.segments.into_iter().map(id).collect(),
                })
                .collect(),
        }),
        segments,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn item_summary(item: ItemId, opened: State<'_, Opened>) -> Result<SummaryView, String> {
    blocking(opened, move |library| view(&library, item)).await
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
    let played = setlists::played(library, item, On::Item, None)?;
    let archive = lock(&library.archive);
    let tracks = played.talk_tracks(&archive, &lock(&library.workspace), &library.songs)?;
    if archive.read_summary(item, &[]).map_err(error)?.is_some() != regenerate {
        return Err("summary changed".into());
    }
    if archive
        .summary_snapshot(item, &sound, &tracks)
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
        let download = model.download();
        SummaryStage::Model {
            retrying: download.retrying,
            percent: download.percent,
        }
    };
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let jobs = lock(&library.summaries);
        let workspace = lock(&library.workspace);
        let pending = workspace.pending_summaries().map_err(error)?;
        let row = |request: &SummaryRequest, stage: Option<SummaryStage>| {
            let item = request.item;
            let entry = archive.catalog().items.get(&item)?;
            let stage = stage.unwrap_or_else(|| {
                if !workspace.analysis_ready(&entry.record).unwrap_or(false) {
                    SummaryStage::Queued
                } else {
                    waiting.clone()
                }
            });
            Some(SummaryJob {
                item,
                title: entry.record.title.clone(),
                regenerate: request.regenerate,
                stage,
            })
        };
        let mut rows: Vec<_> = pending
            .iter()
            .filter_map(|r| row(r, jobs.stage(r)))
            .collect();
        for (request, stage) in &jobs.ended {
            if !pending.iter().any(|r| r.item == request.item) {
                rows.extend(row(request, Some(stage.clone())));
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

/// The models that can write summaries on this PC, in no Archive.
#[derive(Serialize, Type)]
pub struct SummaryModels {
    models: Vec<SummaryModelDto>,
    /// The person's choice, else the recommended one. Null while the API is chosen.
    selected: Option<String>,
    download: Option<ModelDownload>,
    /// The last connection that answered.
    api: Option<ApiConnection>,
}

#[derive(Serialize, Type)]
pub struct ApiConnection {
    address: String,
    /// A key is saved. The page never sees it.
    keyed: bool,
    /// Something runs through it, so it cannot be deleted.
    used: bool,
    /// Null until a check for summaries.
    model: Option<String>,
    /// Summaries run through it.
    selected: bool,
}

#[derive(Serialize, Type)]
pub struct SummaryModelDto {
    id: String,
    name: String,
    /// The size of the download in bytes.
    // Export a JS number, as every model is far below 2^53 bytes.
    #[specta(type = u32)]
    size: u64,
    /// Video memory in use while it runs on a GPU, in bytes.
    #[specta(type = u32)]
    memory: u64,
    recommended: bool,
}

/// The selected model is on its way.
#[derive(Serialize, Type)]
pub struct ModelDownload {
    retrying: bool,
    /// Null before the transfer and while the file is checked.
    percent: Option<u8>,
}

fn models(model: &SummaryModel) -> SummaryModels {
    let (overview, api) = model.overview();
    let local = api.as_ref().is_none_or(|api| !api.chosen);
    SummaryModels {
        models: (overview.models.iter())
            .map(|entry| SummaryModelDto {
                id: entry.id.into(),
                name: entry.name.into(),
                size: entry.pin.size,
                memory: entry.memory,
                recommended: entry == overview.recommended,
            })
            .collect(),
        selected: local.then(|| overview.wanted.id.into()),
        download: overview.download.map(|download| ModelDownload {
            retrying: download.retrying,
            percent: download.percent,
        }),
        api: api.map(|api| ApiConnection {
            address: api.address,
            keyed: api.keyed,
            used: api.used,
            model: api.model,
            selected: api.chosen,
        }),
    }
}

async fn with_model<T: Send + 'static>(
    model: State<'_, Arc<SummaryModel>>,
    act: impl FnOnce(&SummaryModel) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let model = model.inner().clone();
    tauri::async_runtime::spawn_blocking(move || act(&model))
        .await
        .map_err(error)?
}

#[tauri::command]
#[specta::specta]
pub async fn summary_models(model: State<'_, Arc<SummaryModel>>) -> Result<SummaryModels, String> {
    // The first call lists the PC's devices.
    with_model(model, |model| Ok(models(model))).await
}

/// Uses the model on this PC from now on.
#[tauri::command]
#[specta::specta]
pub async fn choose_summary_model(
    id: String,
    model: State<'_, Arc<SummaryModel>>,
) -> Result<(), String> {
    with_model(model, move |model| model.choose_local(&id).map_err(error)).await
}

/// Runs summaries through the saved connection from now on.
#[tauri::command]
#[specta::specta]
pub async fn choose_summary_api(model: State<'_, Arc<SummaryModel>>) -> Result<(), String> {
    with_model(model, |model| match model.choose_api().map_err(error)? {
        true => Ok(()),
        false => Err("no connection".into()),
    })
    .await
}

#[derive(Serialize, Type)]
pub struct ApiCheck {
    /// Null once the connection is saved and in use.
    problem: Option<ApiProblem>,
    /// The names the service lists, empty where it lists none.
    models: Vec<String>,
}

/// Checks a connection, then saves it and runs summaries through it. A null key means the saved
/// one, which goes only to the server it was entered for.
#[tauri::command]
#[specta::specta]
pub async fn connect_summary_api(
    address: String,
    key: Option<String>,
    name: String,
    model: State<'_, Arc<SummaryModel>>,
) -> Result<ApiCheck, String> {
    with_model(model, move |model| {
        let (models, problem) = (model.connect(&address, key.as_deref(), &name)).map_err(error)?;
        Ok(ApiCheck { problem, models })
    })
    .await
}

/// Stops a check under way, which then changes nothing.
#[tauri::command]
#[specta::specta]
pub async fn stop_summary_api_check(model: State<'_, Arc<SummaryModel>>) -> Result<(), String> {
    with_model(model, |model| {
        model.stop_check();
        Ok(())
    })
    .await
}

/// Deletes the saved address and key, which nothing may be using.
#[tauri::command]
#[specta::specta]
pub async fn forget_summary_api(model: State<'_, Arc<SummaryModel>>) -> Result<(), String> {
    with_model(model, |model| match model.disconnect().map_err(error)? {
        true => Ok(()),
        false => Err("the connection is in use".into()),
    })
    .await
}

#[cfg(test)]
mod tests {
    use fermata_core::archive::VersionId;
    use fermata_core::archive::summary::Seek;

    use super::on_bar;
    use crate::promotion::{PieceDto, ProgramDto, SoundDto, SourceDto};

    fn piece(start: f64, end: f64, version: VersionId, at: f64) -> PieceDto {
        PieceDto {
            start,
            end,
            version,
            at,
            sound: None,
            source: SourceDto::Recording,
            broadcast: start,
        }
    }

    fn program(pieces: Vec<PieceDto>) -> ProgramDto {
        ProgramDto {
            clock_end: 100.,
            length: 100.,
            pieces,
        }
    }

    #[test]
    fn the_bar_holds_a_citation_only_where_it_plays_that_file_without_a_break() {
        let id = |n: u8| format!("00000000-0000-4000-8000-00000000000{n}").parse::<VersionId>();
        let (a, b) = (id(1).unwrap(), id(2).unwrap());
        let seek = |version, start: f64, end: f64| Seek {
            version,
            start,
            end,
        };
        // A recording that starts 12 seconds into the broadcast, cut once at a reconnect.
        let bar = program(vec![piece(12., 40., a, 0.), piece(40., 60., a, 28.)]);
        assert_eq!(on_bar(&bar, &seek(a, 20., 35.)), Some(32.));
        // A file that skips ahead at the cut is not one stretch on the bar.
        let skipped = program(vec![piece(12., 40., a, 0.), piece(40., 60., a, 30.)]);
        assert_eq!(on_bar(&skipped, &seek(a, 20., 35.)), None);
        // Another version takes over before the range ends, or nothing plays.
        let mixed = program(vec![piece(12., 40., a, 0.), piece(40., 60., b, 0.)]);
        assert_eq!(on_bar(&mixed, &seek(a, 20., 35.)), None);
        let gap = program(vec![piece(12., 30., a, 0.), piece(35., 60., a, 23.)]);
        assert_eq!(on_bar(&gap, &seek(a, 10., 20.)), None);
        assert_eq!(on_bar(&bar, &seek(b, 0., 5.)), None);
        // A silence excerpt heard under another version's picture.
        let mut over = piece(12., 20., a, 0.);
        over.sound = Some(SoundDto { version: b, at: 3. });
        assert_eq!(on_bar(&program(vec![over]), &seek(b, 4., 6.)), Some(13.));
    }
}
