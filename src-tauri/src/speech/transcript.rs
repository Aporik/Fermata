//! The watch panel's `스크립트` tab: the shown transcript source on the clock the player plays,
//! and the person's edits of Fermata's transcript. Reads without the model.

use std::path::{Path, PathBuf};

use fermata_core::archive::{self, Archive, Attachment, ItemId, Transcript, VersionId};
use fermata_core::music::On;
use fermata_core::transcripts::captions;
use fermata_core::transcripts::original::{self, CaptionCue, Track};
use fermata_core::transcripts::view::{self, TranscriptEdit, TranscriptEditError, TranscriptView};
use jiff::Timestamp;
use tauri::State;

use crate::media::{Library, Opened, blocking, lock};
use crate::music::setlists::{Played, played};

/// Edits name the revision they were made on. A stale one, or a row a rerun replaced, fails with
/// this message, and the tab reloads.
const CHANGED: &str = "changed";

fn error(e: impl ToString) -> String {
    e.to_string()
}

/// The item's records, and its folder for caption files.
fn records(library: &Library, item: ItemId) -> Result<(Transcript, PathBuf), String> {
    records_in(&lock(&library.archive), item)
}

fn records_in(archive: &Archive, item: ItemId) -> Result<(Transcript, PathBuf), String> {
    let entry = (archive.catalog().items.get(&item)).ok_or("the item is not in the Archive")?;
    let folder = archive.root().join(&entry.folder);
    Ok((archive.read_transcript(item).map_err(error)?, folder))
}

/// Reads the shown caption file outside the Archive's lock. A file that cannot be read shows no
/// rows.
fn view_of(
    (transcript, folder): &(Transcript, PathBuf),
    played: &Played,
    pick: Option<&str>,
) -> TranscriptView {
    let record = &played.record;
    let bar = played.placing();
    let sources = view::sources(record, transcript, bar.on);
    let shown = view::shown(&sources, transcript, pick).cloned();
    let lines = (shown.as_ref())
        .and_then(|source| view::attachment(record, source))
        .and_then(|attachment| {
            let bytes = std::fs::read(folder.join(&attachment.file)).ok()?;
            captions::read(record, attachment, &bytes)
        })
        .unwrap_or_default();
    view::view(record, transcript, sources, shown, lines, &bar)
}

fn edit(
    library: &Library,
    item: ItemId,
    revision: u32,
    change: TranscriptEdit,
    on: On,
    length: Option<f64>,
    pick: Option<&str>,
) -> Result<TranscriptView, String> {
    let played = played(library, item, on, length)?;
    let records = {
        let mut archive = lock(&library.archive);
        let (mut transcript, folder) = records_in(&archive, item)?;
        if view::revision(&transcript) != revision {
            return Err(CHANGED.into());
        }
        let record = &played.record;
        let bar = played.placing();
        let sources = view::sources(record, &transcript, bar.on);
        let mut draft =
            view::apply(record, &transcript, &sources, change, &bar).map_err(|e| match e {
                TranscriptEditError::Changed => CHANGED.to_owned(),
                other => other.to_string(),
            })?;
        let _: archive::Saved = archive
            .save_transcript_edits(&mut draft, Timestamp::now(), &mut lock(&library.workspace))
            .map_err(|e| match e {
                archive::Error::Changed(_) => CHANGED.to_owned(),
                other => other.to_string(),
            })?;
        transcript.edits = Some(draft);
        (transcript, folder)
    };
    Ok(view_of(&records, &played, pick))
}

/// The item's transcript sources and the rows of the shown one, on the clock `on` plays.
/// `length` is an embed's length, for `on` remote. `shown` names a source to show in place of
/// the saved choice, which online Watch picks without saving.
#[tauri::command]
#[specta::specta]
pub async fn item_transcript(
    item: ItemId,
    on: On,
    length: Option<f64>,
    shown: Option<String>,
    opened: State<'_, Opened>,
) -> Result<TranscriptView, String> {
    blocking(opened, move |library| {
        let played = played(&library, item, on, length)?;
        let records = records(&library, item)?;
        Ok(view_of(&records, &played, shown.as_deref()))
    })
    .await
}

/// The original captions on the playing bar, or on the own seconds of the version `alone`.
pub(crate) fn caption_track(
    library: &Library,
    item: ItemId,
    on: On,
    length: Option<f64>,
    alone: Option<VersionId>,
) -> Result<Track, String> {
    let played = played(library, item, on, length)?;
    track_of(library, &played, alone, |file| std::fs::read(file).ok())
}

/// [`caption_track`] of what `played` holds. `read` gives the bytes of `info.json` and of the
/// caption files.
pub(crate) fn track_of(
    library: &Library,
    played: &Played,
    alone: Option<VersionId>,
    read: impl Fn(&Path) -> Option<Vec<u8>>,
) -> Result<Track, String> {
    let (transcript, folder) = records(library, played.record.id())?;
    let mut bar = played.placing();
    if let Some(id) = alone {
        let version = played
            .record
            .versions()
            .iter()
            .find(|v| v.id == id)
            .ok_or("unknown version")?;
        bar = fermata_core::music::tracks::Bar::alone(
            id,
            crate::promotion::length(library, &folder, version).unwrap_or(f64::INFINITY),
        );
    }
    let read = |a: &Attachment| read(&folder.join(&a.file));
    Ok(original::track(
        &played.record,
        &transcript,
        &bar,
        alone,
        read,
    ))
}

/// Original captions on the playing bar or a single version's own seconds.
#[tauri::command]
#[specta::specta]
pub async fn original_captions(
    item: ItemId,
    on: On,
    length: Option<f64>,
    alone: Option<VersionId>,
    opened: State<'_, Opened>,
) -> Result<Vec<CaptionCue>, String> {
    blocking(opened, move |library| {
        caption_track(&library, item, on, length, alone).map(|track| track.cues)
    })
    .await
}

/// Applies one edit made on `revision` and returns the transcript as saved, showing `shown` as
/// [`item_transcript`] does. Fails with `changed` when the edits or the row they name changed
/// meanwhile.
#[tauri::command]
#[specta::specta]
pub async fn edit_transcript(
    item: ItemId,
    revision: u32,
    change: TranscriptEdit,
    on: On,
    length: Option<f64>,
    shown: Option<String>,
    opened: State<'_, Opened>,
) -> Result<TranscriptView, String> {
    blocking(opened, move |library| {
        edit(
            &library,
            item,
            revision,
            change,
            on,
            length,
            shown.as_deref(),
        )
    })
    .await
}
