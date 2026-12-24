//! MusicBrainz lookups after a local miss, cached in app data outside the Archive.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use uuid::Uuid;

use super::catalog::Cached;
use super::matching::variants;
use super::{artist_pieces, key, live_base};

/// Bump when the rules that turn MusicBrainz answers into [`Found`] change. Older entries drop.
const CACHE_VERSION: u32 = 2;
const SEARCH_LIMIT: usize = 10;
const ENDPOINT: &str = "https://musicbrainz.org/ws/2/recording";

/// One title and artist pair that missed every local layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub title: String,
    pub artist: String,
}

impl Query {
    /// Title key and artist key joined by U+001F, or `None` when either is empty.
    pub fn key(&self) -> Option<String> {
        let (title, artist) = (key(&self.title), key(&self.artist));
        (!title.is_empty() && !artist.is_empty()).then(|| format!("{title}\u{1f}{artist}"))
    }
}

/// A verified MusicBrainz recording, kept with the names its matching needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub mbid: Uuid,
    pub name: String,
    pub aliases: Vec<String>,
    pub credit: String,
    pub artists: Vec<Named>,
    /// Milliseconds.
    pub length: Option<u32>,
    pub works: Vec<FoundWork>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub mbid: Uuid,
    pub names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundWork {
    pub mbid: Uuid,
    pub name: String,
    pub cover: bool,
    pub live: bool,
    pub writers: Vec<Named>,
}

#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error(transparent)]
    Http(#[from] ureq::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Cache(#[from] rusqlite::Error),
}

pub trait Transport {
    fn get(&self, url: &str) -> Result<String, LookupError>;
}

impl<T: Transport + ?Sized> Transport for &T {
    fn get(&self, url: &str) -> Result<String, LookupError> {
        (**self).get(url)
    }
}

/// Spaces calls so each starts at least `interval` after the previous one finished.
pub(crate) struct Pacer {
    interval: Duration,
    last: Mutex<Option<Instant>>,
}

impl Pacer {
    pub(crate) const fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: Mutex::new(None),
        }
    }

    pub(crate) fn run<T>(&self, call: impl FnOnce() -> T) -> T {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(due) = last.map(|at| at + self.interval) {
            let left = due.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                wait(left);
            }
        }
        // Stamp the call even if it panics, so the next one still waits.
        struct Stamp<'a>(&'a mut Option<Instant>);
        impl Drop for Stamp<'_> {
            fn drop(&mut self) {
                *self.0 = Some(Instant::now());
            }
        }
        let _stamp = Stamp(&mut last);
        call()
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "MusicBrainz asks for a fixed gap between requests"
)]
fn wait(duration: Duration) {
    std::thread::sleep(duration);
}

/// Every MusicBrainz request in the app goes through this pacer.
static MUSICBRAINZ: Pacer = Pacer::new(Duration::from_secs(1));

/// A transport whose requests wait their turn on the app-wide MusicBrainz pacer.
pub struct Paced<T>(T);

impl<T: Transport> Paced<T> {
    pub const fn new(inner: T) -> Self {
        Self(inner)
    }
}

impl<T: Transport> Transport for Paced<T> {
    fn get(&self, url: &str) -> Result<String, LookupError> {
        MUSICBRAINZ.run(|| self.0.get(url))
    }
}

/// The paced HTTPS client. It sends no contact address.
pub struct MusicBrainz(Paced<Https>);

struct Https {
    agent: Agent,
}

impl Default for MusicBrainz {
    fn default() -> Self {
        Self(Paced(Https {
            agent: Agent::config_builder()
                .tls_config(
                    TlsConfig::builder()
                        .provider(TlsProvider::NativeTls)
                        .root_certs(RootCerts::PlatformVerifier)
                        .build(),
                )
                .timeout_global(Some(Duration::from_secs(30)))
                // A redirect would send an unpaced request.
                .max_redirects(0)
                .https_only(true)
                .build()
                .into(),
        }))
    }
}

pub(crate) fn user_agent() -> String {
    format!(
        "Fermata/{} ( https://github.com/Aporik/Fermata )",
        env!("CARGO_PKG_VERSION")
    )
}

impl Transport for MusicBrainz {
    fn get(&self, url: &str) -> Result<String, LookupError> {
        self.0.get(url)
    }
}

impl Transport for Https {
    fn get(&self, url: &str) -> Result<String, LookupError> {
        Ok(self
            .agent
            .get(url)
            .header("User-Agent", user_agent())
            .header("Accept", "application/json")
            .call()?
            .into_body()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_string()?)
    }
}

/// What a [`Cache::pass`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answers {
    /// How many it looked up and cached.
    pub cached: usize,
    /// Whether every query has a cached answer now. `false` once `allowed` said no to one.
    pub complete: bool,
}

/// Cached answers, including misses.
pub struct Cache {
    db: Mutex<Connection>,
}

impl Cache {
    /// A cache file that is not a database is disposable, so it starts over.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        match Self::try_open(path) {
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
                ) =>
            {
                std::fs::remove_file(path)
                    .map_err(|_| rusqlite::Error::SqliteFailure(error, None))?;
                Self::try_open(path)
            }
            other => other,
        }
    }

    fn try_open(path: &Path) -> rusqlite::Result<Self> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 = tx.query_one("PRAGMA user_version", [], |row| row.get(0))?;
        if version != CACHE_VERSION {
            tx.execute_batch(&format!(
                "DROP TABLE IF EXISTS query;
                 CREATE TABLE query(key TEXT PRIMARY KEY, found TEXT NOT NULL) STRICT;
                 PRAGMA user_version = {CACHE_VERSION};"
            ))?;
        }
        tx.commit()?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn contains(&self, key: &str) -> rusqlite::Result<bool> {
        self.db()
            .prepare_cached("SELECT 1 FROM query WHERE key = ?1")?
            .query_row([key], |_| Ok(()))
            .optional()
            .map(|row| row.is_some())
    }

    fn put(&self, key: &str, found: &[Found]) -> Result<(), LookupError> {
        let json = serde_json::to_string(found)?;
        self.db()
            .prepare_cached("INSERT OR REPLACE INTO query(key, found) VALUES (?1, ?2)")?
            .execute([key, &json])?;
        Ok(())
    }

    /// Moves when another connection to the file commits, so an equal one means that
    /// [`Self::layer`] would read the same.
    pub fn version(&self) -> rusqlite::Result<i64> {
        self.db()
            .pragma_query_value(None, "data_version", |row| row.get(0))
    }

    /// Every cached hit as a matching layer. Unreadable entries are skipped.
    /// Also returns a stamp of the hits, which a cached miss leaves alone, since it matches
    /// nothing.
    pub fn layer(&self) -> rusqlite::Result<(Cached, String)> {
        let rows: Vec<(String, String)> = self
            .db()
            .prepare_cached("SELECT key, found FROM query WHERE found <> '[]' ORDER BY key")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut stamp = Sha256::new();
        for (key, found) in &rows {
            for part in [key, found] {
                stamp.update((part.len() as u64).to_be_bytes());
                stamp.update(part.as_bytes());
            }
        }
        let found: Vec<Found> = rows
            .iter()
            .filter_map(|(_, json)| serde_json::from_str::<Vec<Found>>(json).ok())
            .flatten()
            .collect();
        Ok((Cached::new(&found), format!("{:x}", stamp.finalize())))
    }

    /// Look up uncached queries in order while `allowed` holds, which is asked before every
    /// request. A background pass passes the live Workspace automation setting, so it never looks
    /// anything up with automation off. The first
    /// error ends the pass and keeps what it found.
    pub fn pass(
        &self,
        transport: &dyn Transport,
        queries: &[Query],
        allowed: &dyn Fn() -> bool,
    ) -> Result<Answers, LookupError> {
        let mut answers = Answers {
            cached: 0,
            complete: true,
        };
        for query in queries {
            let Some(key) = query.key() else { continue };
            if self.contains(&key)? {
                continue;
            }
            // A query cut short stays uncached.
            let Some(found) = lookup(transport, query, allowed)? else {
                answers.complete = false;
                break;
            };
            self.put(&key, &found)?;
            answers.cached += 1;
        }
        Ok(answers)
    }
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn phrase(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

pub(crate) fn search_url(query: &Query) -> String {
    let lucene = format!(
        "recording:\"{}\" AND artist:\"{}\"",
        phrase(query.title.trim()),
        phrase(query.artist.trim())
    );
    format!(
        "{ENDPOINT}?query={}&limit={SEARCH_LIMIT}&fmt=json",
        encode(&lucene)
    )
}

pub(crate) fn lookup_url(mbid: Uuid) -> String {
    format!(
        "{ENDPOINT}/{mbid}?inc=artist-credits+aliases+work-rels+work-level-rels+artist-rels&fmt=json"
    )
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    recordings: Vec<Answer>,
}

#[derive(Deserialize)]
struct Answer {
    id: Uuid,
    title: String,
    length: Option<u32>,
    #[serde(default)]
    video: Option<bool>,
    #[serde(default)]
    aliases: Option<Vec<Alias>>,
    #[serde(rename = "artist-credit", default)]
    credit: Vec<Credit>,
    #[serde(default)]
    relations: Vec<Relation>,
}

#[derive(Deserialize)]
struct Alias {
    name: String,
    #[serde(rename = "sort-name", default)]
    sort_name: Option<String>,
}

impl Alias {
    fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.sort_name.as_deref())
    }
}

#[derive(Deserialize)]
struct Credit {
    name: String,
    #[serde(default)]
    joinphrase: String,
    artist: Artist,
}

#[derive(Deserialize)]
struct Artist {
    id: Uuid,
    name: String,
    #[serde(rename = "sort-name", default)]
    sort_name: String,
    #[serde(default)]
    aliases: Option<Vec<Alias>>,
}

#[derive(Deserialize)]
struct Relation {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    attributes: Vec<String>,
    work: Option<Work>,
    artist: Option<Artist>,
}

#[derive(Deserialize)]
struct Work {
    id: Uuid,
    title: String,
    #[serde(default)]
    relations: Vec<Relation>,
}

impl Artist {
    fn named(&self, credited: Option<&str>) -> Named {
        let mut names = vec![self.name.clone()];
        names.extend(credited.map(str::to_owned));
        if !self.sort_name.is_empty() {
            names.push(self.sort_name.clone());
        }
        names.extend(
            self.aliases
                .iter()
                .flatten()
                .flat_map(Alias::names)
                .map(str::to_owned),
        );
        names.dedup();
        Named {
            mbid: self.id,
            names,
        }
    }
}

impl Answer {
    fn credit_text(&self) -> String {
        self.credit
            .iter()
            .map(|c| format!("{}{}", c.name, c.joinphrase))
            .collect::<String>()
            .trim()
            .to_owned()
    }

    fn artists(&self) -> Vec<Named> {
        self.credit
            .iter()
            .map(|c| c.artist.named(Some(&c.name)))
            .collect()
    }
}

/// The written artist matches a whole name or credit, or one credited piece.
fn artist_matches(artist: &str, credit: &str, named: &[Named]) -> bool {
    let whole = key(artist);
    let pieces = artist_pieces(artist);
    let credit = key(credit);
    credit == whole
        || pieces.contains(&credit)
        || named.iter().flat_map(|n| &n.names).any(|name| {
            let name = key(name);
            name == whole || pieces.contains(&name)
        })
}

/// Only names the cached layer indexes count, so every kept answer can match later.
fn title_matches(titles: &BTreeSet<String>, names: &[&str]) -> bool {
    names.iter().any(|name| {
        titles.contains(&key(name)) || live_base(name).is_some_and(|base| titles.contains(&base))
    })
}

/// `None` when `allowed` stops it before a request.
fn lookup(
    transport: &dyn Transport,
    query: &Query,
    allowed: &dyn Fn() -> bool,
) -> Result<Option<Vec<Found>>, LookupError> {
    if !allowed() {
        return Ok(None);
    }
    let titles: BTreeSet<String> = variants(&query.title, true)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let search: Search = serde_json::from_str(&transport.get(&search_url(query))?)?;
    let mut found = Vec::new();
    for answer in search.recordings.iter().take(SEARCH_LIMIT) {
        let mut names = vec![answer.title.as_str()];
        names.extend(answer.aliases.iter().flatten().map(|a| a.name.as_str()));
        if answer.video == Some(true)
            || !title_matches(&titles, &names)
            || !artist_matches(&query.artist, &answer.credit_text(), &answer.artists())
        {
            continue;
        }
        if !allowed() {
            return Ok(None);
        }
        let full: Answer = serde_json::from_str(&transport.get(&lookup_url(answer.id))?)?;
        if let Some(recording) = verify(full, query, &titles) {
            found.push(recording);
        }
    }
    Ok(Some(prune(found)))
}

/// Apply the build's link rules, then check both fields again with Work names and writers.
fn verify(answer: Answer, query: &Query, titles: &BTreeSet<String>) -> Option<Found> {
    if answer.video == Some(true) {
        return None;
    }
    let performances: Vec<&Relation> = answer
        .relations
        .iter()
        .filter(|r| r.kind == "performance" && r.work.is_some())
        .collect();
    let has =
        |r: &Relation, names: &[&str]| r.attributes.iter().any(|a| names.contains(&a.as_str()));
    if performances
        .iter()
        .any(|r| has(r, &["instrumental", "karaoke"]))
    {
        return None;
    }
    let mut works: Vec<FoundWork> = Vec::new();
    for relation in performances
        .iter()
        .filter(|r| !has(r, &["partial", "medley"]))
    {
        let work = relation.work.as_ref()?;
        // Several links to one Work count as live or cover only if all of them are.
        if let Some(seen) = works.iter_mut().find(|w| w.mbid == work.id) {
            seen.cover &= has(relation, &["cover"]);
            seen.live &= has(relation, &["live"]);
            continue;
        }
        works.push(FoundWork {
            mbid: work.id,
            name: work.title.clone(),
            cover: has(relation, &["cover"]),
            live: has(relation, &["live"]),
            writers: work
                .relations
                .iter()
                .filter(|r| matches!(r.kind.as_str(), "composer" | "lyricist" | "writer"))
                .filter_map(|r| r.artist.as_ref().map(|a| a.named(None)))
                .collect(),
        });
    }
    if !performances.is_empty() && works.is_empty() {
        return None;
    }
    let aliases: Vec<String> = answer
        .aliases
        .iter()
        .flatten()
        .map(|a| a.name.clone())
        .collect();
    let mut names: Vec<&str> = vec![&answer.title];
    names.extend(aliases.iter().map(String::as_str));
    names.extend(works.iter().map(|w| w.name.as_str()));
    let credit = answer.credit_text();
    let artists = answer.artists();
    let writers: Vec<Named> = works.iter().flat_map(|w| w.writers.clone()).collect();
    if !title_matches(titles, &names)
        || !(artist_matches(&query.artist, &credit, &artists)
            || artist_matches(&query.artist, "", &writers))
    {
        return None;
    }
    Some(Found {
        mbid: answer.id,
        name: answer.title,
        aliases,
        credit,
        artists,
        length: answer.length,
        works,
    })
}

/// Drop live-only versions of a Work with a non-live one, and labelled live Work-less copies.
fn prune(found: Vec<Found>) -> Vec<Found> {
    let studio_works: BTreeSet<Uuid> = found
        .iter()
        .flat_map(|f| f.works.iter().filter(|w| !w.live).map(|w| w.mbid))
        .collect();
    let originals: BTreeSet<(Uuid, String)> = found
        .iter()
        .filter(|f| f.works.is_empty() && live_base(&f.name).is_none())
        .filter_map(|f| Some((f.artists.first()?.mbid, key(&f.name))))
        .collect();
    found
        .into_iter()
        .filter(|f| {
            let live_only = !f.works.is_empty()
                && f.works.iter().all(|w| w.live)
                && f.works.iter().any(|w| studio_works.contains(&w.mbid));
            let live_copy = f.works.is_empty()
                && f.artists.first().is_some_and(|a| {
                    live_base(&f.name).is_some_and(|base| originals.contains(&(a.mbid, base)))
                });
            !live_only && !live_copy
        })
        .collect()
}

#[cfg(test)]
#[path = "online_tests.rs"]
mod tests;
