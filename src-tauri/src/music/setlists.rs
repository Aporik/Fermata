//! The watch panel's setlist, its edits, song suggestions and song line search. Matching reads
//! the installed song database when there is one, cached MusicBrainz answers and user songs.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fermata_core::archive::music::{SongKind, SongLink, UserSong, UserSongId};
use fermata_core::archive::{self, ItemId, Provider, music::Timebase};
use fermata_core::index::AudioInput;
use fermata_core::index::Workspace;
use fermata_core::library::{self, SongResults};
use fermata_core::music::tracks::Playback;
use fermata_core::music::{
    self, Cache, Cached, Catalog, Edit, EditError, Installed, Layers, UserSongs, View,
};
use jiff::Timestamp;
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

fn audio_inputs(
    workspace: &Workspace,
    record: &archive::Item,
) -> Result<Vec<(Timebase, music::detection::Analysis)>, String> {
    let mut inputs = Vec::new();
    let mut versions: Vec<_> = record.versions().iter().collect();
    versions.sort_by_key(|v| !record.representative().is_some_and(|r| r.id == v.id));
    for version in versions {
        if let Some(result) = workspace
            .audio_result(&AudioInput::Local(version.id), None)
            .map_err(error)?
        {
            inputs.push((Timebase::Version(version.id), result.audio));
        }
    }
    if let Some(source) = record.source().filter(|s| s.provider == Provider::Youtube) {
        let input = AudioInput::Remote {
            video: source.id.clone(),
            duration: record.duration,
        };
        if let Some(result) = workspace
            .audio_result(&input, record.duration.map(f64::from))
            .map_err(error)?
        {
            inputs.push((Timebase::RemoteVod, result.audio));
        }
    }
    Ok(inputs)
}

fn view_of(library: &Library, db: &SongDb, item: ItemId) -> Result<View, String> {
    let (mut view, songs, record, folder) = {
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = (catalog.items.get(&item)).ok_or("the item is not in the Archive")?;
        let songs = db.open(&catalog.music.songs);
        let view = music::view(
            &entry.record,
            catalog.music.sources.get(&item),
            catalog.music.setlists.get(&item),
            &songs.layers(),
        )
        .map_err(error)?;
        (
            view,
            songs,
            entry.record.clone(),
            archive.root().join(&entry.folder),
        )
    };
    if let Some(representative) = record.representative() {
        let inputs = audio_inputs(&lock(&library.workspace), &record)?;
        let program = crate::promotion::program(library, &record, &folder);
        let end = program
            .as_ref()
            .map(|p| p.clock_end)
            .or_else(|| crate::promotion::length(library, &folder, representative))
            .unwrap_or(f64::INFINITY);
        let derive = |playback: Playback| {
            playback
                .derive(&record, &view.rows, &inputs, &songs.layers())
                .map_err(error)
        };
        view.tracks = derive(Playback::whole(Timebase::Item, end))?;
        if let Some(program) = program {
            for piece in program.pieces.iter().filter(|p| p.end > end) {
                let start = piece.start.max(end);
                view.tracks.extend(derive(Playback {
                    clock: Timebase::Version(piece.version),
                    from: piece.at + start - piece.start,
                    until: piece.at + piece.end - piece.start,
                    bar_start: start,
                })?);
            }
        }
    }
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
    Ok(view)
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
) -> Result<View, String> {
    {
        let mut archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = (catalog.items.get(&item)).ok_or("the item is not in the Archive")?;
        let setlist = catalog.music.setlists.get(&item);
        if setlist.map_or(0, |s| s.revision()) != u64::from(revision) {
            return Err(CHANGED.into());
        }
        let songs = db.open(&catalog.music.songs);
        let draft = music::apply(
            &entry.record,
            catalog.music.sources.get(&item),
            setlist,
            &songs.layers(),
            edit,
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
    view_of(library, db, item)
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

/// The item's setlist: its candidates, the one shown and its rows.
#[tauri::command]
#[specta::specta]
pub async fn item_setlist(
    item: ItemId,
    opened: State<'_, Opened>,
    db: State<'_, Arc<SongDb>>,
) -> Result<View, String> {
    let db = Arc::clone(&db);
    blocking(opened, move |library| view_of(&library, &db, item)).await
}

/// Applies one edit made on `revision` and returns the setlist as saved. Fails with `changed`
/// when the setlist changed meanwhile.
#[tauri::command]
#[specta::specta]
pub async fn edit_setlist(
    item: ItemId,
    revision: u32,
    change: Edit,
    opened: State<'_, Opened>,
    db: State<'_, Arc<SongDb>>,
) -> Result<View, String> {
    let db = Arc::clone(&db);
    blocking(opened, move |library| {
        edit(&library, &db, item, revision, change)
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
