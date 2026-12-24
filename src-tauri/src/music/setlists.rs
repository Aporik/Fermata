//! The watch panel's setlist, its edits, song suggestions and song line search. Matching reads
//! the installed song database when there is one, cached MusicBrainz answers and user songs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use fermata_core::archive::music::{SongKind, SongLink, UserSong, UserSongId};
use fermata_core::archive::{self, ItemId, Tab};
use fermata_core::channels::kind_of;
use fermata_core::index::Workspace;
use fermata_core::library::{self, SearchScope, SongResults};
use fermata_core::music::detection::Range;
use fermata_core::music::tracks::{self, Bar, Piece, Track};
use fermata_core::music::{
    self, Cache, Cached, Catalog, Edit, EditError, Installed, Layers, On, UserSongs, View,
};
use fermata_core::queue::setlists::{self, Manual};
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;
use tauri::State;

use crate::background::Background;
use crate::library::turns::{Searches, Turn};
use crate::media::{Library, Opened, blocking, lock};

/// The app-local music folder, shared by every Workspace.
pub struct SongDb {
    folder: PathBuf,
    /// Reading the answers takes longer with each one, so they are kept until the file changes.
    answers: Mutex<Option<Kept>>,
}

/// The MusicBrainz answers as last read, with the connection that tells whether the file changed.
struct Kept {
    cache: Cache,
    version: i64,
    layer: Arc<Cached>,
    stamp: String,
}

impl Kept {
    fn read(cache: Cache) -> rusqlite::Result<Self> {
        // Read first, so an answer cached meanwhile counts as a change.
        let version = cache.version()?;
        let (layer, stamp) = cache.layer()?;
        Ok(Self {
            cache,
            version,
            layer: Arc::new(layer),
            stamp,
        })
    }

    fn is_current(&self) -> bool {
        (self.cache.version()).is_ok_and(|version| version == self.version)
    }
}

/// The catalog layers of one request.
pub(crate) struct Songs {
    installed: Option<Installed>,
    pub(super) cached: Option<Arc<Cached>>,
    /// Names the contents of the two layers above.
    files: String,
    users: UserSongs,
}

impl Songs {
    pub(super) fn layers(&self) -> Layers<'_> {
        let mut layers: Vec<&dyn Catalog> = Vec::new();
        if let Some(installed) = &self.installed {
            layers.push(installed);
        }
        if let Some(cached) = &self.cached {
            layers.push(cached.as_ref());
        }
        layers.push(&self.users);
        Layers(layers)
    }

    /// Changes with the contents of the layers.
    fn stamp(&self) -> String {
        format!("{} users {}", self.files, self.users.stamp())
    }
}

/// Edits name the revision they were made on. A stale one, or a list replaced meanwhile, fails
/// with this message, and the panel reloads.
const CHANGED: &str = "changed";

impl SongDb {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            answers: Mutex::default(),
        }
    }

    pub(super) fn cache_path(&self) -> PathBuf {
        self.folder.join("musicbrainz.sqlite")
    }

    /// The MusicBrainz answer cache, created on first use.
    pub(super) fn cache(&self) -> Result<Cache, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&self.folder)?;
        let path = self.cache_path();
        Ok(Cache::open(&path).or_else(|_| {
            // Windows cannot replace a damaged file while the kept connection holds it.
            *lock(&self.answers) = None;
            Cache::open(&path)
        })?)
    }

    /// The cached hits as a layer, and its stamp. `None` without a readable file.
    pub(super) fn answers(&self) -> Option<(Arc<Cached>, String)> {
        let path = self.cache_path();
        let mut kept = lock(&self.answers);
        if !path.is_file() {
            *kept = None;
        } else if !kept.as_ref().is_some_and(Kept::is_current) {
            // Closed first, so that opening can replace a damaged file.
            *kept = None;
            *kept = Cache::open(&path).and_then(Kept::read).ok();
        }
        (kept.as_ref()).map(|kept| (Arc::clone(&kept.layer), kept.stamp.clone()))
    }

    /// A missing or unreadable database leaves user songs and saved links.
    pub(super) fn open(&self, songs: &BTreeMap<UserSongId, UserSong>) -> Songs {
        let folder = self.folder.join("songdb");
        let version = super::active(&folder).ok().flatten();
        let installed = version
            .map(|v| super::database(&folder, v))
            .and_then(|path| Installed::open(&path).ok());
        let (cached, cache) = self.answers().unzip();
        let files = format!(
            "db {:?} cache {:?}",
            version.filter(|_| installed.is_some()),
            cache
        );
        Songs {
            installed,
            cached,
            files,
            users: UserSongs::new(songs.values()),
        }
    }
}

pub(super) fn error(error: impl ToString) -> String {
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
    /// Sorted stretches of the bar that an analysis heard, singing or not.
    analyzed: Vec<Range>,
}

/// What the player plays of the item, as [`crate::media`] gives it to the watch page.
fn bar(library: &Library, record: &archive::Item, folder: &Path) -> Option<Bar> {
    let mut bar = match crate::promotion::program(library, record, folder) {
        Some(program) => Bar {
            on: On::Item,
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

/// What the watch page plays of an item on one clock.
pub(crate) struct Played {
    pub(crate) record: archive::Item,
    on: On,
    /// `None` where the item has nothing to play.
    bar: Option<Bar>,
    /// The online video's length that remote analysis must match.
    remote: Option<f64>,
}

impl Played {
    /// The bar that places times and takes edits, which is the clock alone without a program.
    pub(crate) fn placing(&self) -> Bar {
        self.bar.clone().unwrap_or_else(|| Bar::clock(self.on))
    }
}

/// `length` is what the embed reports, which `item.json`'s duration stands in for until then.
/// Reads file lengths outside the Archive's lock.
pub(crate) fn played(
    library: &Library,
    item: ItemId,
    on: On,
    length: Option<f64>,
) -> Result<Played, String> {
    let (record, folder) = {
        let archive = lock(&library.archive);
        let entry = (archive.catalog().items.get(&item)).ok_or("the item is not in the Archive")?;
        (entry.record.clone(), archive.root().join(&entry.folder))
    };
    let listed = record.duration.map(f64::from);
    let (bar, remote) = match on {
        On::Item => (bar(library, &record, &folder), listed),
        On::Remote => {
            let known = length.or(listed).filter(|l| *l > 0.0);
            (Some(Bar::online(known)), known)
        }
    };
    Ok(Played {
        record,
        on,
        bar,
        remote,
    })
}

fn shown(
    archive: &archive::Archive,
    db: &SongDb,
    played: &Played,
) -> Result<(View, Songs), String> {
    let catalog = archive.catalog();
    let item = played.record.id();
    let songs = db.open(&catalog.music.songs);
    let view = music::view(
        &played.record,
        catalog.music.sources.get(&item),
        catalog.music.setlists.get(&item),
        &songs.layers(),
        &played.placing(),
    )
    .map_err(error)?;
    Ok((view, songs))
}

/// The song titles that the item's shown setlist names.
pub(crate) fn titles(library: &Library, item: ItemId) -> Result<Vec<String>, String> {
    let played = played(library, item, On::Item, None)?;
    let (view, _) = shown(&lock(&library.archive), &library.songs, &played)?;
    let rows = view.rows.into_iter();
    Ok(rows
        .filter(|row| !row.removed && !row.non_song)
        .flat_map(|row| row.songs.into_iter().map(|song| song.title))
        .collect())
}

/// What analysis found on the bar an item plays.
#[derive(Default)]
struct Heard {
    tracks: Vec<Track>,
    /// Where any analysis heard the bar.
    analyzed: Vec<Range>,
}

impl Played {
    fn tracks(
        &self,
        workspace: &Workspace,
        view: &View,
        songs: &Songs,
    ) -> Result<Vec<Track>, String> {
        Ok(self.heard(workspace, view, songs)?.tracks)
    }

    fn heard(&self, workspace: &Workspace, view: &View, songs: &Songs) -> Result<Heard, String> {
        let Some(bar) = &self.bar else {
            return Ok(Heard::default());
        };
        let audio = workspace
            .track_audio(&self.record, self.remote)
            .map_err(error)?;
        let found = tracks::tracks(&self.record, &view.rows, &audio, bar, &songs.layers());
        Ok(Heard {
            tracks: found.map_err(error)?,
            analyzed: tracks::analyzed(&self.record, &audio, bar),
        })
    }

    /// Read the latest list and analysis under the publication locks. Appended stretches
    /// past the item clock cannot bound item-clock transcript rows.
    pub(crate) fn talk_tracks(
        &self,
        archive: &archive::Archive,
        workspace: &Workspace,
        db: &SongDb,
    ) -> Result<Vec<Track>, String> {
        let entry = archive
            .catalog()
            .items
            .get(&self.record.id())
            .ok_or(CHANGED)?;
        if entry.record != self.record {
            return Err(CHANGED.into());
        }
        let (view, songs) = shown(archive, db, self)?;
        let mut tracks = self.tracks(workspace, &view, &songs)?;
        tracks.retain(|track| {
            self.bar
                .as_ref()
                .is_some_and(|bar| track.start < bar.clock_end)
        });
        Ok(tracks)
    }
}

fn view_of(library: &Library, item: ItemId, played: &Played) -> Result<SetlistView, String> {
    let (mut view, songs) = {
        let archive = lock(&library.archive);
        let (mut view, songs) = shown(&archive, &library.songs, played)?;
        let catalog = archive.catalog();
        // The title suggests the tag only on a broadcast.
        if let Some(entry) = catalog.items.get(&item)
            && (catalog.music.setlists.get(&item)).is_none_or(|setlist| setlist.singing.is_none())
        {
            let kind = kind_of(&archive, &lock(&library.workspace), entry).map_err(error)?;
            view.singing &= kind == Tab::Live;
        }
        (view, songs)
    };
    let Heard { tracks, analyzed } = played.heard(&lock(&library.workspace), &view, &songs)?;
    // The marks are a nicety. A failed refresh leaves them out.
    let firsts = refreshed(library, || Ok(()))
        .and_then(|(workspace, _)| workspace.first_performances(item).map_err(error));
    match firsts {
        Ok(firsts) => {
            for row in &mut view.rows {
                row.first = firsts.contains(&row.key);
            }
        }
        Err(error) => eprintln!("setlists: {error}"),
    }
    Ok(SetlistView {
        view,
        tracks,
        analyzed,
    })
}

fn edit(
    library: &Library,
    item: ItemId,
    revision: u32,
    edit: Edit,
    on: On,
    length: Option<f64>,
) -> Result<SetlistView, String> {
    // The bar the person's seconds name, as the watch page last showed it.
    let played = played(library, item, on, length)?;
    {
        let mut archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = (catalog.items.get(&item)).ok_or("the item is not in the Archive")?;
        let setlist = catalog.music.setlists.get(&item);
        if setlist.map_or(0, |s| s.revision()) != u64::from(revision) {
            return Err(CHANGED.into());
        }
        let songs = library.songs.open(&catalog.music.songs);
        let draft = music::apply(
            &entry.record,
            catalog.music.sources.get(&item),
            setlist,
            &songs.layers(),
            edit,
            &played.placing(),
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
    view_of(library, item, &played)
}

fn suggest(library: &Library, query: &str) -> Result<Vec<SongLink>, String> {
    let users = lock(&library.archive).catalog().music.songs.clone();
    let songs = library.songs.open(&users);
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

/// The Workspace with its song lines brought up to date, and the catalog they match. Deriving them
/// all after a catalog change takes seconds, so it runs without the Workspace, and `check` can end
/// the request before each derive. The caller must hold neither the Archive nor the Workspace.
pub(crate) fn refreshed(
    library: &Library,
    check: impl Fn() -> Result<(), String>,
) -> Result<(MutexGuard<'_, Workspace>, Songs), String> {
    // A second request waits here for the lines instead of deriving them too.
    let _turn = lock(&library.deriving);
    check()?;
    let mut workspace = lock(&library.workspace);
    let mut songs = (library.songs).open(&workspace.user_songs().map_err(error)?);
    loop {
        let stale = workspace.stale_song_lines(&songs.stamp()).map_err(error)?;
        if stale.is_empty() {
            return Ok((workspace, songs));
        }
        drop(workspace);
        check()?;
        let fresh = stale.derive(&songs.layers()).map_err(error)?;
        workspace = lock(&library.workspace);
        workspace.save_song_lines(&fresh).map_err(error)?;
        // Records or the person's songs may have changed meanwhile, so check again. The other
        // layers stay as first read, since a MusicBrainz pass can cache an answer during each
        // derive and would make every line stale again. The next request reads them.
        songs.users = UserSongs::new(workspace.user_songs().map_err(error)?.values());
    }
}

fn search(
    library: &Library,
    scope: &SearchScope,
    check: impl Fn() -> Result<(), String>,
) -> Result<SongResults, String> {
    let (workspace, _) = refreshed(library, &check)?;
    check()?;
    library::search_songs(&workspace, scope).map_err(error)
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
) -> Result<SetlistView, String> {
    blocking(opened, move |library| {
        view_of(&library, item, &played(&library, item, on, length)?)
    })
    .await
}

/// Applies one edit made on `revision` and returns the setlist as saved. Fails with `changed`
/// when the setlist changed meanwhile. A changed `singing` tag starts or stops checks at once.
#[tauri::command]
#[specta::specta]
pub async fn edit_setlist(
    item: ItemId,
    revision: u32,
    change: Edit,
    on: On,
    length: Option<f64>,
    opened: State<'_, Opened>,
    background: State<'_, Arc<Background>>,
) -> Result<SetlistView, String> {
    let tagged = matches!(change, Edit::Singing { .. });
    let view = blocking(opened, move |library| {
        edit(&library, item, revision, change, on, length)
    })
    .await?;
    if tagged {
        background.wake();
    }
    Ok(view)
}

/// Asks for a check of the item's sources now, whether or not automation is on.
fn refresh_check(library: &Library, item: ItemId) -> Result<Manual, String> {
    if !lock(&library.archive).catalog().items.contains_key(&item) {
        return Err(archive::Error::UnknownItem(item).to_string());
    }
    let check =
        setlists::refresh(&mut lock(&library.workspace), item, Timestamp::now()).map_err(error)?;
    Ok(check.manual_state())
}

fn check_state(library: &Library, item: ItemId) -> Result<Manual, String> {
    let check = lock(&library.workspace)
        .setlist_check(item)
        .map_err(error)?;
    Ok(check.map_or(Manual::Idle, |check| check.manual_state()))
}

/// Checks the item's sources now, as the person asked, and returns where that check stands. It
/// consumes the checks already due.
#[tauri::command]
#[specta::specta]
pub async fn refresh_setlist(
    item: ItemId,
    opened: State<'_, Opened>,
    background: State<'_, Arc<Background>>,
) -> Result<Manual, String> {
    let state = blocking(opened, move |library| refresh_check(&library, item)).await?;
    background.wake();
    Ok(state)
}

/// Where the person's last check of the item's sources stands.
#[tauri::command]
#[specta::specta]
pub async fn setlist_check(item: ItemId, opened: State<'_, Opened>) -> Result<Manual, String> {
    blocking(opened, move |library| check_state(&library, item)).await
}

/// Up to eight local songs whose titles start like `query`.
#[tauri::command]
#[specta::specta]
pub async fn suggest_songs(
    query: String,
    opened: State<'_, Opened>,
) -> Result<Vec<SongLink>, String> {
    blocking(opened, move |library| suggest(&library, &query)).await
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
/// Workspace and the song catalog. Fails when a newer call arrives before it reads.
#[tauri::command]
#[specta::specta]
pub async fn search_song_lines(
    scope: SearchScope,
    turn: Turn,
    opened: State<'_, Opened>,
    searches: State<'_, Searches>,
) -> Result<SongResults, String> {
    let arrived = searches.songs.arrive(turn);
    blocking(opened, move |library| {
        search(&library, &scope, || arrived.check())
    })
    .await
}

#[cfg(test)]
#[path = "setlists_tests.rs"]
mod tests;
