//! Where the person's clips play now, and their export to a folder outside the Archive. The clips
//! themselves are saved with the item's user work.

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use fermata_core::MediaKind;
use fermata_core::archive::{Clip, ClipId, Item, ItemId, VersionId};
use fermata_core::clips::{self, Cut, Export, ExportError, Part, Piece, Placed, Source, Stretch};
use fermata_core::files;
use fermata_core::import::Cancel;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Channel as Events;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::channels::thumbnail;
use crate::media::{Library, Opened, blocking, lock};
use crate::promotion::{self, ProgramDto};

/// Where a clip plays now.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipPlace {
    /// A version that plays alone, in its own seconds, because what the watch page plays lacks
    /// the clip. `None` plays it on the watch page's own clock.
    version: Option<VersionId>,
    start: f64,
    end: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExportMode {
    /// The picture and sound as they are, in Matroska.
    Copy,
    /// Cut at the frame and encoded as H.264 and AAC in MP4.
    Exact,
    /// The sound alone.
    Sound,
}

/// How an export ended.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Exported {
    /// The file's name in the picked folder.
    Saved {
        file: String,
    },
    Cancelled,
    InsideArchive,
    /// Its files differ in format, so only an exact export joins them.
    Mixed,
    /// No saved version holds any of it.
    Empty,
    Failed {
        detail: String,
    },
}

/// Most characters of an export's file name, taken from the item's title and the clip's name.
const MOST_NAME: usize = 120;

/// What plays a clip now: a stretch of the live bar, or one version's file.
enum Plan {
    Bar(Vec<Piece>),
    Alone(Placed),
}

/// What an export writes.
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportTarget {
    Clip {
        id: ClipId,
    },
    /// One performance on the watch page's bar, which no clip records.
    Song(SongRange),
}

#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SongRange {
    /// Names the export for its cancel, like a clip's ID.
    id: ClipId,
    /// Seconds on the watch page's bar.
    start: f64,
    end: f64,
    title: String,
    artist: Option<String>,
}

impl ExportTarget {
    fn id(&self) -> ClipId {
        match self {
            Self::Clip { id } | Self::Song(SongRange { id, .. }) => *id,
        }
    }
}

/// The files, file name and tags of an export.
struct Writing {
    stretches: Vec<Stretch>,
    name: String,
    tags: Vec<(&'static str, String)>,
}

struct Found {
    record: Item,
    folder: PathBuf,
    clip: Clip,
}

fn find(library: &Library, item: ItemId, clip: ClipId) -> Result<Found, String> {
    let archive = lock(&library.archive);
    let catalog = archive.catalog();
    let entry = (catalog.items.get(&item)).ok_or("the item is not in the Archive")?;
    let clip = (catalog.user_work.get(&item))
        .and_then(|work| work.clips().iter().find(|found| found.id() == clip))
        .cloned()
        .ok_or("the clip is no longer in the item")?;
    Ok(Found {
        record: entry.record.clone(),
        folder: archive.root().join(&entry.folder),
        clip,
    })
}

fn plan(library: &Library, found: &Found) -> Result<Plan, String> {
    match promotion::program(library, &found.record, &found.folder) {
        Some(program) => Ok(Plan::Bar(pieces(&program))),
        None => clips::place(&found.record, &found.clip, |version| {
            promotion::length(library, &found.folder, version)
        })
        .map(Plan::Alone)
        .ok_or_else(|| "the item has no media".to_owned()),
    }
}

fn pieces(program: &ProgramDto) -> Vec<Piece> {
    (program.pieces.iter())
        .map(|piece| Piece {
            start: piece.start,
            end: piece.end,
            picture: Cut {
                version: piece.version,
                at: piece.at,
            },
            sound: piece.sound.as_ref().map(|sound| Cut {
                version: sound.version,
                at: sound.at,
            }),
        })
        .collect()
}

fn place(library: &Library, item: ItemId, clip: ClipId) -> Result<ClipPlace, String> {
    let found = find(library, item, clip)?;
    let representative = found.record.representative().map(|version| version.id);
    Ok(match plan(library, &found)? {
        Plan::Bar(_) => ClipPlace {
            version: None,
            start: found.clip.start,
            end: found.clip.end,
        },
        Plan::Alone(placed) => ClipPlace {
            version: (Some(placed.version) != representative).then_some(placed.version),
            start: placed.start,
            end: placed.end,
        },
    })
}

/// The files that play `parts`, through the item's records only.
fn stretches(record: &Item, folder: &Path, parts: &[Part]) -> Result<Vec<Stretch>, String> {
    let source = |cut: Cut| {
        (record.versions().iter())
            .find(|version| version.id == cut.version)
            .map(|version| Source {
                file: folder.join(version.file_name()),
                at: cut.at,
            })
            .ok_or_else(|| format!("version {} is no longer in the item", cut.version))
    };
    (parts.iter())
        .map(|part| {
            Ok(Stretch {
                picture: source(part.picture)?,
                sound: part.sound.map(source).transpose()?,
                length: part.length,
            })
        })
        .collect()
}

fn clip(library: &Library, item: ItemId, clip: ClipId) -> Result<Writing, String> {
    let found = find(library, item, clip)?;
    let parts = match plan(library, &found)? {
        Plan::Bar(pieces) => clips::on_bar(&pieces, found.clip.start, found.clip.end),
        Plan::Alone(placed) => vec![placed.part()],
    };
    Ok(Writing {
        stretches: stretches(&found.record, &found.folder, &parts)?,
        name: format!("{} {}", found.record.title, found.clip.name),
        tags: Vec::new(),
    })
}

/// A frame of the clip as a JPEG, which the Workspace's cache keeps while the clip plays from the
/// same place. `None` for a clip that plays no picture.
pub(crate) fn still(
    library: &Library,
    item: ItemId,
    clip: ClipId,
) -> Option<(Vec<u8>, &'static str)> {
    let found = find(library, item, clip).ok()?;
    let part = match plan(library, &found).ok()? {
        Plan::Bar(pieces) => clips::on_bar(&pieces, found.clip.start, found.clip.end)
            .into_iter()
            .next()?,
        Plan::Alone(placed) => placed.part(),
    };
    let Cut { version, at } = part.picture;
    let version = (found.record.versions().iter()).find(|listed| listed.id == version)?;
    if version.kind != MediaKind::Video {
        return None;
    }
    let file = found.folder.join(version.file_name());
    let millis = |seconds: f64| (seconds * 1000.0).round() as i64;
    let key = format!("clip-{}-{}-{}", version.id, millis(at), millis(part.length));
    thumbnail::made(library, &key, |tool| {
        tool.clip_still(&file, at, part.length)
    })
}

/// `None` when the bar holds nothing of the range.
fn song(library: &Library, item: ItemId, range: SongRange) -> Result<Option<Writing>, String> {
    let (record, folder, channel) = {
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = (catalog.items.get(&item)).ok_or("the item is not in the Archive")?;
        let channel = (catalog.channels.get(&entry.owner)).map(|c| c.record.name.clone());
        (
            entry.record.clone(),
            archive.root().join(&entry.folder),
            channel,
        )
    };
    let SongRange {
        start,
        end,
        title,
        artist,
        ..
    } = range;
    let start = start.max(0.0);
    if !(start.is_finite() && end.is_finite() && start < end) {
        return Ok(None);
    }
    let parts = match promotion::program(library, &record, &folder) {
        Some(program) => clips::on_bar(&pieces(&program), start, end),
        None => {
            let representative = record.representative().ok_or("the item has no media")?;
            let length = promotion::length(library, &folder, representative);
            let end = length.map_or(end, |length| end.min(length));
            if start >= end {
                return Ok(None);
            }
            let placed = Placed {
                version: representative.id,
                start,
                end,
            };
            vec![placed.part()]
        }
    };
    let mut name = title.clone();
    if let Some(artist) = &artist {
        name = format!("{name} - {artist}");
    }
    if let Some(channel) = &channel {
        name = format!("{name} ({channel})");
    }
    let mut tags = vec![("title", title)];
    tags.extend(artist.map(|artist| ("artist", artist)));
    tags.extend(channel.map(|channel| ("album_artist", channel)));
    tags.push(("album", record.title.clone()));
    Ok(Some(Writing {
        stretches: stretches(&record, &folder, &parts)?,
        name,
        tags,
    }))
}

fn export(
    library: &Library,
    item: ItemId,
    target: ExportTarget,
    mode: ExportMode,
    folder: &Path,
    cancel: &Cancel,
    progress: impl FnMut(f64),
) -> Result<Exported, String> {
    let tool = library
        .importer
        .as_ref()
        .map_err(ToString::to_string)?
        .tool();
    if !library.connected() {
        return Err("the Archive is not connected".to_owned());
    }
    let root = lock(&library.archive).root().to_owned();
    let writing = match target {
        ExportTarget::Clip { id } => clip(library, item, id)?,
        ExportTarget::Song(range) => match song(library, item, range)? {
            Some(writing) => writing,
            None => return Ok(Exported::Empty),
        },
    };
    let name = files::stem(&writing.name, MOST_NAME);
    let metadata: Vec<(&str, &str)> = (writing.tags.iter())
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    let stretches = writing.stretches;
    let export = Export {
        metadata: &metadata,
        tool,
        mode: match mode {
            ExportMode::Copy => clips::Mode::Copy,
            ExportMode::Exact => clips::Mode::Exact,
            ExportMode::Sound => clips::Mode::Sound,
        },
        stretches: &stretches,
        archive: &root,
        folder,
        name: &name,
    };
    Ok(match clips::export(&export, cancel, progress) {
        Ok(path) => Exported::Saved {
            file: (path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        },
        Err(ExportError::Cancelled) => Exported::Cancelled,
        Err(ExportError::InsideArchive) => Exported::InsideArchive,
        Err(ExportError::Mixed) => Exported::Mixed,
        Err(ExportError::Empty) => Exported::Empty,
        Err(error) => Exported::Failed {
            detail: error.to_string(),
        },
    })
}

/// Where a clip plays now: on the watch page's own clock, or on another version alone where the
/// watch page lacks it.
#[tauri::command]
#[specta::specta]
pub async fn place_clip(
    item: ItemId,
    clip: ClipId,
    opened: State<'_, Opened>,
) -> Result<ClipPlace, String> {
    blocking(opened, move |library| place(&library, item, clip)).await
}

/// Asks for a folder to export into. `None` when the person closes the dialog.
#[tauri::command]
#[specta::specta]
pub async fn pick_export_folder(
    from: Option<String>,
    app: AppHandle,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file();
        if let Some(from) = from {
            dialog = dialog.set_directory(from);
        }
        dialog
            .blocking_pick_folder()
            .and_then(|path| path.into_path().ok())
            .map(|path| path.display().to_string())
    })
    .await
    .map_err(|error| error.to_string())
}

/// Writes a clip or a song to a new file in `folder`, which may not be inside the Archive. The
/// share written so far, from 0 to 1, arrives on `on_progress`. One export per ID runs at a time.
#[tauri::command]
#[specta::specta]
pub async fn export_clip(
    item: ItemId,
    target: ExportTarget,
    mode: ExportMode,
    folder: String,
    on_progress: Events<f64>,
    opened: State<'_, Opened>,
) -> Result<Exported, String> {
    let library = opened.inner().clone()?;
    let cancel = Cancel::default();
    let exporting = Exporting::start(&library, target.id(), &cancel)?;
    let (send, receive) = mpsc::channel();
    let running = library.clone();
    let token = cancel.clone();
    let started = library.jobs.spawn(cancel, move || {
        let _exporting = exporting;
        let result = export(
            &running,
            item,
            target,
            mode,
            Path::new(&folder),
            &token,
            |share| {
                let _ = on_progress.send(share);
            },
        );
        let _ = send.send(result);
    });
    if !started {
        return Err("Fermata is quitting".to_owned());
    }
    tauri::async_runtime::spawn_blocking(move || {
        receive.recv().unwrap_or_else(|_| {
            Ok(Exported::Failed {
                detail: "the export stopped".to_owned(),
            })
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A clip's place in [`Library::exports`], held until its export ends however it ends.
struct Exporting {
    library: Arc<Library>,
    clip: ClipId,
}

impl Exporting {
    fn start(library: &Arc<Library>, clip: ClipId, cancel: &Cancel) -> Result<Self, String> {
        let mut exports = lock(&library.exports);
        if exports.contains_key(&clip) {
            return Err("the clip is already exporting".to_owned());
        }
        exports.insert(clip, cancel.clone());
        Ok(Self {
            library: Arc::clone(library),
            clip,
        })
    }
}

impl Drop for Exporting {
    fn drop(&mut self) {
        lock(&self.library.exports).remove(&self.clip);
    }
}

/// Stops the export with this ID, which then removes what it wrote.
#[tauri::command]
#[specta::specta]
pub async fn cancel_export(clip: ClipId, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        if let Some(cancel) = lock(&library.exports).get(&clip) {
            cancel.cancel();
        }
        Ok(())
    })
    .await
}
