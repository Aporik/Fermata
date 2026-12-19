//! The setlist an item shows, its candidates and rows, and the edits the watch panel makes. All
//! of it derives on read from the Archive records and the catalog layers.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::catalog::Catalog;
use super::display::tidy;
use super::parse::parse;
use super::refine::{Refined, Status, refine};
use crate::archive::music::{
    AuthoredList, AuthoredRow, AuthoredRowId, Choice, Correction, Setlist, SetlistSources,
    SetlistTime, Snapshot, SongLink, SourceKind, SourceState, Timebase,
};
use crate::archive::{Clock, Item, Origin};
use crate::youtube::setlists::suggests_singing;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// The edit revision an edit must name. Zero before the first edit.
    pub revision: u32,
    /// The effective `singing` tag.
    pub singing: bool,
    /// Collected candidates best first, then authored lists.
    pub candidates: Vec<Candidate>,
    pub shown: Option<Choice>,
    /// The shown candidate's rows by start, removed ones included.
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub choice: Choice,
    pub label: Label,
    /// Shared by every revision of one collected source, so a changed text can be recognized.
    pub source: String,
    /// As collected, or an authored list written out one row per line.
    pub text: String,
    pub times: Vec<TextTime>,
    /// Rows of an authored list.
    pub rows: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Label {
    Comment { author: Option<String> },
    Chapters,
    Authored,
}

/// A time written in a candidate's text, as a half-open range of UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextTime {
    pub start: u32,
    pub end: u32,
    /// On the view's clock, where something places it.
    pub at: Option<f64>,
}

/// One timestamp line of a snapshot, or one authored row.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RowKey {
    Line { snapshot: String, line: u32 },
    Authored { id: AuthoredRowId },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub key: RowKey,
    pub start: Option<RowTime>,
    /// The written end of a range, which a chapter never gives.
    #[serde(skip)]
    pub(super) end: Option<SetlistTime>,
    /// Milliseconds of the automatically matched recording, while the row keeps that link.
    #[serde(skip)]
    pub(super) length_ms: Option<u32>,
    /// The collected time a corrected start replaces.
    pub original: Option<RowTime>,
    /// One per linked song, else the line's own title and artist.
    pub songs: Vec<Song>,
    pub non_song: bool,
    pub links: Vec<SongLink>,
    pub removed: bool,
    /// The source lines, empty for an authored row.
    pub raw: String,
    /// The channel's first performance of a song on this line, in broadcast order.
    pub first: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Song {
    pub title: String,
    pub artist: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RowTime {
    #[serde(skip)]
    pub(super) clock: Timebase,
    /// As written, in its own clock.
    pub seconds: f64,
    /// On the view's clock, where something places it.
    pub at: Option<f64>,
}

impl Row {
    /// A song line the list shows, which search and counts see.
    pub fn visible_song(&self) -> bool {
        !self.removed && !self.non_song
    }

    /// One key per song: the link, else the normalized title and artist.
    pub fn song_keys(&self) -> Vec<String> {
        if self.links.is_empty() {
            let song = &self.songs[0];
            let artist = song.artist.as_deref().map(super::key).unwrap_or_default();
            return vec![format!("t:{}\u{1f}{artist}", super::key(&song.title))];
        }
        let keys: BTreeSet<String> = (self.links.iter())
            .map(|link| format!("{:?}:{}", link.kind, link.id))
            .collect();
        keys.into_iter().collect()
    }
}

/// The edits the watch panel makes. Each applies to the latest record.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Edit {
    Choose {
        choice: Choice,
    },
    /// Hides a collected text for good, or removes an authored list.
    Delete {
        choice: Choice,
    },
    Change {
        row: RowKey,
        change: Change,
    },
    /// Adds to the shown authored list. Any other shown list is copied first. Without `from`,
    /// starts a new list.
    Add {
        from: Option<Choice>,
        row: NewRow,
    },
    /// Leaves editing, dropping the shown authored list once it is empty.
    Done,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub start: Option<Start>,
    pub non_song: Option<bool>,
    /// Empty unlinks.
    pub links: Option<Vec<SongLink>>,
    pub removed: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Start {
    /// Back to the collected time.
    Original,
    /// Seconds on the player's clock.
    At { seconds: f64 },
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct NewRow {
    /// Seconds on the player's clock.
    pub start: Option<f64>,
    pub title: String,
    pub artist: Option<String>,
    pub non_song: bool,
    pub links: Vec<SongLink>,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    /// The edit names a list or row that is gone or replaced.
    #[error("the setlist changed")]
    Changed,
    #[error("the edit is not valid")]
    Invalid,
    #[error(transparent)]
    Catalog(#[from] rusqlite::Error),
}

/// The clock a player plays, on which a view places times and the person's edits write them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum On {
    /// The item's clock, as the local player plays it.
    #[default]
    Item,
    /// The online video's own seconds, as an embed plays it.
    Remote,
}

impl On {
    fn timebase(self) -> Timebase {
        match self {
            Self::Item => Timebase::Item,
            Self::Remote => Timebase::RemoteVod,
        }
    }
}

/// Seconds on `on` at `time`. A remote time places on the item's clock as [`place`] says. Any
/// other time places on the online video through the item's clock and the measured map of the
/// video's saved copy.
pub fn place_on(item: &Item, time: SetlistTime, on: On) -> Option<f64> {
    if on == On::Item || time.clock == Timebase::RemoteVod {
        return match on {
            On::Item => place(item, time),
            On::Remote => Some(time.seconds),
        };
    }
    let remote = remote_version(item)?;
    if time.clock == Timebase::Version(remote.id) {
        return Some(time.seconds);
    }
    item.clock_map(remote).to_version(place(item, time)?)
}

/// Like [`place_on`] onto the online video for a written end, which is exclusive: it maps
/// through the span it closes, which at a cut differs from the next one's start.
pub(super) fn place_end_remote(item: &Item, time: SetlistTime) -> Option<f64> {
    let remote = remote_version(item)?;
    if matches!(time.clock, Timebase::RemoteVod) || time.clock == Timebase::Version(remote.id) {
        return Some(time.seconds);
    }
    let on_item = match time.clock {
        Timebase::Version(id) => {
            let version = item.versions().iter().find(|v| v.id == id)?;
            closing(item.clock_map(version), time.seconds, false)?
        }
        _ => time.seconds,
    };
    closing(item.clock_map(remote), on_item, true)
}

/// Where an exclusive end at `seconds` maps: onto the version, or from it onto the item's clock.
fn closing(clock: Clock, seconds: f64, to_version: bool) -> Option<f64> {
    let Clock::Mapped(map) = clock else {
        return if to_version {
            clock.to_version(seconds)
        } else {
            clock.to_item(seconds)
        };
    };
    (map.iter().filter(|span| !span.estimated)).find_map(|span| {
        let (from, to) = if to_version {
            (span.broadcast, span.at)
        } else {
            (span.at, span.broadcast)
        };
        (from < seconds && seconds <= from + span.length).then_some(to + seconds - from)
    })
}

/// Seconds on the item's clock at `time`, when a measured map places it. A remote time needs a
/// version saved from the remote video. A time before the item's start places at its start.
pub fn place(item: &Item, time: SetlistTime) -> Option<f64> {
    let version = match time.clock {
        Timebase::Item => return Some(time.seconds),
        Timebase::Version(id) => item.versions().iter().find(|v| v.id == id)?,
        Timebase::RemoteVod => remote_version(item)?,
    };
    (item.clock_map(version).to_item(time.seconds)).map(|seconds| seconds.max(0.0))
}

/// The saved copy of the item's online video, whose seconds are the online video's: a live item's
/// VOD, else a download.
pub fn remote_version(item: &Item) -> Option<&crate::archive::Version> {
    let origin = if item.live.is_some() {
        Origin::Vod
    } else {
        Origin::Download
    };
    item.versions().iter().find(|v| v.origin == origin)
}

fn row_time(item: &Item, time: SetlistTime, on: On) -> RowTime {
    RowTime {
        clock: time.clock,
        seconds: time.seconds,
        at: place_on(item, time, on),
    }
}

/// Orders collected sources as the release describes.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Rank<'a> {
    absent: bool,
    ambiguous: bool,
    place: u8,
    timed: Reverse<usize>,
    first: Timestamp,
    id: &'a str,
    /// A source's latest text before a corrected earlier one.
    earlier: bool,
}

struct Collected<'a> {
    hash: &'a str,
    snapshot: &'a Snapshot,
    rank: Rank<'a>,
}

fn collected<'a>(setlist: &'a Setlist, sources: &'a SetlistSources) -> Vec<Collected<'a>> {
    let corrected: BTreeSet<&str> = (setlist.corrections.iter())
        .map(|c| c.snapshot.as_str())
        .collect();
    let mut found = Vec::new();
    for state in sources.sources() {
        let Some(latest) = sources.snapshots().get(&state.latest) else {
            continue;
        };
        let first = (sources.snapshots().values())
            .filter(|s| s.kind == latest.kind && s.id == latest.id)
            .map(|s| s.observed)
            .min()
            .unwrap_or(latest.observed);
        let hashes = std::iter::once(state.latest.as_str()).chain(
            corrected
                .iter()
                .copied()
                .filter(|&hash| hash != state.latest)
                .filter(|&hash| {
                    sources
                        .snapshots()
                        .get(hash)
                        .is_some_and(|s| s.kind == latest.kind && s.id == latest.id)
                }),
        );
        for hash in hashes {
            if setlist.deleted.contains(hash) {
                continue;
            }
            let snapshot = &sources.snapshots()[hash];
            found.push(Collected {
                hash,
                snapshot,
                rank: rank(state, snapshot, first, hash != state.latest),
            });
        }
    }
    found.sort_by(|a, b| a.rank.cmp(&b.rank));
    found
}

fn rank<'a>(
    state: &SourceState,
    snapshot: &'a Snapshot,
    first: Timestamp,
    earlier: bool,
) -> Rank<'a> {
    let (place, high) = match snapshot.kind {
        SourceKind::Chapters => (0, true),
        SourceKind::Comment if state.pinned => (1, true),
        SourceKind::Comment if state.uploader => (2, true),
        SourceKind::Comment => (3, false),
    };
    let timed = parse(&snapshot.text, &snapshot.stamps, snapshot.kind)
        .iter()
        .filter(|entry| entry.start.is_some())
        .count();
    Rank {
        absent: state.absent,
        ambiguous: !high,
        place,
        timed: Reverse(timed),
        first,
        id: &snapshot.id,
        earlier,
    }
}

/// What the item shows. `catalog` matches lines that carry no link of the person's.
pub fn view(
    item: &Item,
    sources: Option<&SetlistSources>,
    setlist: Option<&Setlist>,
    catalog: &dyn Catalog,
) -> rusqlite::Result<View> {
    view_on(item, sources, setlist, catalog, On::Item)
}

/// What the item shows, with times placed on `on`.
pub fn view_on(
    item: &Item,
    sources: Option<&SetlistSources>,
    setlist: Option<&Setlist>,
    catalog: &dyn Catalog,
    on: On,
) -> rusqlite::Result<View> {
    let empty = Setlist::new(item.id());
    let setlist = setlist.unwrap_or(&empty);
    let sources = sources.filter(|s| s.item() == item.id());
    let found = sources.map_or_else(Vec::new, |s| collected(setlist, s));
    let shown = shown(setlist, sources, &found);
    let mut candidates: Vec<Candidate> = (found.iter())
        .map(|c| collected_candidate(item, c, on))
        .collect();
    candidates.extend(
        setlist
            .authored
            .iter()
            .map(|list| authored_candidate(item, list, on)),
    );
    let rows = match &shown {
        Some(Choice::Snapshot(hash)) => {
            let snapshot = &sources.expect("a shown snapshot has sources").snapshots()[hash];
            collected_rows(item, setlist, hash, snapshot, catalog, on)?
                .into_iter()
                .map(|line| line.row)
                .collect()
        }
        Some(Choice::Authored(id)) => {
            let list = setlist.authored.iter().find(|list| list.id() == *id);
            list.map_or_else(Vec::new, |list| authored_rows(item, list, on))
        }
        None => Vec::new(),
    };
    Ok(View {
        revision: u32::try_from(setlist.revision()).unwrap_or(u32::MAX),
        singing: setlist
            .singing
            .unwrap_or_else(|| suggests_singing(&item.title)),
        candidates,
        shown,
        rows,
    })
}

/// The explicit choice, else the best corrected candidate, else the best collected one, else the
/// latest authored list.
fn shown(
    setlist: &Setlist,
    sources: Option<&SetlistSources>,
    found: &[Collected],
) -> Option<Choice> {
    let listed = |choice: &Choice| match choice {
        Choice::Snapshot(hash) => found.iter().any(|c| c.hash == hash),
        Choice::Authored(_) => true,
    };
    if let Some(choice) = setlist.selected(sources).filter(listed) {
        return Some(choice);
    }
    let corrected = |c: &&Collected| setlist.corrections.iter().any(|x| x.snapshot == c.hash);
    (found.iter().find(corrected))
        .or_else(|| found.iter().find(|c| !c.rank.earlier))
        .map(|c| Choice::Snapshot(c.hash.to_owned()))
        .or_else(|| (setlist.authored.last()).map(|list| Choice::Authored(list.id())))
}

fn collected_candidate(item: &Item, c: &Collected, on: On) -> Candidate {
    let snapshot = c.snapshot;
    let label = match snapshot.kind {
        SourceKind::Chapters => Label::Chapters,
        SourceKind::Comment => Label::Comment {
            author: snapshot.author_handle.clone(),
        },
    };
    let times = (super::parse::times(&snapshot.text).into_iter())
        .map(|(start, end, seconds)| TextTime {
            start: u32::try_from(start).unwrap_or(u32::MAX),
            end: u32::try_from(end).unwrap_or(u32::MAX),
            at: place_on(
                item,
                SetlistTime {
                    clock: Timebase::RemoteVod,
                    seconds: f64::from(seconds),
                },
                on,
            ),
        })
        .collect();
    Candidate {
        choice: Choice::Snapshot(c.hash.to_owned()),
        label,
        source: format!("{:?}:{}", snapshot.kind, snapshot.id),
        text: snapshot.text.clone(),
        times,
        rows: 0,
    }
}

fn format_clock(seconds: f64, long: bool) -> String {
    let whole = seconds.max(0.0).floor() as u64;
    let (h, m, s) = (whole / 3600, whole / 60 % 60, whole % 60);
    if long {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// One row per line: the time as `M:SS`, or `H:MM:SS` throughout once any reaches an hour, then
/// `title / artist`, with linked songs joined by ` + `.
fn authored_candidate(item: &Item, list: &AuthoredList, on: On) -> Candidate {
    let rows = authored_rows(item, list, on);
    let long = (rows.iter())
        .filter_map(|row| row.start)
        .any(|time| time.at.unwrap_or(time.seconds) >= 3600.0);
    let mut text = String::new();
    let mut times = Vec::new();
    for row in &rows {
        if !text.is_empty() {
            text.push('\n');
        }
        if let Some(time) = row.start {
            let start = text.encode_utf16().count();
            text.push_str(&format_clock(time.at.unwrap_or(time.seconds), long));
            times.push(TextTime {
                start: u32::try_from(start).unwrap_or(u32::MAX),
                end: u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX),
                at: time.at,
            });
            text.push(' ');
        }
        let songs: Vec<String> = (row.songs.iter())
            .map(|song| match &song.artist {
                Some(artist) => format!("{} / {artist}", song.title),
                None => song.title.clone(),
            })
            .collect();
        text.push_str(&songs.join(" + "));
    }
    Candidate {
        choice: Choice::Authored(list.id()),
        label: Label::Authored,
        source: list.id().to_string(),
        text,
        times,
        rows: u32::try_from(list.rows.len()).unwrap_or(u32::MAX),
    }
}

fn by_start(rows: &mut [Row]) {
    // An untimed row stays after the row it followed.
    let mut last = f64::NEG_INFINITY;
    let keys: Vec<f64> = (rows.iter())
        .map(|row| {
            if let Some(time) = row.start {
                last = time.at.unwrap_or(time.seconds);
            }
            last
        })
        .collect();
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| keys[a].total_cmp(&keys[b]));
    let sorted: Vec<Row> = order.into_iter().map(|i| rows[i].clone()).collect();
    rows.clone_from_slice(&sorted);
}

fn authored_rows(item: &Item, list: &AuthoredList, on: On) -> Vec<Row> {
    let mut rows: Vec<Row> = (list.rows.iter())
        .map(|row| Row {
            key: RowKey::Authored { id: row.id() },
            start: row.start.map(|time| row_time(item, time, on)),
            end: row.end,
            length_ms: None,
            original: None,
            songs: songs(&row.links, &row.title, row.artist.as_deref(), row.non_song),
            non_song: row.non_song,
            links: row.links.clone(),
            removed: false,
            raw: String::new(),
            first: false,
        })
        .collect();
    by_start(&mut rows);
    rows
}

fn songs(links: &[SongLink], title: &str, artist: Option<&str>, non_song: bool) -> Vec<Song> {
    if links.is_empty() || non_song {
        return vec![Song {
            title: title.to_owned(),
            artist: artist.filter(|_| !non_song).map(str::to_owned),
        }];
    }
    (links.iter())
        .map(|link| Song {
            title: link.title.clone(),
            artist: Some(link.artist.clone()),
        })
        .collect()
}

fn line(entry_line: usize) -> u32 {
    u32::try_from(entry_line).unwrap_or(u32::MAX)
}

/// A collected row, its automatic match and its start as saved.
struct Line {
    row: Row,
    refined: Refined,
    start: Option<SetlistTime>,
}

/// The snapshot's rows with the person's corrections.
fn collected_rows(
    item: &Item,
    setlist: &Setlist,
    hash: &str,
    snapshot: &Snapshot,
    catalog: &dyn Catalog,
    on: On,
) -> rusqlite::Result<Vec<Line>> {
    let lines: Vec<&str> = snapshot.text.split('\n').collect();
    let refined = refine(
        parse(&snapshot.text, &snapshot.stamps, snapshot.kind),
        catalog,
    )?;
    let mut rows: Vec<Line> = refined
        .into_iter()
        .map(|refined| {
            let entry = &refined.entry;
            let correction =
                (setlist.corrections.iter()).find(|c| c.snapshot == hash && c.line == entry.line);
            let written = entry.start.map(|seconds| SetlistTime {
                clock: Timebase::RemoteVod,
                seconds: f64::from(seconds),
            });
            let corrected = correction.and_then(|c| c.start);
            let non_song =
                (correction.and_then(|c| c.non_song)).unwrap_or(refined.status == Status::NonSong);
            let links = match correction.and_then(|c| c.links.clone()) {
                Some(links) => links,
                None => automatic(&refined),
            };
            let display = if non_song {
                tidy(&entry.body)
            } else {
                refined.display.title.clone()
            };
            let mut raw: Vec<usize> = std::iter::once(entry.line)
                .chain(entry.body_line)
                .chain(entry.aux.iter().map(|(n, _)| *n))
                .collect();
            raw.sort_unstable();
            raw.dedup();
            let raw: Vec<&str> = (raw.into_iter())
                .filter_map(|n| lines.get(n - 1).copied())
                .map(|l| l.trim_end_matches('\r'))
                .collect();
            let row = Row {
                key: RowKey::Line {
                    snapshot: hash.to_owned(),
                    line: line(entry.line),
                },
                start: corrected.or(written).map(|time| row_time(item, time, on)),
                end: entry.end.map(|seconds| SetlistTime {
                    clock: Timebase::RemoteVod,
                    seconds: f64::from(seconds),
                }),
                length_ms: match &refined.status {
                    Status::Song { link, length }
                        if links.as_slice() == std::slice::from_ref(link) =>
                    {
                        *length
                    }
                    _ => None,
                },
                original: written
                    .filter(|_| corrected.is_some())
                    .map(|time| row_time(item, time, on)),
                songs: songs(
                    &links,
                    &display,
                    refined.display.artist.as_deref(),
                    non_song,
                ),
                non_song,
                links,
                removed: correction.is_some_and(|c| c.removed),
                raw: raw.join("\n"),
                first: false,
            };
            Line {
                row,
                refined,
                start: corrected.or(written),
            }
        })
        .collect();
    let mut keys: Vec<Row> = rows.iter().map(|line| line.row.clone()).collect();
    by_start(&mut keys);
    let order: Vec<RowKey> = keys.into_iter().map(|row| row.key).collect();
    rows.sort_by_key(|line| order.iter().position(|key| *key == line.row.key));
    Ok(rows)
}

fn automatic(refined: &Refined) -> Vec<SongLink> {
    match &refined.status {
        Status::Song { link, .. } => vec![link.clone()],
        _ => Vec::new(),
    }
}

/// The record after `edit`, for [`crate::archive::Archive::save_setlist`], which rejects a
/// stale revision.
pub fn apply(
    item: &Item,
    sources: Option<&SetlistSources>,
    setlist: Option<&Setlist>,
    catalog: &dyn Catalog,
    edit: Edit,
) -> Result<Setlist, EditError> {
    apply_on(item, sources, setlist, catalog, edit, On::Item)
}

/// [`apply`] for a player on `on`, whose times the edit names and writes.
pub fn apply_on(
    item: &Item,
    sources: Option<&SetlistSources>,
    setlist: Option<&Setlist>,
    catalog: &dyn Catalog,
    edit: Edit,
    on: On,
) -> Result<Setlist, EditError> {
    let mut draft = setlist.cloned().unwrap_or_else(|| Setlist::new(item.id()));
    let sources = sources.filter(|s| s.item() == item.id());
    let before = view_on(item, sources, Some(&draft), catalog, on)?;
    let listed = |choice: &Choice| before.candidates.iter().any(|c| c.choice == *choice);
    match edit {
        Edit::Choose { choice } => {
            if !listed(&choice) {
                return Err(EditError::Changed);
            }
            draft.choice = Some(choice);
        }
        Edit::Delete { choice } => {
            if !listed(&choice) {
                return Err(EditError::Changed);
            }
            match choice {
                Choice::Snapshot(hash) => {
                    draft.deleted.insert(hash);
                }
                Choice::Authored(id) => draft.authored.retain(|list| list.id() != id),
            }
        }
        Edit::Change { row, change } => match row {
            RowKey::Line { snapshot, line } => {
                let sources = sources.ok_or(EditError::Changed)?;
                if !(before.candidates.iter())
                    .any(|c| c.choice == Choice::Snapshot(snapshot.clone()))
                {
                    return Err(EditError::Changed);
                }
                let text = &sources.snapshots()[&snapshot];
                let rows = collected_rows(item, &draft, &snapshot, text, catalog, on)?;
                let key = RowKey::Line { snapshot, line };
                let found = (rows.into_iter())
                    .find(|found| found.row.key == key)
                    .ok_or(EditError::Changed)?;
                correct(&mut draft, item, &found.row, &found.refined, change, on)?;
            }
            RowKey::Authored { id } => change_row(&mut draft, id, change, on)?,
        },
        Edit::Add { from, row } => add(&mut draft, item, sources, catalog, from, row, on)?,
        Edit::Done => {
            if let Some(Choice::Authored(id)) = before.shown {
                draft
                    .authored
                    .retain(|list| list.id() != id || !list.rows.is_empty());
            }
        }
    }
    Ok(draft)
}

fn valid_seconds(seconds: f64) -> Result<f64, EditError> {
    if seconds.is_finite() && seconds >= 0.0 {
        Ok(seconds)
    } else {
        Err(EditError::Invalid)
    }
}

/// Keeps only what differs from the collected line, and drops a correction left empty.
fn correct(
    draft: &mut Setlist,
    item: &Item,
    row: &Row,
    refined: &Refined,
    change: Change,
    on: On,
) -> Result<(), EditError> {
    let RowKey::Line { snapshot, line } = &row.key else {
        return Err(EditError::Invalid);
    };
    let line = *line as usize;
    let at = (draft.corrections.iter()).position(|c| c.snapshot == *snapshot && c.line == line);
    let mut correction = at.map_or_else(
        || Correction {
            snapshot: snapshot.clone(),
            line,
            start: None,
            non_song: None,
            removed: false,
            links: None,
        },
        |at| draft.corrections[at].clone(),
    );
    let written = refined.entry.start.map(|seconds| SetlistTime {
        clock: Timebase::RemoteVod,
        seconds: f64::from(seconds),
    });
    match change.start {
        Some(Start::Original) => correction.start = None,
        Some(Start::At { seconds }) => {
            let seconds = valid_seconds(seconds)?;
            let same = written
                .and_then(|time| place_on(item, time, on))
                .is_some_and(|placed| (placed - seconds).abs() < 0.001);
            correction.start = (!same).then_some(SetlistTime {
                clock: on.timebase(),
                seconds,
            });
        }
        None => {}
    }
    if let Some(non_song) = change.non_song {
        correction.non_song = (non_song != (refined.status == Status::NonSong)).then_some(non_song);
    }
    if let Some(links) = change.links {
        correction.links = (links != automatic(refined)).then_some(links);
    }
    if let Some(removed) = change.removed {
        correction.removed = removed;
    }
    let empty = correction.start.is_none()
        && correction.non_song.is_none()
        && !correction.removed
        && correction.links.is_none();
    match (at, empty) {
        (Some(at), true) => {
            draft.corrections.remove(at);
        }
        (Some(at), false) => draft.corrections[at] = correction,
        (None, false) => draft.corrections.push(correction),
        (None, true) => {}
    }
    Ok(())
}

/// Removing an authored row deletes it.
fn change_row(
    draft: &mut Setlist,
    id: AuthoredRowId,
    change: Change,
    on: On,
) -> Result<(), EditError> {
    let list = (draft.authored.iter_mut())
        .find(|list| list.rows.iter().any(|row| row.id() == id))
        .ok_or(EditError::Changed)?;
    if change.removed == Some(true) {
        list.rows.retain(|row| row.id() != id);
        return Ok(());
    }
    let row = (list.rows.iter_mut())
        .find(|row| row.id() == id)
        .expect("the list holds the row");
    if let Some(Start::At { seconds }) = change.start {
        let seconds = valid_seconds(seconds)?;
        row.start = Some(SetlistTime {
            clock: on.timebase(),
            seconds,
        });
        // A copied end the new start passes no longer bounds the row.
        if (row.end).is_some_and(|end| end.clock == on.timebase() && end.seconds <= seconds) {
            row.end = None;
        }
    }
    if let Some(non_song) = change.non_song {
        row.non_song = non_song;
    }
    if let Some(links) = change.links {
        row.links = links;
    }
    Ok(())
}

fn add(
    draft: &mut Setlist,
    item: &Item,
    sources: Option<&SetlistSources>,
    catalog: &dyn Catalog,
    from: Option<Choice>,
    new: NewRow,
    on: On,
) -> Result<(), EditError> {
    let title = new.title.trim().to_owned();
    if title.is_empty() {
        return Err(EditError::Invalid);
    }
    let mut row = AuthoredRow::new(title);
    row.artist = (new.artist.as_deref().map(str::trim))
        .filter(|artist| !artist.is_empty() && !new.non_song)
        .map(str::to_owned);
    row.non_song = new.non_song;
    row.links = if new.non_song { Vec::new() } else { new.links };
    row.start = (new.start.map(valid_seconds).transpose()?).map(|seconds| SetlistTime {
        clock: on.timebase(),
        seconds,
    });
    let rows = match from {
        Some(Choice::Authored(id)) => {
            let list = (draft.authored.iter_mut())
                .find(|list| list.id() == id)
                .ok_or(EditError::Changed)?;
            list.rows.push(row);
            return Ok(());
        }
        Some(Choice::Snapshot(hash)) => {
            let sources = sources.ok_or(EditError::Changed)?;
            if !collected(draft, sources).iter().any(|c| c.hash == hash) {
                return Err(EditError::Changed);
            }
            let snapshot = &sources.snapshots()[&hash];
            let mut rows: Vec<AuthoredRow> =
                collected_rows(item, draft, &hash, snapshot, catalog, on)?
                    .into_iter()
                    .filter(|line| !line.row.removed)
                    .map(|line| copy(item, &line, on))
                    .collect();
            rows.push(row);
            rows
        }
        None => vec![row],
    };
    let list = AuthoredList::new(rows);
    draft.choice = Some(Choice::Authored(list.id()));
    draft.authored.push(list);
    Ok(())
}

/// A collected row as the person sees it. A placed time moves to the player's clock.
fn copy(item: &Item, line: &Line, on: On) -> AuthoredRow {
    let song = &line.row.songs[0];
    let mut copied = AuthoredRow::new(song.title.clone());
    copied.artist = song.artist.clone();
    copied.non_song = line.row.non_song;
    copied.links = line.row.links.clone();
    let settle = |time: SetlistTime| match place_on(item, time, on) {
        Some(seconds) => SetlistTime {
            clock: on.timebase(),
            seconds,
        },
        None => time,
    };
    copied.start = line.start.map(settle);
    // A corrected start may pass the written end, which then no longer bounds the row.
    copied.end = (line.refined.entry.end)
        .map(|seconds| {
            settle(SetlistTime {
                clock: Timebase::RemoteVod,
                seconds: f64::from(seconds),
            })
        })
        .filter(|end| {
            copied
                .start
                .is_some_and(|start| start.clock == end.clock && start.seconds < end.seconds)
        });
    copied
}

#[cfg(test)]
#[path = "setlist_tests.rs"]
mod tests;
