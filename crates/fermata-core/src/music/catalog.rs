//! Song catalog layers: the installed database, cached MusicBrainz results and user songs.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::online::Found;
use super::{artist_pieces, key, live_base, split_labels, words};
use crate::archive::music::{SongKind, SongLink, UserSong};

/// Schema of the installed song database that this build reads.
const SCHEMA: u32 = 1;

/// Why a recording is indexed under a title key, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Basis {
    /// A recording name or alias as written.
    Name,
    /// A recording name without a version label.
    Shortened,
    /// The name or alias of a linked Work.
    Work,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    /// The recording MBID, or the user song ID.
    pub mbid: Uuid,
    pub user: bool,
    pub name: String,
    /// The credit as written, such as `A feat. B`.
    pub credit: String,
    /// Credited artist IDs in credit order.
    pub artists: Vec<Uuid>,
    /// Milliseconds.
    pub length: Option<u32>,
    pub works: Vec<WorkLink>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkLink {
    pub mbid: Uuid,
    pub name: String,
    pub cover: bool,
    pub live: bool,
    /// Composer, lyricist and writer IDs.
    pub writers: Vec<Uuid>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub recording: Recording,
    pub basis: Basis,
}

impl Recording {
    /// Not live, not a cover and without a performance label.
    pub(crate) fn studio(&self) -> bool {
        self.works.iter().all(|w| !w.live && !w.cover) && studio_name(&self.name)
    }
}

fn studio_name(name: &str) -> bool {
    let (base, labels) = split_labels(name);
    live_base(name).is_none()
        && live_base(base).is_none()
        && !labels
            .iter()
            .any(|l| words::KEYS.performance_labels.contains(l))
}

/// A kind of MusicBrainz entity whose merged or redirected MBIDs the song database lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entity {
    Recording,
    Work,
    Artist,
}

impl Entity {
    /// As the `redirect` table's `kind` names it.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Work => "work",
            Self::Artist => "artist",
        }
    }
}

pub trait Catalog {
    /// Recordings indexed under a title key, each once with its strongest basis.
    fn titles(&self, key: &str) -> rusqlite::Result<Vec<Hit>>;
    /// Artist IDs known by a name key.
    fn artists(&self, key: &str) -> rusqlite::Result<BTreeSet<Uuid>>;
    /// The length of a recording in milliseconds.
    fn recording_length(&self, _id: Uuid) -> rusqlite::Result<Option<u32>> {
        Ok(None)
    }
    /// The length of a studio recording of the Work in milliseconds.
    fn work_length(&self, work: Uuid) -> rusqlite::Result<Option<u32>>;
    /// The MBID that a merged or redirected `id` now goes by, where the catalog lists one.
    fn redirect(&self, _entity: Entity, _id: Uuid) -> rusqlite::Result<Option<Uuid>> {
        Ok(None)
    }
    /// The name of a Work.
    fn work_name(&self, _work: Uuid) -> rusqlite::Result<Option<String>> {
        Ok(None)
    }
    /// The credit of a recording as written, such as `A feat. B`.
    fn recording_credit(&self, _id: Uuid) -> rusqlite::Result<Option<String>> {
        Ok(None)
    }
    /// Recordings under the `keys` shortest title keys that start with `prefix`, or equal it
    /// when `exact`, at most [`PREFIX_RECORDINGS`] per key, each with the key that found it.
    fn prefix(
        &self,
        prefix: &str,
        exact: bool,
        keys: usize,
    ) -> rusqlite::Result<Vec<(String, Hit)>>;
}

/// Redirects followed from one stored MBID. The build flattens them, so more is a broken catalog.
const REDIRECTS: usize = 8;

/// The MBID that `id` now goes by: itself, else the end of its redirects. A cycle or a chain
/// longer than [`REDIRECTS`] keeps `id`.
fn follow(catalog: &dyn Catalog, entity: Entity, id: Uuid) -> rusqlite::Result<Uuid> {
    let mut seen = vec![id];
    let mut current = id;
    while let Some(next) = catalog.redirect(entity, current)? {
        if seen.contains(&next) || seen.len() > REDIRECTS {
            return Ok(id);
        }
        seen.push(next);
        current = next;
    }
    Ok(current)
}

/// A stored link as the catalog now knows it, which the Archive keeps as written. Merged or
/// redirected Work, artist and recording MBIDs go by their targets, and the target Work's name and
/// recording's credit show where the catalog holds them. Otherwise the stored title and artist
/// show.
pub fn resolve(catalog: &dyn Catalog, link: &SongLink) -> rusqlite::Result<SongLink> {
    let mut resolved = link.clone();
    if let Some(recording) = link.recording {
        let target = follow(catalog, Entity::Recording, recording)?;
        if target != recording {
            resolved.recording = Some(target);
            if let Some(credit) = catalog.recording_credit(target)? {
                resolved.artist = credit;
            }
        }
    }
    match link.kind {
        SongKind::Work => {
            if let Ok(work) = Uuid::parse_str(&link.id) {
                let target = follow(catalog, Entity::Work, work)?;
                if target != work {
                    resolved.id = target.to_string();
                    if let Some(name) = catalog.work_name(target)? {
                        resolved.title = name;
                    }
                }
            }
        }
        SongKind::ArtistTitle => {
            if let Some((artist, title)) = link.id.split_once(':')
                && let Ok(artist) = Uuid::parse_str(artist)
            {
                let target = follow(catalog, Entity::Artist, artist)?;
                if target != artist {
                    resolved.id = format!("{target}:{title}");
                }
            }
        }
        SongKind::User => {}
    }
    Ok(resolved)
}

/// Recordings read per title key by [`Catalog::prefix`].
pub const PREFIX_RECORDINGS: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("unsupported song database schema {0}")]
    Schema(u32),
}

/// The installed song database, queried on demand.
pub struct Installed {
    db: Connection,
}

impl Installed {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let schema: u32 = db.query_one("PRAGMA user_version", [], |row| row.get(0))?;
        if schema != SCHEMA {
            return Err(OpenError::Schema(schema));
        }
        Ok(Self { db })
    }

    fn recording(&self, id: i64, basis: Basis) -> rusqlite::Result<Hit> {
        let (mbid, name, credit, length) = self
            .db
            .prepare_cached("SELECT mbid, name, credit, length FROM recording WHERE id = ?1")?
            .query_one([id], |row| {
                Ok((
                    Uuid::from_bytes(row.get(0)?),
                    row.get(1)?,
                    row.get(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })?;
        let artists = self
            .db
            .prepare_cached(
                "SELECT a.mbid FROM recording_artist r JOIN artist a ON a.id = r.artist_id
                 WHERE r.recording_id = ?1 ORDER BY r.position",
            )?
            .query_map([id], |row| Ok(Uuid::from_bytes(row.get(0)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let links: Vec<(i64, WorkLink)> = self
            .db
            .prepare_cached(
                "SELECT w.id, w.mbid, w.name, l.cover, l.live FROM recording_work l
                 JOIN work w ON w.id = l.work_id WHERE l.recording_id = ?1 ORDER BY w.mbid",
            )?
            .query_map([id], |row| {
                Ok((
                    row.get(0)?,
                    WorkLink {
                        mbid: Uuid::from_bytes(row.get(1)?),
                        name: row.get(2)?,
                        cover: row.get(3)?,
                        live: row.get(4)?,
                        writers: Vec::new(),
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut works = Vec::with_capacity(links.len());
        for (work, mut link) in links {
            link.writers = self
                .db
                .prepare_cached(
                    "SELECT a.mbid FROM work_artist l JOIN artist a ON a.id = l.artist_id
                     WHERE l.work_id = ?1",
                )?
                .query_map([work], |row| Ok(Uuid::from_bytes(row.get(0)?)))?
                .collect::<rusqlite::Result<_>>()?;
            works.push(link);
        }
        Ok(Hit {
            recording: Recording {
                mbid,
                user: false,
                name,
                credit,
                artists,
                length: length.and_then(|ms| u32::try_from(ms).ok()),
                works,
            },
            basis,
        })
    }
}

fn basis(value: i64) -> Basis {
    match value {
        0 => Basis::Name,
        1 => Basis::Shortened,
        _ => Basis::Work,
    }
}

impl Catalog for Installed {
    fn recording_length(&self, id: Uuid) -> rusqlite::Result<Option<u32>> {
        self.db
            // The prefix index narrows the search, as no index holds whole IDs.
            .prepare_cached(
                "SELECT length FROM recording WHERE substr(mbid, 1, 2) = substr(?1, 1, 2)
                 AND mbid = ?1",
            )?
            .query_row([id.as_bytes().as_slice()], |row| row.get(0))
            .optional()
            .map(Option::flatten)
    }

    fn recording_credit(&self, id: Uuid) -> rusqlite::Result<Option<String>> {
        self.db
            .prepare_cached(
                "SELECT credit FROM recording WHERE substr(mbid, 1, 2) = substr(?1, 1, 2)
                 AND mbid = ?1",
            )?
            .query_row([id.as_bytes().as_slice()], |row| row.get(0))
            .optional()
    }

    fn work_name(&self, work: Uuid) -> rusqlite::Result<Option<String>> {
        self.db
            .prepare_cached("SELECT name FROM work WHERE mbid = ?1")?
            .query_row([work.as_bytes().as_slice()], |row| row.get(0))
            .optional()
    }

    fn redirect(&self, entity: Entity, id: Uuid) -> rusqlite::Result<Option<Uuid>> {
        self.db
            .prepare_cached("SELECT new_mbid FROM redirect WHERE kind = ?1 AND old_mbid = ?2")?
            .query_row(
                rusqlite::params![entity.name(), id.as_bytes().as_slice()],
                |row| Ok(Uuid::from_bytes(row.get(0)?)),
            )
            .optional()
    }

    fn titles(&self, key: &str) -> rusqlite::Result<Vec<Hit>> {
        let ids: Vec<(i64, i64)> = self
            .db
            .prepare_cached(
                "SELECT recording_id, min(basis) FROM title_key WHERE key = ?1
                 GROUP BY recording_id",
            )?
            .query_map([key], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        ids.into_iter()
            .map(|(id, b)| self.recording(id, basis(b)))
            .collect()
    }

    fn artists(&self, key: &str) -> rusqlite::Result<BTreeSet<Uuid>> {
        self.db
            .prepare_cached(
                "SELECT a.mbid FROM artist_key k JOIN artist a ON a.id = k.artist_id
                 WHERE k.key = ?1",
            )?
            .query_map([key], |row| Ok(Uuid::from_bytes(row.get(0)?)))?
            .collect()
    }

    fn work_length(&self, work: Uuid) -> rusqlite::Result<Option<u32>> {
        let mut statement = self.db.prepare_cached(
            "SELECT r.name, r.length FROM work w JOIN recording_work l ON l.work_id = w.id
             JOIN recording r ON r.id = l.recording_id
             WHERE w.mbid = ?1 AND NOT l.live AND r.length IS NOT NULL
             ORDER BY l.cover, r.mbid",
        )?;
        let mut rows = statement.query([work.as_bytes().as_slice()])?;
        while let Some(row) = rows.next()? {
            if studio_name(&row.get::<_, String>(0)?) {
                return Ok(u32::try_from(row.get::<_, i64>(1)?).ok());
            }
        }
        Ok(None)
    }

    fn prefix(
        &self,
        prefix: &str,
        exact: bool,
        keys: usize,
    ) -> rusqlite::Result<Vec<(String, Hit)>> {
        let end = if exact {
            format!("{prefix}\0")
        } else {
            format!("{prefix}\u{10ffff}")
        };
        let count = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let found: Vec<String> = self
            .db
            .prepare_cached(
                "SELECT DISTINCT key FROM title_key WHERE key >= ?1 AND key < ?2
                 ORDER BY length(key), key LIMIT ?3",
            )?
            .query_map(rusqlite::params![prefix, end, count(keys)], |row| {
                row.get(0)
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut seen = HashSet::new();
        let mut hits = Vec::new();
        for key in found {
            let rows: Vec<(i64, i64)> = self
                .db
                .prepare_cached(
                    "SELECT recording_id, min(basis) FROM title_key WHERE key = ?1
                     GROUP BY recording_id ORDER BY recording_id LIMIT ?2",
                )?
                .query_map(rusqlite::params![key, count(PREFIX_RECORDINGS)], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            for (id, b) in rows {
                if seen.insert(id) {
                    hits.push((key.clone(), self.recording(id, basis(b))?));
                }
            }
        }
        Ok(hits)
    }
}

/// An in-memory layer with its own key index.
#[derive(Default)]
struct Memory {
    recordings: Vec<Recording>,
    titles: HashMap<String, Vec<(usize, Basis)>>,
    artists: HashMap<String, BTreeSet<Uuid>>,
}

impl Memory {
    fn title(&mut self, name: &str, index: usize, basis: Basis) {
        self.indexed(key(name), index, basis);
    }

    fn indexed(&mut self, k: String, index: usize, basis: Basis) {
        if k.is_empty() {
            return;
        }
        let entries = self.titles.entry(k).or_default();
        match entries.iter_mut().find(|(i, _)| *i == index) {
            Some((_, old)) => *old = (*old).min(basis),
            None => entries.push((index, basis)),
        }
    }

    fn artist(&mut self, name: &str, id: Uuid) {
        let k = key(name);
        if !k.is_empty() {
            self.artists.entry(k).or_default().insert(id);
        }
    }

    fn titles(&self, key: &str) -> Vec<Hit> {
        self.titles.get(key).map_or_else(Vec::new, |entries| {
            entries
                .iter()
                .map(|&(i, basis)| Hit {
                    recording: self.recordings[i].clone(),
                    basis,
                })
                .collect()
        })
    }

    fn artists(&self, key: &str) -> BTreeSet<Uuid> {
        self.artists.get(key).cloned().unwrap_or_default()
    }

    fn prefix(&self, prefix: &str, exact: bool, keys: usize) -> Vec<(String, Hit)> {
        let mut found: Vec<&String> = (self.titles.keys())
            .filter(|key| {
                if exact {
                    *key == prefix
                } else {
                    key.starts_with(prefix)
                }
            })
            .collect();
        found.sort_by_key(|key| (key.chars().count(), *key));
        let mut seen = HashSet::new();
        let mut hits = Vec::new();
        for key in found.into_iter().take(keys) {
            for &(i, basis) in self.titles[key].iter().take(PREFIX_RECORDINGS) {
                if seen.insert(i) {
                    hits.push((
                        key.clone(),
                        Hit {
                            recording: self.recordings[i].clone(),
                            basis,
                        },
                    ));
                }
            }
        }
        hits
    }
}

/// MusicBrainz results cached in app data.
#[derive(Default)]
pub struct Cached(Memory);

impl Cached {
    pub(crate) fn new<'a>(found: impl IntoIterator<Item = &'a Found>) -> Self {
        let mut memory = Memory::default();
        let mut seen = HashSet::new();
        for found in found {
            if !seen.insert(found.mbid) {
                continue;
            }
            let index = memory.recordings.len();
            memory.title(&found.name, index, Basis::Name);
            for alias in &found.aliases {
                memory.title(alias, index, Basis::Name);
            }
            if let Some(base) = live_base(&found.name) {
                memory.indexed(base, index, Basis::Shortened);
            }
            for work in &found.works {
                memory.title(&work.name, index, Basis::Work);
                for writer in &work.writers {
                    for name in &writer.names {
                        memory.artist(name, writer.mbid);
                    }
                }
            }
            for artist in &found.artists {
                for name in &artist.names {
                    memory.artist(name, artist.mbid);
                }
            }
            memory.recordings.push(Recording {
                mbid: found.mbid,
                user: false,
                name: found.name.clone(),
                credit: found.credit.clone(),
                artists: found.artists.iter().map(|a| a.mbid).collect(),
                length: found.length,
                works: found
                    .works
                    .iter()
                    .map(|w| WorkLink {
                        mbid: w.mbid,
                        name: w.name.clone(),
                        cover: w.cover,
                        live: w.live,
                        writers: w.writers.iter().map(|a| a.mbid).collect(),
                    })
                    .collect(),
            });
        }
        Self(memory)
    }
}

impl Catalog for Cached {
    fn recording_length(&self, id: Uuid) -> rusqlite::Result<Option<u32>> {
        Ok(self
            .0
            .recordings
            .iter()
            .find(|r| r.mbid == id)
            .and_then(|r| r.length))
    }

    fn recording_credit(&self, id: Uuid) -> rusqlite::Result<Option<String>> {
        Ok((self.0.recordings.iter())
            .find(|r| r.mbid == id)
            .map(|r| r.credit.clone()))
    }

    fn work_name(&self, work: Uuid) -> rusqlite::Result<Option<String>> {
        Ok((self.0.recordings.iter())
            .flat_map(|r| &r.works)
            .find(|w| w.mbid == work)
            .map(|w| w.name.clone()))
    }

    fn titles(&self, key: &str) -> rusqlite::Result<Vec<Hit>> {
        Ok(self.0.titles(key))
    }

    fn artists(&self, key: &str) -> rusqlite::Result<BTreeSet<Uuid>> {
        Ok(self.0.artists(key))
    }

    fn prefix(
        &self,
        prefix: &str,
        exact: bool,
        keys: usize,
    ) -> rusqlite::Result<Vec<(String, Hit)>> {
        Ok(self.0.prefix(prefix, exact, keys))
    }

    fn work_length(&self, work: Uuid) -> rusqlite::Result<Option<u32>> {
        // Like the installed query: non-live links with a studio name, originals before covers.
        Ok(self
            .0
            .recordings
            .iter()
            .filter_map(|r| {
                let link = r.works.iter().find(|w| w.mbid == work && !w.live)?;
                (studio_name(&r.name) && r.length.is_some())
                    .then_some((link.cover, r.mbid, r.length))
            })
            .min()
            .and_then(|(_, _, length)| length))
    }
}

/// Songs the person added. Their artists have no MBID, so a name key stands in for one.
#[derive(Default)]
pub struct UserSongs(Memory, String);

fn user_artist(key: &str) -> Uuid {
    let digest = Sha256::digest(format!("fermata user artist\u{1f}{key}"));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

impl UserSongs {
    pub fn new<'a>(songs: impl IntoIterator<Item = &'a UserSong>) -> Self {
        let mut memory = Memory::default();
        let mut stamp = Sha256::new();
        for song in songs {
            for field in [song.id().to_string().as_str(), &song.title, &song.artist] {
                stamp.update((field.len() as u64).to_be_bytes());
                stamp.update(field.as_bytes());
            }
            let index = memory.recordings.len();
            memory.title(&song.title, index, Basis::Name);
            let mut artists = Vec::new();
            for k in std::iter::once(key(&song.artist)).chain(artist_pieces(&song.artist)) {
                let id = user_artist(&k);
                memory.artists.entry(k).or_default().insert(id);
                artists.push(id);
            }
            memory.recordings.push(Recording {
                mbid: Uuid::parse_str(&song.id().to_string()).expect("a user song ID is a UUID"),
                user: true,
                name: song.title.clone(),
                credit: song.artist.clone(),
                artists,
                length: None,
                works: Vec::new(),
            });
        }
        Self(memory, format!("{:x}", stamp.finalize()))
    }

    /// Changes with the songs and their names.
    pub fn stamp(&self) -> &str {
        &self.1
    }
}

impl Catalog for UserSongs {
    fn titles(&self, key: &str) -> rusqlite::Result<Vec<Hit>> {
        Ok(self.0.titles(key))
    }

    fn artists(&self, key: &str) -> rusqlite::Result<BTreeSet<Uuid>> {
        Ok(self.0.artists(key))
    }

    fn work_length(&self, _: Uuid) -> rusqlite::Result<Option<u32>> {
        Ok(None)
    }

    fn prefix(
        &self,
        prefix: &str,
        exact: bool,
        keys: usize,
    ) -> rusqlite::Result<Vec<(String, Hit)>> {
        Ok(self.0.prefix(prefix, exact, keys))
    }
}

/// Layers in priority order. A recording found in several keeps the first copy.
pub struct Layers<'a>(pub Vec<&'a dyn Catalog>);

impl Layers<'_> {
    /// The answer of the first layer that has one.
    fn first<T>(
        &self,
        ask: impl Fn(&dyn Catalog) -> rusqlite::Result<Option<T>>,
    ) -> rusqlite::Result<Option<T>> {
        for &layer in &self.0 {
            if let Some(found) = ask(layer)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}

impl Catalog for Layers<'_> {
    fn recording_length(&self, id: Uuid) -> rusqlite::Result<Option<u32>> {
        self.first(|layer| layer.recording_length(id))
    }

    fn titles(&self, key: &str) -> rusqlite::Result<Vec<Hit>> {
        let mut hits: Vec<Hit> = Vec::new();
        for layer in &self.0 {
            for hit in layer.titles(key)? {
                if !hits.iter().any(|h| {
                    h.recording.mbid == hit.recording.mbid && h.recording.user == hit.recording.user
                }) {
                    hits.push(hit);
                }
            }
        }
        Ok(hits)
    }

    fn artists(&self, key: &str) -> rusqlite::Result<BTreeSet<Uuid>> {
        let mut ids = BTreeSet::new();
        for layer in &self.0 {
            ids.extend(layer.artists(key)?);
        }
        Ok(ids)
    }

    fn work_length(&self, work: Uuid) -> rusqlite::Result<Option<u32>> {
        self.first(|layer| layer.work_length(work))
    }

    fn redirect(&self, entity: Entity, id: Uuid) -> rusqlite::Result<Option<Uuid>> {
        self.first(|layer| layer.redirect(entity, id))
    }

    fn work_name(&self, work: Uuid) -> rusqlite::Result<Option<String>> {
        self.first(|layer| layer.work_name(work))
    }

    fn recording_credit(&self, id: Uuid) -> rusqlite::Result<Option<String>> {
        self.first(|layer| layer.recording_credit(id))
    }

    fn prefix(
        &self,
        prefix: &str,
        exact: bool,
        keys: usize,
    ) -> rusqlite::Result<Vec<(String, Hit)>> {
        let mut hits: Vec<(String, Hit)> = Vec::new();
        for layer in &self.0 {
            for (key, hit) in layer.prefix(prefix, exact, keys)? {
                if !hits.iter().any(|(_, h)| {
                    h.recording.mbid == hit.recording.mbid && h.recording.user == hit.recording.user
                }) {
                    hits.push((key, hit));
                }
            }
        }
        Ok(hits)
    }
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
