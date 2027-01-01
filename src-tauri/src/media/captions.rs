//! The original captions that Watch shows, on the clock the player plays.

use std::path::Path;

use fermata_core::archive::{Attachment, ItemId, VersionId};
use fermata_core::captions::original::{self, CaptionCue, Track};
use fermata_core::music::On;
use fermata_core::music::tracks::Bar;
use tauri::State;

use super::{Library, Opened, blocking, error, lock};
use crate::music::setlists::{Played, played};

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
    let record = &played.record;
    let (root, folder) = {
        let archive = lock(&library.archive);
        let folder = archive.item_folder(record.id()).map_err(error)?;
        (archive.root().to_owned(), folder)
    };
    // The files of a drive that is away would pass for deleted ones.
    if !library.connected() || !root.is_dir() {
        return Err("the Archive is disconnected".into());
    }
    let mut bar = played.placing();
    if let Some(id) = alone {
        let version = (record.versions().iter())
            .find(|v| v.id == id)
            .ok_or("unknown version")?;
        bar = Bar::alone(
            id,
            crate::promotion::length(library, &folder, version).unwrap_or(f64::INFINITY),
        );
    }
    let read = |a: &Attachment| read(&folder.join(&a.file));
    Ok(original::track(record, &bar, alone, read))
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

#[cfg(test)]
pub(crate) mod tests {
    /// A SubRip file with a cue for each start, end and text.
    pub(crate) fn srt(cues: &[(f64, f64, &str)]) -> String {
        let time = |seconds: f64| {
            let ms = (seconds * 1000.0).round() as u64;
            let (hours, minutes) = (ms / 3_600_000, ms / 60_000 % 60);
            format!(
                "{hours:02}:{minutes:02}:{:02},{:03}",
                ms / 1000 % 60,
                ms % 1000
            )
        };
        (1..)
            .zip(cues)
            .map(|(n, (start, end, text))| {
                format!("{n}\n{} --> {}\n{text}\n\n", time(*start), time(*end))
            })
            .collect()
    }
}
