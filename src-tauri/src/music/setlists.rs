//! The watch panel's setlist, its edits, song suggestions and song line search. Matching reads
//! the installed song database when there is one, cached MusicBrainz answers and user songs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fermata_core::archive::music::{SongKind, SongLink, UserSong, UserSongId};
use fermata_core::archive::{self, ItemId, Provider};
use fermata_core::index::{AudioInput, Workspace};
use fermata_core::library::{self, SongResults};
use fermata_core::music::tracks::{self, Analyzed, Bar, Piece, Track};
use fermata_core::music::{
    self, Cache, Cached, Catalog, Edit, EditError, Installed, Layers, On, UserSongs, View,
};
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;
use tauri::State;

use crate::media::{Library, Opened, blocking, lock};

/// The app-local music folder, shared by every Workspace.
pub struct SongDb {
    folder: PathBuf,
}

/// The catalog layers of one request, and a stamp that changes with their contents.
struct Songs {
    installed: Option<Installed>,
    cached: Option<Cached>,
    users: UserSongs,
    stamp: String,
}

impl Songs {
    fn layers(&self) -> Layers<'_> {
        let mut layers: Vec<&dyn Catalog> = Vec::new();
        if let Some(installed) = &self.installed {
            layers.push(installed);
        }
        if let Some(cached) = &self.cached {
            layers.push(cached);
        }
        layers.push(&self.users);
        Layers(layers)
    }
}

/// Edits name the revision they were made on. A stale one, or a list replaced meanwhile, fails
/// with this message, and the panel reloads.
const CHANGED: &str = "changed";

impl SongDb {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// A missing or unreadable database leaves user songs and saved links.
    fn open(&self, songs: &BTreeMap<UserSongId, UserSong>) -> Songs {
        let folder = self.folder.join("songdb");
        let version = super::active(&folder).ok().flatten();
        let installed = version
            .map(|v| super::database(&folder, v))
            .and_then(|path| Installed::open(&path).ok());
        let path = self.folder.join("musicbrainz.sqlite");
        let cache = (std::fs::metadata(&path).ok()).map(|meta| (meta.len(), meta.modified().ok()));
        let cached = cache
            .is_some()
            .then(|| Cache::open(&path).and_then(|cache| cache.layer()).ok())
            .flatten();
        let users = UserSongs::new(songs.values());
        let stamp = format!(
            "db {:?} cache {:?} users {}",
            version.filter(|_| installed.is_some()),
            cache.filter(|_| cached.is_some()),
            users.stamp()
        );
        Songs {
            installed,
            cached,
            users,
            stamp,
        }
    }
}

fn error(error: impl ToString) -> String {
    error.to_string()
}

/// The setlist an item shows, and the songs on the bar its watch page plays, on the clock it
/// plays.
#[derive(Debug, PartialEq, Serialize, Type)]
pub struct SetlistView {
    #[serde(flatten)]
    view: View,
    /// By the shown list where it places songs, else by spans of singing.
    tracks: Vec<Track>,
}

/// Saved audio results of the item, in order of trust: the representative, the other versions,
/// then the online video at its listed length.
fn audio(
    workspace: &Workspace,
    record: &archive::Item,
) -> Result<Vec<(Analyzed, music::detection::Analysis)>, String> {
    let mut versions: Vec<_> = record.versions().iter().collect();
    versions.sort_by_key(|v| record.representative().is_none_or(|r| r.id != v.id));
    let mut found = Vec::new();
    for version in versions {
        let input = AudioInput::Local(version.id);
        if let Some(result) = workspace.audio_result(&input, None).map_err(error)? {
            found.push((Analyzed::Version(version.id), result.audio));
        }
    }
    if let Some(source) = record.source().filter(|s| s.provider == Provider::Youtube) {
        let input = AudioInput::Remote {
            video: source.id.clone(),
            duration: record.duration,
        };
        let listed = record.duration.map(f64::from);
        if let Some(result) = workspace.audio_result(&input, listed).map_err(error)? {
            found.push((Analyzed::Remote, result.audio));
        }
    }
    Ok(found)
}

/// What the player plays of the item, as [`crate::media`] gives it to the watch page.
fn bar(library: &Library, record: &archive::Item, folder: &Path) -> Option<Bar> {
    let mut bar = match crate::promotion::program(library, record, folder) {
        Some(program) => Bar {
            clock_end: program.clock_end,
            pieces: (program.pieces.iter())
                .map(|piece| {
                    // What is heard there, which is the sound's version where one plays apart.
                    let (version, at) = (piece.sound.as_ref())
                        .map_or((piece.version, piece.at), |sound| (sound.version, sound.at));
                    Piece {
                        start: piece.start,
                        end: piece.end,
                        version,
                        at,
                    }
                })
                .collect(),
            remote: None,
        },
        None => {
            let representative = record.representative()?;
            let length = crate::promotion::length(library, folder, representative)?;
            Bar::alone(representative.id, length)
        }
    };
    bar.remote = music::remote_version(record)
        .and_then(|version| crate::promotion::length(library, folder, version));
    Some(bar)
}

/// The online video's analysis, at an embed `length` seconds long.
fn remote_audio(
    workspace: &Workspace,
    record: &archive::Item,
    length: f64,
) -> Result<Option<music::detection::Analysis>, String> {
    let Some(source) = record.source().filter(|s| s.provider == Provider::Youtube) else {
        return Ok(None);
    };
    let input = AudioInput::Remote {
        video: source.id.clone(),
        duration: record.duration,
    };
    Ok((workspace
        .audio_result(&input, Some(length))
        .map_err(error)?)
    .map(|r| r.audio))
}

/// `length` is what the embed reports, which `item.json`'s duration stands in for until then.
fn view_of(
    library: &Library,
    db: &SongDb,
    item: ItemId,
    on: On,
    length: Option<f64>,
) -> Result<SetlistView, String> {
    let (mut view, songs, record, folder) = {
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = (catalog.items.get(&item)).ok_or("the item is not in the Archive")?;
        let songs = db.open(&catalog.music.songs);
        let view = music::view_on(
            &entry.record,
            catalog.music.sources.get(&item),
            catalog.music.setlists.get(&item),
            &songs.layers(),
            on,
        )
        .map_err(error)?;
        (
            view,
            songs,
            entry.record.clone(),
            archive.root().join(&entry.folder),
        )
    };
    let tracks = match on {
        On::Item => match bar(library, &record, &folder) {
            Some(bar) => {
                let audio = audio(&lock(&library.workspace), &record)?;
                tracks::tracks(&record, &view.rows, &audio, &bar, &songs.layers()).map_err(error)?
            }
            None => Vec::new(),
        },
        On::Remote => {
            // Without a known length the rows still place, and no analysis can match.
            let known = (length.or(record.duration.map(f64::from))).filter(|l| *l > 0.0);
            let audio = match known {
                Some(length) => remote_audio(&lock(&library.workspace), &record, length)?,
                None => None,
            };
            let length = known.unwrap_or(f64::INFINITY);
            tracks::remote_tracks(&record, &view.rows, audio.as_ref(), length, &songs.layers())
                .map_err(error)?
        }
    };
    // The marks are a nicety. A failed refresh leaves them out.
    let firsts = refresh(&mut lock(&library.workspace), &songs)
        .and_then(|workspace| workspace.first_performances(item));
    match firsts {
        Ok(firsts) => {
            for row in &mut view.rows {
                row.first = firsts.contains(&row.key);
            }
        }
        Err(error) => eprintln!("setlists: {error}"),
    }
    Ok(SetlistView { view, tracks })
}

fn refresh<'a>(
    workspace: &'a mut Workspace,
    songs: &Songs,
) -> Result<&'a mut Workspace, fermata_core::index::Error> {
    workspace.refresh_song_lines(&songs.layers(), &songs.stamp)?;
    Ok(workspace)
}

fn edit(
    library: &Library,
    db: &SongDb,
    item: ItemId,
    revision: u32,
    edit: Edit,
    on: On,
    length: Option<f64>,
) -> Result<SetlistView, String> {
    {
        let mut archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = (catalog.items.get(&item)).ok_or("the item is not in the Archive")?;
        let setlist = catalog.music.setlists.get(&item);
        if setlist.map_or(0, |s| s.revision()) != u64::from(revision) {
            return Err(CHANGED.into());
        }
        let songs = db.open(&catalog.music.songs);
        let draft = music::apply_on(
            &entry.record,
            catalog.music.sources.get(&item),
            setlist,
            &songs.layers(),
            edit,
            on,
        )
        .map_err(|error| match error {
            EditError::Changed => CHANGED.to_owned(),
            other => other.to_string(),
        })?;
        let _: archive::Saved = archive
            .save_setlist(draft, Timestamp::now(), &mut lock(&library.workspace))
            .map_err(|error| match error {
                archive::Error::Changed(_) => CHANGED.to_owned(),
                other => other.to_string(),
            })?;
    }
    view_of(library, db, item, on, length)
}

fn suggest(library: &Library, db: &SongDb, query: &str) -> Result<Vec<SongLink>, String> {
    let songs = db.open(&lock(&library.archive).catalog().music.songs);
    music::suggest(query, &songs.layers()).map_err(error)
}

fn create(library: &Library, title: &str, artist: &str) -> Result<SongLink, String> {
    let song = UserSong::new(
        title.trim().to_owned(),
        artist.trim().to_owned(),
        Timestamp::now(),
    );
    let _: archive::Saved = lock(&library.archive)
        .create_user_song(&song, &mut lock(&library.workspace))
        .map_err(error)?;
    Ok(SongLink {
        kind: SongKind::User,
        id: song.id().to_string(),
        title: song.title,
        artist: song.artist,
        recording: None,
    })
}

fn search(library: &Library, db: &SongDb, text: &str) -> Result<SongResults, String> {
    let mut workspace = lock(&library.workspace);
    let songs = db.open(&workspace.user_songs().map_err(error)?);
    refresh(&mut workspace, &songs).map_err(error)?;
    library::search_songs(&workspace, text).map_err(error)
}

/// The item's setlist: its candidates, the one shown, its rows and the songs on its bar, on the
/// clock `on` plays. `length` is an embed's length, for `on` remote.
#[tauri::command]
#[specta::specta]
pub async fn item_setlist(
    item: ItemId,
    on: On,
    length: Option<f64>,
    opened: State<'_, Opened>,
    db: State<'_, Arc<SongDb>>,
) -> Result<SetlistView, String> {
    let db = Arc::clone(&db);
    blocking(opened, move |library| {
        view_of(&library, &db, item, on, length)
    })
    .await
}

/// Applies one edit made on `revision` and returns the setlist as saved. Fails with `changed`
/// when the setlist changed meanwhile.
#[tauri::command]
#[specta::specta]
pub async fn edit_setlist(
    item: ItemId,
    revision: u32,
    change: Edit,
    on: On,
    length: Option<f64>,
    opened: State<'_, Opened>,
    db: State<'_, Arc<SongDb>>,
) -> Result<SetlistView, String> {
    let db = Arc::clone(&db);
    blocking(opened, move |library| {
        edit(&library, &db, item, revision, change, on, length)
    })
    .await
}

/// Up to eight local songs whose titles start like `query`.
#[tauri::command]
#[specta::specta]
pub async fn suggest_songs(
    query: String,
    opened: State<'_, Opened>,
    db: State<'_, Arc<SongDb>>,
) -> Result<Vec<SongLink>, String> {
    let db = Arc::clone(&db);
    blocking(opened, move |library| suggest(&library, &db, &query)).await
}

/// Saves a song the person names, and returns its link.
#[tauri::command]
#[specta::specta]
pub async fn create_song(
    title: String,
    artist: String,
    opened: State<'_, Opened>,
) -> Result<SongLink, String> {
    blocking(opened, move |library| create(&library, &title, &artist)).await
}

/// Song lines of shown setlists whose text, titles or artists hold every word. Reads only the
/// Workspace and the song catalog.
#[tauri::command]
#[specta::specta]
pub async fn search_song_lines(
    text: String,
    opened: State<'_, Opened>,
    db: State<'_, Arc<SongDb>>,
) -> Result<SongResults, String> {
    let db = Arc::clone(&db);
    blocking(opened, move |library| search(&library, &db, &text)).await
}

#[cfg(test)]
#[path = "setlists_tests.rs"]
mod tests;
